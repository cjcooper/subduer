//! Interactive shells in containers (`kubectl exec -it`), over the API
//! server's websocket. Callers must check the safety gate first: a shell can
//! change anything the container can.

use base64::Engine;
use futures::SinkExt;
use k8s_openapi::api::core::v1::Pod;
use kube::Client;
use kube::api::{Api, AttachParams, TerminalSize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::Result;
use crate::types::{ExecOutput, ExecTarget};

/// Prefer bash, fall back to sh. Images without `/bin/sh` (distroless) fail
/// with the API server's "executable file not found" message.
const SHELL: &str = "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi";

/// How often an open shell checks that the cluster still answers. A dropped
/// VPN often leaves the websocket open but silent, so without this the
/// terminal would just stop responding.
const LIVENESS_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

/// Failed checks in a row before the connection counts as lost.
const LIVENESS_FAILURES: u32 = 2;

/// Said when the session ended because the cluster stopped answering.
fn lost(reason: &str) -> String {
    format!("Disconnected: lost the connection to the cluster ({reason}).")
}

/// Runs a shell until it exits or the future is dropped. Keystrokes arrive on
/// `input`, terminal size changes (cols, rows) on `resize`. Says how it ended.
pub async fn run<F>(
    client: Client,
    target: &ExecTarget,
    size: (u16, u16),
    input: UnboundedReceiver<Vec<u8>>,
    resize: UnboundedReceiver<(u16, u16)>,
    emit: F,
) -> Result<Ended>
where
    F: Fn(ExecOutput),
{
    let pods: Api<Pod> = Api::namespaced(client.clone(), &target.namespace);
    let params = AttachParams::interactive_tty().container(target.container.clone());
    let mut process = pods.exec(&target.pod, ["/bin/sh", "-c", SHELL], &params).await?;
    let streams = Streams { stdin: process.stdin(), stdout: process.stdout(), sizer: process.terminal_size(), status: process.take_status() };
    let check = || {
        let client = client.clone();
        async move { crate::cluster::check_connection(&client).await.map_err(|e| e.user_message()) }
    };
    Ok(drive(streams, size, input, resize, Liveness { every: LIVENESS_EVERY, check }, emit).await)
}

/// How the session tells a dead connection from a quiet shell.
struct Liveness<C> {
    every: std::time::Duration,
    /// Whether the cluster still answers; the error says why not.
    check: C,
}

impl<C, Fut> Liveness<C>
where
    C: Fn() -> Fut,
    Fut: std::future::Future<Output = std::result::Result<(), String>>,
{
    /// Checks every `every` and returns why once [`LIVENESS_FAILURES`] checks
    /// in a row have failed. Never returns while the cluster answers.
    async fn lost(&self) -> String {
        let mut failures = 0;
        loop {
            tokio::time::sleep(self.every).await;
            match (self.check)().await {
                Ok(()) => failures = 0,
                Err(e) => {
                    failures += 1;
                    if failures >= LIVENESS_FAILURES {
                        return e;
                    }
                }
            }
        }
    }
}

/// The shell's ends, as the exec call opened them (any may be missing).
struct Streams<I, O, S> {
    stdin: Option<I>,
    stdout: Option<O>,
    sizer: Option<futures::channel::mpsc::Sender<TerminalSize>>,
    status: Option<S>,
}

/// Runs the session over `streams` until the shell's output ends.
async fn drive<I, O, S, C, Fut, F>(
    streams: Streams<I, O, S>,
    size: (u16, u16),
    mut input: UnboundedReceiver<Vec<u8>>,
    mut resize: UnboundedReceiver<(u16, u16)>,
    liveness: Liveness<C>,
    emit: F,
) -> Ended
where
    I: tokio::io::AsyncWrite + Unpin,
    O: tokio::io::AsyncRead + Unpin,
    S: std::future::Future<Output = Option<k8s_openapi::apimachinery::pkg::apis::meta::v1::Status>>,
    C: Fn() -> Fut,
    Fut: std::future::Future<Output = std::result::Result<(), String>>,
    F: Fn(ExecOutput),
{
    let Streams { stdin, stdout, mut sizer, status } = streams;
    let (Some(mut stdin), Some(mut stdout)) = (stdin, stdout) else {
        let message = "The API server didn't open the terminal streams.".to_owned();
        emit(ExecOutput::Exited(message.clone()));
        return Ended::Failed(message);
    };
    let to_size = |(width, height): (u16, u16)| TerminalSize { width, height };
    if let Some(s) = sizer.as_mut() {
        let _ = s.send(to_size(size)).await;
    }

    let b64 = base64::engine::general_purpose::STANDARD;
    let mut buf = vec![0u8; 16 * 1024];
    let watch = liveness.lost();
    tokio::pin!(watch);
    // Why the connection broke, when it did.
    let broken = loop {
        tokio::select! {
            read = stdout.read(&mut buf) => match read {
                Ok(0) => break None,
                Err(e) => break Some(e.to_string()),
                Ok(n) => emit(ExecOutput::Data(b64.encode(&buf[..n]))),
            },
            Some(bytes) = input.recv() => {
                // The shell may just have exited: the status says which.
                if stdin.write_all(&bytes).await.is_err() {
                    break None;
                }
            }
            Some(next) = resize.recv() => {
                if let Some(s) = sizer.as_mut() {
                    let _ = s.send(to_size(next)).await;
                }
            }
            reason = &mut watch => break Some(reason),
        }
    };
    let outcome = match (broken, status) {
        // The status would never come over a dead connection.
        (Some(reason), _) => Ended::Failed(lost(&reason)),
        (None, Some(status)) => ended(status.await),
        (None, None) => Ended::Failed(SHELL_ENDED.to_owned()),
    };
    // The stream closed without saying how the shell ended, as it does when
    // the connection drops: say so if the cluster no longer answers.
    let outcome = match outcome {
        Ended::Failed(m) if m == SHELL_ENDED => match (liveness.check)().await {
            Err(reason) => Ended::Failed(lost(&reason)),
            Ok(()) => Ended::Failed(m),
        },
        other => other,
    };
    if let Ended::Failed(message) = &outcome {
        emit(ExecOutput::Exited(message.clone()));
    }
    outcome
}

/// How a session finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// The shell process exited (`exit`, Ctrl-D), whatever its exit code.
    Exited,
    /// Anything else: no shell in the image, connection dropped, … The message
    /// has also been emitted as [`ExecOutput::Exited`].
    Failed(String),
}

