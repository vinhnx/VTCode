//! Loopback CONNECT proxy that carries page traffic to public addresses only.
//!
//! This is separate from the command sandbox's allowlist proxy in
//! `vtcode-safety`: that one admits names a person listed, including internal
//! ones, while this one admits any name but only at a public address.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream, lookup_host};
use tokio::sync::Semaphore;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{sleep, timeout};
use url::Host;
use vtcode_commons::network_guard::{is_non_public_host, is_public_ip};

/// Longest wait for a complete request head.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Longest wait for one address before trying the next.
const DIAL_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest wait for DNS and every dial together, so a hostile name with many
/// dead addresses cannot hold a tunnel slot for long.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// Pause after a failed accept, such as when file descriptors run out.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);
const MAX_HEAD_BYTES: u64 = 8 * 1024;
/// Open tunnels allowed at once. Further connections wait to be accepted.
const MAX_TUNNELS: usize = 512;
/// Name lookups allowed at once. Each one occupies a thread of the runtime's
/// shared blocking pool until the system resolver returns.
const MAX_LOOKUPS: usize = 32;

/// A running proxy. Dropping it closes the listener and every open tunnel.
#[derive(Debug)]
pub struct EgressProxy {
    address: SocketAddr,
    server: JoinHandle<()>,
}

impl EgressProxy {
    /// Listen on an unused loopback port. Must run inside a Tokio runtime.
    ///
    /// # Errors
    /// Returns the bind error. Without a proxy, no page may load.
    pub async fn start() -> io::Result<Self> {
        Self::start_with(SystemNetwork::default()).await
    }

    async fn start_with(network: impl Network) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let server = tokio::spawn(serve(listener, Arc::new(network)));
        Ok(Self { address, server })
    }

    /// The loopback address to configure as the browser's CONNECT proxy.
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Whether the proxy still accepts connections.
    #[must_use]
    #[cfg(test)]
    fn is_running(&self) -> bool {
        !self.server.is_finished()
    }
}

impl Drop for EgressProxy {
    fn drop(&mut self) {
        // The server task owns the tunnels, so aborting it aborts them too.
        self.server.abort();
    }
}

/// The two operations that touch the network, so tests can script them.
trait Network: Send + Sync + 'static {
    fn resolve(&self, host: &str, port: u16) -> impl Future<Output = io::Result<Vec<SocketAddr>>> + Send;
    fn dial(&self, address: SocketAddr) -> impl Future<Output = io::Result<TcpStream>> + Send;
}

struct SystemNetwork {
    lookups: Arc<Semaphore>,
}

impl Default for SystemNetwork {
    fn default() -> Self {
        Self { lookups: Arc::new(Semaphore::new(MAX_LOOKUPS)) }
    }
}

impl Network for SystemNetwork {
    async fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        let permit = Arc::clone(&self.lookups).acquire_owned().await.map_err(io::Error::other)?;
        let host = host.to_owned();
        // A separate task keeps the permit until the lookup really ends, since
        // a caller that gives up does not stop the system resolver.
        tokio::spawn(async move {
            let _permit = permit;
            Ok(lookup_host((host.as_str(), port)).await?.collect())
        })
        .await?
    }

    async fn dial(&self, address: SocketAddr) -> io::Result<TcpStream> {
        let upstream = TcpStream::connect(address).await?;
        // This computer's own global address passes the range check. The system
        // uses the destination as the source only when both are local.
        if upstream.local_addr()?.ip() == upstream.peer_addr()?.ip() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(upstream)
    }
}

/// Why a request got no tunnel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    Malformed,
    NotConnect,
    NonPublic,
    Unreachable,
}

impl Refusal {
    const fn status(self) -> &'static str {
        match self {
            Self::Malformed => "400 Bad Request",
            Self::NotConnect => "405 Method Not Allowed",
            Self::NonPublic => "403 Forbidden",
            Self::Unreachable => "502 Bad Gateway",
        }
    }
}

async fn serve<N: Network>(listener: TcpListener, network: Arc<N>) {
    let mut tunnels = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept(), if tunnels.len() < MAX_TUNNELS => match accepted {
                Ok((client, _peer)) => {
                    let _handle = tunnels.spawn(tunnel(client, Arc::clone(&network)));
                }
                Err(error) => {
                    tracing::warn!(%error, "browser proxy could not accept a connection");
                    sleep(ACCEPT_RETRY).await;
                }
            },
            Some(_finished) = tunnels.join_next() => {}
        }
    }
}

