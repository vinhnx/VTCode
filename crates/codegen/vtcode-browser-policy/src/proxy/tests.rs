use std::collections::VecDeque;
use std::sync::Mutex;

use super::*;

/// Scripted DNS and dialling. Every dial lands on `origin`, a loopback server,
/// while the requested address is recorded, so a test sees what was chosen.
#[derive(Clone)]
struct FakeNetwork {
    answers: Arc<Mutex<VecDeque<Vec<&'static str>>>>,
    lookups: Arc<Mutex<Vec<String>>>,
    dials: Arc<Mutex<Vec<String>>>,
    unreachable: &'static str,
    blackhole: bool,
    origin: SocketAddr,
}

impl Network for FakeNetwork {
    async fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        self.lookups.lock().unwrap().push(host.to_string());
        let answer = self.answers.lock().unwrap().pop_front();
        let answer = answer.ok_or_else(|| io::Error::other("no such host"))?;
        Ok(answer.iter().map(|ip| SocketAddr::new(ip.parse().unwrap(), port)).collect())
    }

    async fn dial(&self, address: SocketAddr) -> io::Result<TcpStream> {
        self.dials.lock().unwrap().push(address.to_string());
        if self.blackhole {
            return std::future::pending().await;
        }
        if address.ip().to_string() == self.unreachable {
            return Err(io::ErrorKind::ConnectionRefused.into());
        }
        TcpStream::connect(self.origin).await
    }
}

impl FakeNetwork {
    /// The origin echoes every byte back.
    async fn new(answers: &[&[&'static str]]) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let origin = listener.local_addr().unwrap();
        drop(tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                drop(tokio::spawn(async move {
                    let (mut reader, mut writer) = stream.split();
                    tokio::io::copy(&mut reader, &mut writer).await
                }));
            }
        }));
        Self {
            answers: Arc::new(Mutex::new(answers.iter().map(|answer| answer.to_vec()).collect())),
            lookups: Arc::default(),
            dials: Arc::default(),
            unreachable: "",
            blackhole: false,
            origin,
        }
    }

    fn dials(&self) -> Vec<String> {
        self.dials.lock().unwrap().clone()
    }

    fn lookups(&self) -> Vec<String> {
        self.lookups.lock().unwrap().clone()
    }
}

/// Send raw bytes on a new connection and return the reply head and the stream.
async fn send(proxy: &EgressProxy, request: &[u8]) -> (String, TcpStream) {
    let mut stream = TcpStream::connect(proxy.address()).await.unwrap();
    // An over-long request is refused before it is fully read.
    let _sent = stream.write_all(request).await;
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read_u8().await {
            Ok(byte) => head.push(byte),
            Err(_) => break,
        }
    }
    (String::from_utf8(head).unwrap(), stream)
}

