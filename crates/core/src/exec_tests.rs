use super::*;
use crate::testing::MockApi;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Status;
use std::cell::RefCell;

#[tokio::test]
async fn failed_upgrade_is_an_error_not_a_panic() {
    let api = MockApi::new();
    let target = ExecTarget { namespace: "shop".into(), pod: "web".into(), container: "app".into() };
    let (_in_tx, input) = tokio::sync::mpsc::unbounded_channel();
    let (_size_tx, resize) = tokio::sync::mpsc::unbounded_channel();
    let emitted = RefCell::new(vec![]);
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        run(api.client(), &target, (80, 24), input, resize, |o| emitted.borrow_mut().push(o)),
    )
    .await
    .expect("exec didn't return");
    let err = result.unwrap_err();
    assert!(matches!(err, crate::Error::Kube(_)), "{err:?}");
    assert!(emitted.borrow().is_empty());
    let calls = api.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].path, "/api/v1/namespaces/shop/pods/web/exec");
    for part in ["container=app", "stdin=true", "stdout=true", "tty=true", "command=%2Fbin%2Fsh", "command=-c"] {
        assert!(calls[0].query.contains(part), "{} lacks {part}", calls[0].query);
    }
}

#[test]
fn shell_prefers_bash() {
    assert!(SHELL.contains("exec bash") && SHELL.contains("exec sh"));
}

fn failure(message: Option<&str>) -> Option<Status> {
    Some(Status { status: Some("Failure".into()), message: message.map(str::to_owned), ..Status::default() })
}

#[test]
fn other_failures_keep_their_message() {
    assert_eq!(ended(failure(Some("error dialing backend: EOF"))), Ended::Failed("error dialing backend: EOF".into()));
    assert_eq!(ended(failure(Some(""))), Ended::Failed("Shell ended.".into()));
    assert_eq!(ended(failure(None)), Ended::Failed("Shell ended.".into()));
    // Mentions /bin/sh, but isn't a missing shell.
    let m = "/bin/sh: permission denied";
    assert_eq!(ended(failure(Some(m))), Ended::Failed(m.into()));
}

type NoStatus = std::future::Ready<Option<Status>>;
/// One emit type for every `drive` test, so they share one instantiation.
type Emit<'a> = &'a dyn Fn(ExecOutput);

type Check = fn() -> std::future::Ready<std::result::Result<(), String>>;

/// A cluster that always answers.
fn healthy() -> Liveness<Check> {
    Liveness { every: std::time::Duration::from_secs(10), check: || std::future::ready(Ok(())) }
}

/// A cluster that has stopped answering.
fn gone() -> Liveness<Check> {
    Liveness { every: std::time::Duration::from_secs(10), check: || std::future::ready(Err("no answer".into())) }
}

fn channels<T>() -> (tokio::sync::mpsc::UnboundedSender<T>, UnboundedReceiver<T>) {
    tokio::sync::mpsc::unbounded_channel()
}

#[tokio::test]
async fn missing_terminal_streams_are_reported() {
    let emitted = RefCell::new(vec![]);
    let streams: Streams<tokio::io::DuplexStream, tokio::io::DuplexStream, NoStatus> =
        Streams { stdin: None, stdout: Some(tokio::io::duplex(8).0), sizer: None, status: None };
    let ended = drive(streams, (80, 24), channels().1, channels().1, healthy(), (&|o| emitted.borrow_mut().push(o)) as Emit).await;
    let message = "The API server didn't open the terminal streams.".to_owned();
    assert_eq!(ended, Ended::Failed(message.clone()));
    assert_eq!(emitted.into_inner(), [ExecOutput::Exited(message)]);
}

#[tokio::test]
async fn a_closed_stdin_ends_the_session() {
    let (stdin, gone) = tokio::io::duplex(8);
    drop(gone);
    let (stdout, _keep) = tokio::io::duplex(8);
    let (keys, input) = channels();
    keys.send(b"ls\n".to_vec()).unwrap();
    let emitted = RefCell::new(vec![]);
    let streams: Streams<_, _, NoStatus> = Streams { stdin: Some(stdin), stdout: Some(stdout), sizer: None, status: None };
    let ended = drive(streams, (80, 24), input, channels().1, healthy(), (&|o| emitted.borrow_mut().push(o)) as Emit).await;
    // No status to say how the shell ended.
    assert_eq!(ended, Ended::Failed("Shell ended.".into()));
    assert_eq!(emitted.into_inner(), [ExecOutput::Exited("Shell ended.".into())]);
}

