//! Line input shared by the REPL prompt and permission prompts.
//!
//! Stdin is read on a dedicated OS thread and delivered over a channel, so
//! every wait on the user is cancel-safe: a permission prompt abandoned by a
//! turn cancel, or the REPL prompt interrupted by Ctrl+C, leaves no blocked
//! reader behind that would swallow the next line. A plain OS thread (not the
//! Tokio blocking pool) is used so a pending read never delays shutdown.

use std::collections::VecDeque;
use std::io::BufRead;

use tokio::sync::{Mutex, mpsc};

const LOG_TARGET: &str = "vtcode.external_acp.console";

pub(super) struct ConsoleInput {
    lines: Mutex<ConsoleLines>,
    /// Signalled when a question starts waiting for its answer, so tests can
    /// answer (or cancel) exactly when a real user could.
    #[cfg(test)]
    question_asked: tokio::sync::Notify,
}

struct ConsoleLines {
    incoming: mpsc::UnboundedReceiver<String>,
    /// Lines typed ahead while a permission prompt waited for a fresh answer.
    queued: VecDeque<String>,
}

impl ConsoleInput {
    /// Start reading stdin line by line. EOF or a read error closes the input.
    pub(super) fn from_stdin() -> Self {
        let (line_tx, line_rx) = mpsc::unbounded_channel();
        let spawned = std::thread::Builder::new().name("vtcode-acp-stdin".to_string()).spawn(move || {
            let stdin = std::io::stdin();
            let mut buffer = String::new();
            loop {
                buffer.clear();
                match stdin.lock().read_line(&mut buffer) {
                    Ok(0) => break,
                    Ok(_) => {
                        let line = buffer.trim_end_matches(['\r', '\n']).to_string();
                        if line_tx.send(line).is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        tracing::debug!(target: LOG_TARGET, %error, "stdin read failed; closing input");
                        break;
                    }
                }
            }
        });
        if let Err(error) = spawned {
            // The sender was dropped with the closure, so the input reads as EOF.
            tracing::warn!(target: LOG_TARGET, %error, "could not start the stdin reader");
        }
        Self::from_receiver(line_rx)
    }

    fn from_receiver(incoming: mpsc::UnboundedReceiver<String>) -> Self {
        Self {
            lines: Mutex::new(ConsoleLines { incoming, queued: VecDeque::new() }),
            #[cfg(test)]
            question_asked: tokio::sync::Notify::new(),
        }
    }

    /// Scripted input for tests: the lines are typed ahead, more can be sent
    /// on the returned sender, and dropping it closes the input.
    #[cfg(test)]
    pub(super) fn scripted(lines: &[&str]) -> (Self, mpsc::UnboundedSender<String>) {
        let (line_tx, line_rx) = mpsc::unbounded_channel();
        for line in lines {
            let _ = line_tx.send((*line).to_string());
        }
        (Self::from_receiver(line_rx), line_tx)
    }

    #[cfg(test)]
    pub(super) async fn question_asked(&self) {
        self.question_asked.notified().await;
    }

    /// The next line, taking type-ahead first. `None` at EOF.
    pub(super) async fn next_line(&self) -> Option<String> {
        let mut lines = self.lines.lock().await;
        if let Some(line) = lines.queued.pop_front() {
            return Some(line);
        }
        lines.incoming.recv().await
    }

    /// A line typed after this call starts. Lines already typed (for example
    /// during the turn) are kept for later prompts instead of being taken as
    /// the answer to a question the user had not seen yet.
    pub(super) async fn fresh_line(&self) -> Option<String> {
        let mut lines = self.lines.lock().await;
        while let Ok(line) = lines.incoming.try_recv() {
            lines.queued.push_back(line);
        }
        #[cfg(test)]
        self.question_asked.notify_one();
        lines.incoming.recv().await
    }
}