async fn status(proxy: &EgressProxy, target: &str) -> String {
    let (head, _stream) = send(proxy, format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n").as_bytes()).await;
    head.split(' ').nth(1).unwrap_or_default().to_string()
}

#[tokio::test]
async fn tunnels_bytes_sent_with_and_after_the_request() {
    let network = FakeNetwork::new(&[&["93.184.215.14"]]).await;
    let proxy = EgressProxy::start_with(network.clone()).await.unwrap();

    let (head, mut stream) = send(&proxy, b"CONNECT example.com:8443 HTTP/1.1\r\nHost: x\r\n\r\nearly").await;
    assert!(head.starts_with("HTTP/1.1 200 "), "{head}");
    stream.write_all(b"-late").await.unwrap();
    let mut echoed = [0; 10];
    let _length = stream.read_exact(&mut echoed).await.unwrap();

    assert_eq!(&echoed, b"early-late");
    assert_eq!(network.lookups(), ["example.com"]);
    assert_eq!(network.dials(), ["93.184.215.14:8443"]);
}

#[tokio::test]
async fn refuses_non_public_destinations_without_dialling() {
    let network = FakeNetwork::new(&[&["10.0.0.7"], &["::1"], &["93.184.215.14", "192.168.1.1"]]).await;
    let proxy = EgressProxy::start_with(network.clone()).await.unwrap();

    // Literals and special names, refused without a lookup.
    for target in [
        "127.0.0.1:80",
        "2130706433:80",
        "169.254.169.254:80",
        "[::1]:443",
        "fe80::1:443",
        "[64:ff9b::a00:1]:443",
        "localhost:3000",
        "localhost.:3000",
        "printer.local:443",
    ] {
        assert_eq!(status(&proxy, target).await, "403", "{target}");
    }
    assert!(network.lookups().is_empty());

    // Names that resolve to a private address, alone or beside a public one.
    for target in ["intranet:443", "loop.example:443", "mixed.example:443"] {
        assert_eq!(status(&proxy, target).await, "403", "{target}");
    }
    assert_eq!(network.lookups().len(), 3);
    assert!(network.dials().is_empty());
}

#[tokio::test]
async fn a_rebinding_name_is_checked_on_every_connection_and_resolved_once() {
    let network = FakeNetwork::new(&[&["93.184.215.14"], &["127.0.0.1"]]).await;
    let proxy = EgressProxy::start_with(network.clone()).await.unwrap();

    assert_eq!(status(&proxy, "rebind.example:443").await, "200");
    assert_eq!(network.lookups().len(), 1);
    assert_eq!(status(&proxy, "rebind.example:443").await, "403");
    assert_eq!(network.dials(), ["93.184.215.14:443"]);
}

#[tokio::test]
async fn falls_back_to_the_next_checked_address() {
    let mut network = FakeNetwork::new(&[&["2606:4700::1111", "1.1.1.1"], &["2606:4700::1111"], &[]]).await;
    network.unreachable = "2606:4700::1111";
    let proxy = EgressProxy::start_with(network.clone()).await.unwrap();

    assert_eq!(status(&proxy, "dual.example:443").await, "200");
    assert_eq!(network.dials(), ["[2606:4700::1111]:443", "1.1.1.1:443"]);
    for reason in ["unreachable", "empty-answer", "lookup-error"] {
        assert_eq!(status(&proxy, "dual.example:443").await, "502", "{reason}");
    }
}

#[tokio::test]
async fn refuses_anything_but_a_well_formed_connect() {
    let network = FakeNetwork::new(&[]).await;
    let proxy = EgressProxy::start_with(network.clone()).await.unwrap();
    let long = format!("CONNECT example.com:443 HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(9000));
    for (request, expected) in [
        ("GET http://example.com/ HTTP/1.1\r\n\r\n", "405"),
        ("connect example.com:443 HTTP/1.1\r\n\r\n", "405"),
        ("CONNECT example.com HTTP/1.1\r\n\r\n", "400"),
        ("CONNECT example.com:0 HTTP/1.1\r\n\r\n", "400"),
        ("CONNECT example.com:65536 HTTP/1.1\r\n\r\n", "400"),
        ("CONNECT :443 HTTP/1.1\r\n\r\n", "400"),
        ("CONNECT user@example.com:443 HTTP/1.1\r\n\r\n", "400"),
        ("CONNECT example.com/x:443 HTTP/1.1\r\n\r\n", "400"),
        ("CONNECT 1::2::3:443 HTTP/1.1\r\n\r\n", "400"),
        ("CONNECT example.com:443 HTTP/1.1 extra\r\n\r\n", "400"),
        ("\r\n\r\n", "400"),
        (long.as_str(), "400"),
    ] {
        // The peer may reset an over-long request before its reply is read.
        let (head, _stream) = send(&proxy, request.as_bytes()).await;
        let status = head.split(' ').nth(1);
        assert!(status == Some(expected) || (request.len() > 8192 && status.is_none()), "{expected}: {head:?}");
    }
    assert!(network.lookups().is_empty() && network.dials().is_empty());
}

#[tokio::test]
async fn parses_public_ipv6_literals_with_and_without_brackets() {
    let network = FakeNetwork::new(&[]).await;
    let proxy = EgressProxy::start_with(network.clone()).await.unwrap();
    for target in ["[2606:4700::1111]:443", "2606:4700::1111:443"] {
        assert_eq!(status(&proxy, target).await, "200", "{target}");
    }
    assert_eq!(network.dials(), ["[2606:4700::1111]:443", "[2606:4700::1111]:443"]);
}

#[tokio::test]
async fn dropping_the_proxy_closes_the_listener_and_open_tunnels() {
    let network = FakeNetwork::new(&[&["93.184.215.14"]]).await;
    let proxy = EgressProxy::start_with(network).await.unwrap();
    let address = proxy.address();
    assert!(address.ip().is_loopback() && proxy.is_running());
    let (_head, mut stream) = send(&proxy, b"CONNECT example.com:443 HTTP/1.1\r\n\r\n").await;

    drop(proxy);

    let closed = timeout(Duration::from_secs(5), stream.read_u8()).await.unwrap();
    assert!(closed.is_err());
    assert!(TcpStream::connect(address).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn an_idle_client_is_dropped_after_the_request_timeout() {
    let network = FakeNetwork::new(&[]).await;
    let proxy = EgressProxy::start_with(network).await.unwrap();
    let (head, _stream) = send(&proxy, b"CONNECT example.com:443 HTTP/1.1\r\n").await;
    assert!(head.starts_with("HTTP/1.1 400 "), "{head}");
}

/// A hostile name with many dead addresses must not hold a tunnel slot for the
/// sum of its dial timeouts. No client socket takes part: a paused clock jumps
/// ahead while real I/O is pending, which would count towards the deadline.
#[tokio::test(start_paused = true)]
async fn a_name_with_many_dead_addresses_is_given_up_within_one_deadline() {
    let mut network = FakeNetwork::new(&[&["93.184.215.14"; 200]]).await;
    network.blackhole = true;
    let host = Host::parse("tarpit.example").unwrap();
    let started = tokio::time::Instant::now();
    let result = connect_upstream(&network, &host, 443).await;
    assert_eq!(result.unwrap_err(), Refusal::Unreachable);
    let waited = started.elapsed();
    assert!(waited >= CONNECT_TIMEOUT && waited < CONNECT_TIMEOUT + DIAL_TIMEOUT, "{waited:?}");
    assert!(network.dials().len() < 200);
}

/// This computer's own global address is public by range, but still local.
#[tokio::test]
async fn an_address_of_this_computer_is_refused_after_dialling() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let error = SystemNetwork::default().dial(listener.local_addr().unwrap()).await.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
}