async fn tunnel<N: Network>(client: TcpStream, network: Arc<N>) {
    let mut client = BufReader::new(client);
    let result = match read_request(&mut client).await {
        Ok((host, port)) => connect_upstream(&*network, &host, port).await,
        Err(refusal) => Err(refusal),
    };
    // Relay errors are ordinary disconnects. Host names are never logged: they
    // are browsing history.
    match result {
        Ok(mut upstream) => {
            if client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await.is_ok() {
                let _closed = copy_bidirectional(&mut client, &mut upstream).await;
            }
        }
        Err(refusal) => {
            tracing::debug!(?refusal, "browser proxy refused a connection");
            let reply = format!("HTTP/1.1 {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", refusal.status());
            if client.write_all(reply.as_bytes()).await.is_ok() {
                let _closed = client.shutdown().await;
            }
        }
    }
}

/// Read one bounded request head. Bytes after it stay in the reader's buffer
/// and are relayed, since a client may send its TLS hello without waiting.
async fn read_request(client: &mut BufReader<TcpStream>) -> Result<(Host, u16), Refusal> {
    let mut head = client.take(MAX_HEAD_BYTES);
    let read = async {
        let mut request_line = Vec::new();
        let _length = head.read_until(b'\n', &mut request_line).await.ok()?;
        let mut line = Vec::new();
        loop {
            line.clear();
            let _length = head.read_until(b'\n', &mut line).await.ok()?;
            match line.as_slice() {
                b"\r\n" | b"\n" => return Some(request_line),
                // The client closed, or the head is over the limit.
                line if !line.ends_with(b"\n") => return None,
                _ => {}
            }
        }
    };
    let request_line = timeout(REQUEST_TIMEOUT, read).await.ok().flatten().ok_or(Refusal::Malformed)?;
    parse_request_line(&request_line)
}

fn parse_request_line(line: &[u8]) -> Result<(Host, u16), Refusal> {
    let line = std::str::from_utf8(line).map_err(|_error| Refusal::Malformed)?;
    let mut parts = line.split_ascii_whitespace();
    let (Some(method), Some(target), Some(_version), None) = (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Refusal::Malformed);
    };
    if method != "CONNECT" {
        return Err(Refusal::NotConnect);
    }
    parse_authority(target).ok_or(Refusal::Malformed)
}

/// Parse `host:port`. Apple's networking stack omits the brackets around IPv6
/// literals here, so the last colon always separates the port.
fn parse_authority(target: &str) -> Option<(Host, u16)> {
    let (host, port) = target.rsplit_once(':')?;
    let port = port.parse().ok().filter(|port| *port != 0)?;
    let literal = host.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')).unwrap_or(host);
    let host = if literal.contains(':') {
        Host::Ipv6(literal.parse().ok()?)
    } else {
        // Also normalises numeric spellings of IPv4, such as `2130706433`.
        Host::parse(host).ok()?
    };
    Some((host, port))
}

/// Open the destination within one deadline for the lookup and every dial.
async fn connect_upstream(network: &impl Network, host: &Host, port: u16) -> Result<TcpStream, Refusal> {
    timeout(CONNECT_TIMEOUT, open_upstream(network, host, port))
        .await
        .unwrap_or(Err(Refusal::Unreachable))
}

/// Resolve once, check every answer, then dial only the checked addresses.
/// Connecting by name instead would resolve again and allow DNS rebinding.
async fn open_upstream(network: &impl Network, host: &Host, port: u16) -> Result<TcpStream, Refusal> {
    let addresses = match host {
        Host::Ipv4(address) => vec![SocketAddr::from((*address, port))],
        Host::Ipv6(address) => vec![SocketAddr::from((*address, port))],
        // Known-local names are refused before a lookup can announce them.
        Host::Domain(name) if is_non_public_host(name) => return Err(Refusal::NonPublic),
        Host::Domain(name) => network.resolve(name, port).await.map_err(|_error| Refusal::Unreachable)?,
    };
    // One private answer condemns the name: mixed answers are how a rebinding
    // site gets a client to fall back to an internal address.
    if addresses.iter().any(|address| !is_public_ip(address.ip())) {
        return Err(Refusal::NonPublic);
    }
    for address in addresses {
        if let Ok(Ok(upstream)) = timeout(DIAL_TIMEOUT, network.dial(address)).await {
            // Tunnelled TLS records should not wait to be coalesced.
            let _best_effort = upstream.set_nodelay(true);
            return Ok(upstream);
        }
    }
    Err(Refusal::Unreachable)
}

#[cfg(test)]
mod tests;