#[tokio::test]
async fn keys_go_in_and_resizes_without_a_size_channel_are_ignored() {
    let (stdin, mut typed) = tokio::io::duplex(64);
    let (stdout, mut shell) = tokio::io::duplex(8);
    let (keys, input) = channels();
    keys.send(b"ls\n".to_vec()).unwrap();
    let (sizes, resize) = channels();
    sizes.send((120, 40)).unwrap();
    let streams: Streams<_, _, NoStatus> = Streams { stdin: Some(stdin), stdout: Some(stdout), sizer: None, status: None };
    let ignore = |_| {};
    let ended = tokio::join!(drive(streams, (80, 24), input, resize, healthy(), &ignore as Emit), async move {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        shell.shutdown().await.unwrap();
    })
    .0;
    assert_eq!(ended, Ended::Failed("Shell ended.".into()));
    let mut got = [0u8; 3];
    typed.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"ls\n");
}

#[tokio::test]
async fn output_and_terminal_sizes_over_plain_streams() {
    use futures::StreamExt;
    let (stdin, _peer) = tokio::io::duplex(8);
    let (stdout, mut shell) = tokio::io::duplex(8);
    let (sizer, mut sized) = futures::channel::mpsc::channel(4);
    let (sizes, resize) = channels();
    sizes.send((120, 40)).unwrap();
    let status = std::future::ready(Some(Status { status: Some("Success".into()), ..Status::default() }));
    let streams = Streams { stdin: Some(stdin), stdout: Some(stdout), sizer: Some(sizer), status: Some(status) };
    let emitted = RefCell::new(vec![]);
    let emit = |o| emitted.borrow_mut().push(o);
    let ended = tokio::join!(drive(streams, (80, 24), channels().1, resize, healthy(), &emit as Emit), async move {
        // The resize is handled first; then the shell prints and its output ends.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        shell.write_all(b"$ ").await.unwrap();
        shell.shutdown().await.unwrap();
    })
    .0;
    assert_eq!(ended, Ended::Exited);
    let b64 = base64::engine::general_purpose::STANDARD;
    assert_eq!(emitted.into_inner(), [ExecOutput::Data(b64.encode("$ "))]);
    let first = sized.next().await.unwrap();
    let second = sized.next().await.unwrap();
    assert_eq!((first.width, first.height, second.width, second.height), (80, 24, 120, 40));
}

#[tokio::test(start_paused = true)]
async fn a_silent_dead_connection_is_reported() {
    // A dropped VPN: the websocket stays open but nothing arrives.
    let (stdin, _peer) = tokio::io::duplex(8);
    let (stdout, _shell) = tokio::io::duplex(8);
    let emitted = RefCell::new(vec![]);
    let streams: Streams<_, _, NoStatus> = Streams { stdin: Some(stdin), stdout: Some(stdout), sizer: None, status: None };
    let ended = drive(streams, (80, 24), channels().1, channels().1, gone(), (&|o| emitted.borrow_mut().push(o)) as Emit).await;
    let message = "Disconnected: lost the connection to the cluster (no answer).".to_owned();
    assert_eq!(ended, Ended::Failed(message.clone()));
    assert_eq!(emitted.into_inner(), [ExecOutput::Exited(message)]);
}

#[tokio::test]
async fn a_close_without_status_says_whether_the_cluster_is_gone() {
    let (stdin, _peer) = tokio::io::duplex(8);
    let (stdout, shell) = tokio::io::duplex(8);
    drop(shell);
    let emitted = RefCell::new(vec![]);
    let streams: Streams<_, _, NoStatus> = Streams { stdin: Some(stdin), stdout: Some(stdout), sizer: None, status: None };
    let ended = drive(streams, (80, 24), channels().1, channels().1, gone(), (&|o| emitted.borrow_mut().push(o)) as Emit).await;
    assert_eq!(ended, Ended::Failed(lost("no answer")));
    assert_eq!(emitted.into_inner(), [ExecOutput::Exited(lost("no answer"))]);
}

/// Output that fails the way a reset connection does.
struct Broken;