/// The session ended and nothing said why.
const SHELL_ENDED: &str = "Shell ended.";

fn ended(status: Option<k8s_openapi::apimachinery::pkg::apis::meta::v1::Status>) -> Ended {
    let Some(s) = status else { return Ended::Failed(SHELL_ENDED.to_owned()) };
    // A bare `exit` returns the last command's status, so a non-zero exit
    // code is still the user leaving the shell.
    if s.status.as_deref() == Some("Success") || s.reason.as_deref() == Some("NonZeroExitCode") {
        return Ended::Exited;
    }
    Ended::Failed(match s.message.filter(|m| !m.is_empty()) {
        Some(m) if m.contains("/bin/sh") && m.contains("no such file") => {
            "This image has no shell (/bin/sh not found), e.g. a distroless image.".to_owned()
        }
        Some(m) => m,
        None => SHELL_ENDED.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Status;

    fn status(status: &str, reason: &str, message: &str) -> Option<Status> {
        Some(Status {
            status: Some(status.into()),
            reason: Some(reason.into()).filter(|r: &String| !r.is_empty()),
            message: Some(message.into()),
            ..Status::default()
        })
    }

    #[test]
    fn exits_close_and_failures_explain() {
        assert_eq!(ended(status("Success", "", "")), Ended::Exited);
        let nonzero = "command terminated with non-zero exit code: exit status 1";
        assert_eq!(ended(status("Failure", "NonZeroExitCode", nonzero)), Ended::Exited);
        let no_shell = "OCI runtime exec failed: exec: \"/bin/sh\": stat /bin/sh: no such file or directory";
        assert!(matches!(ended(status("Failure", "InternalError", no_shell)), Ended::Failed(m) if m.contains("no shell")));
        assert_eq!(ended(None), Ended::Failed("Shell ended.".into()));
    }
}

#[cfg(test)]
#[path = "exec_tests.rs"]
mod coverage_tests;