impl tokio::io::AsyncRead for Broken {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        _: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "connection reset")))
    }
}

#[tokio::test]
async fn a_broken_stream_is_a_lost_connection() {
    let (stdin, _peer) = tokio::io::duplex(8);
    // A status that would never arrive over a dead connection isn't awaited.
    let streams = Streams { stdin: Some(stdin), stdout: Some(Broken), sizer: None, status: Some(std::future::pending()) };
    let ignore = |_| {};
    let ended = drive(streams, (80, 24), channels().1, channels().1, healthy(), &ignore as Emit).await;
    assert_eq!(ended, Ended::Failed(lost("connection reset")));
}

#[tokio::test(start_paused = true)]
async fn one_missed_check_is_not_a_lost_connection() {
    use std::cell::Cell;
    let calls = Cell::new(0);
    let answers = [Err("slow".to_owned()), Ok(()), Err("first".to_owned()), Err("second".to_owned())];
    let liveness = Liveness {
        every: std::time::Duration::from_secs(10),
        check: || {
            let n = calls.get();
            calls.set(n + 1);
            std::future::ready(answers[n].clone())
        },
    };
    let start = tokio::time::Instant::now();
    assert_eq!(liveness.lost().await, "second");
    assert_eq!(calls.get(), 4);
    assert_eq!(start.elapsed(), std::time::Duration::from_secs(40));
}

use crate::coverage_tests::ws_fake;
use ws_fake::{Step, out, start, success};

async fn session(steps: Vec<Step>, keys: &[&[u8]], resizes: &[(u16, u16)]) -> (ws_fake::Fake, crate::Result<Ended>, Vec<ExecOutput>) {
    let fake = start(steps).await;
    let target = ExecTarget { namespace: "shop".into(), pod: "web".into(), container: "app".into() };
    let (in_tx, input) = tokio::sync::mpsc::unbounded_channel();
    let (size_tx, resize) = tokio::sync::mpsc::unbounded_channel();
    for k in keys {
        in_tx.send(k.to_vec()).unwrap();
    }
    for r in resizes {
        size_tx.send(*r).unwrap();
    }
    let emitted = RefCell::new(vec![]);
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        run(fake.client.clone(), &target, (80, 24), input, resize, |o| emitted.borrow_mut().push(o)),
    )
    .await
    .expect("shell didn't end");
    (fake, result, emitted.into_inner())
}

#[tokio::test]
async fn shell_session_round_trip() {
    let steps = vec![
        out("$ "),
        Step::Wait(|s| s.stdin.ends_with(b"exit\n") && s.resizes.len() >= 2),
        success(),
    ];
    let (fake, result, emitted) = session(steps, &[b"ls\n", b"exit\n"], &[(120, 40)]).await;
    assert_eq!(result.unwrap(), Ended::Exited);
    let b64 = base64::engine::general_purpose::STANDARD;
    assert_eq!(emitted, [ExecOutput::Data(b64.encode("$ "))]);
    let seen = fake.seen.lock().unwrap().clone();
    assert_eq!(seen.stdin, b"ls\nexit\n");
    assert!(seen.resizes[0].contains("80") && seen.resizes[0].contains("24"), "{:?}", seen.resizes);
    assert!(seen.resizes.iter().any(|r| r.contains("120") && r.contains("40")), "{:?}", seen.resizes);
}

#[tokio::test]
async fn shell_failures_are_emitted() {
    let no_shell = Step::Status(serde_json::json!({"metadata": {}, "status": "Failure", "reason": "InternalError",
        "message": "OCI runtime exec failed: exec: \"/bin/sh\": stat /bin/sh: no such file or directory"}));
    let (_, result, emitted) = session(vec![no_shell], &[], &[]).await;
    let Ended::Failed(message) = result.unwrap() else { panic!("expected a failure") };
    assert!(message.contains("no shell"));
    assert_eq!(emitted, [ExecOutput::Exited(message)]);

    // Dropped without a status, and the cluster no longer answers.
    let (_, result, emitted) = session(vec![], &[], &[]).await;
    let Ended::Failed(message) = result.unwrap() else { panic!("expected a failure") };
    assert!(message.starts_with("Disconnected: lost the connection to the cluster ("), "{message}");
    assert_eq!(emitted, [ExecOutput::Exited(message)]);
}
