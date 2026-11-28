use super::*;
use crate::testing::{MockApi, kind, list, object, pod};
use serde_json::json;
use std::cell::RefCell;
use std::time::Duration;

fn container(pod: &str, container: &str) -> LogTarget {
    LogTarget { namespace: "shop".into(), source: LogSource::Container { pod: pod.into(), container: container.into() }, filter: None }
}

fn workload(name: &str) -> LogTarget {
    LogTarget {
        namespace: "shop".into(),
        source: LogSource::Workload { kind: kind("apps", "v1", "Deployment", "deployments", true), name: name.into() },
        filter: None,
    }
}

/// Runs `stream` to the end and returns every batch it emitted.
async fn batches(client: Client, target: LogTarget, previous: bool) -> (Result<()>, Vec<LogBatch>) {
    batches_shown(client, target, previous, Shown::always()).await
}

async fn batches_shown(client: Client, target: LogTarget, previous: bool, shown: Shown) -> (Result<()>, Vec<LogBatch>) {
    let out = RefCell::new(vec![]);
    let result = tokio::time::timeout(Duration::from_secs(10), stream(client, target, previous, None, shown, |b| out.borrow_mut().push(b)))
        .await
        .expect("logs didn't end");
    (result, out.into_inner())
}

fn lines(batches: &[LogBatch]) -> Vec<LogLine> {
    batches.iter().flat_map(|b| b.lines.clone()).collect()
}

fn notices(batches: &[LogBatch]) -> Vec<String> {
    batches.iter().flat_map(|b| b.notices.clone()).collect()
}

const WEB_LOG: &str = "/api/v1/namespaces/shop/pods/web/log";

#[tokio::test]
async fn one_container_follows_with_timestamps() {
    let api = MockApi::new();
    api.on_text(
        "GET",
        WEB_LOG,
        200,
        "2026-10-10T00:00:01.000000000Z \u{1b}[32mINFO\u{1b}[0m ready\n2026-10-10T00:00:02.000000000Z second\nplain\n",
    );
    let (result, out) = batches(api.client(), container("web", "app"), false).await;
    result.unwrap();
    let got = lines(&out);
    assert_eq!(got.len(), 3);
    assert_eq!(got[0], LogLine { source: None, time: Some("2026-10-10T00:00:01.000000000Z".into()), text: "INFO ready".into() });
    assert_eq!(got[2].time, None);
    assert_eq!(got[2].text, "plain");
    // Single containers say nothing when their stream ends; the window does.
    assert_eq!(notices(&out), ["All streams ended."]);
    let call = &api.calls_to("GET", WEB_LOG)[0];
    for part in ["container=app", "follow=true", "tailLines=1000", "timestamps=true"] {
        assert!(call.query.contains(part), "{} lacks {part}", call.query);
    }
}

#[tokio::test]
async fn previous_logs_read_the_last_container() {
    let api = MockApi::new();
    api.on_text("GET", WEB_LOG, 200, "boom\n");
    let (result, out) = batches(api.client(), container("web", "app"), true).await;
    result.unwrap();
    assert_eq!(lines(&out)[0].text, "boom");
    assert_eq!(notices(&out), ["End of previous logs."]);
    let call = &api.calls_to("GET", WEB_LOG)[0];
    assert!(call.query.contains("previous=true") && !call.query.contains("follow=true"), "{}", call.query);
}

#[tokio::test]
async fn log_errors_become_notices() {
    let api = MockApi::new();
    api.on_error("GET", WEB_LOG, 400, "BadRequest", "container \"app\" in pod \"web\" is waiting to start");
    let (result, out) = batches(api.client(), container("web", "app"), false).await;
    result.unwrap();
    assert!(lines(&out).is_empty());
    assert_eq!(notices(&out), ["app: container \"app\" in pod \"web\" is waiting to start", "All streams ended."]);
}

#[tokio::test]
async fn big_bursts_are_split_into_batches() {
    let api = MockApi::new();
    let text: String = (0..2500).map(|i| format!("line {i}\n")).collect();
    api.on_text("GET", WEB_LOG, 200, &text);
    let (result, out) = batches(api.client(), container("web", "app"), false).await;
    result.unwrap();
    assert_eq!(lines(&out).len(), 2500);
    assert!(out.iter().all(|b| b.lines.len() <= MAX_BATCH));
    assert!(out.iter().filter(|b| !b.lines.is_empty()).count() >= 2);
    // Order is kept for one container.
    assert_eq!(lines(&out)[2499].text, "line 2499");
}

#[tokio::test]
async fn hidden_windows_get_their_lines_in_one_go() {
    let api = MockApi::new();
    let text: String = (0..2500).map(|i| format!("line {i}\n")).collect();
    api.on_text("GET", WEB_LOG, 200, &text);
    let (_show, shown) = tokio::sync::watch::channel(false);
    let (result, out) = batches_shown(api.client(), container("web", "app"), false, Shown::new(shown)).await;
    result.unwrap();
    // Held, not split: sent once, when the streams ended.
    assert_eq!(out.iter().filter(|b| !b.lines.is_empty()).count(), 1);
    assert_eq!(lines(&out).len(), 2500);
}

#[test]
fn resuming_asks_from_the_last_line() {
    let since: jiff::Timestamp = "2026-11-28T10:00:05.123Z".parse().unwrap();
    let p = follow_params("app", TAIL_SINGLE, false, Some(since));
    assert_eq!((p.since_time, p.tail_lines, p.follow), (Some(since), Some(HIDDEN_KEEP as i64), true));
    let p = follow_params("app", TAIL_MERGED, false, None);
    assert_eq!((p.since_time, p.tail_lines), (None, Some(TAIL_MERGED)));
}

#[test]
fn hidden_lines_keep_the_newest() {
    let line = |i: usize| LogLine { source: None, time: None, text: i.to_string() };
    let mut held: Vec<LogLine> = (0..HIDDEN_KEEP + MAX_BATCH - 1).map(line).collect();
    assert_eq!(trim_hidden(&mut held), 0);
    held.push(line(HIDDEN_KEEP + MAX_BATCH - 1));
    assert_eq!(trim_hidden(&mut held), MAX_BATCH);
    assert_eq!(held.len(), HIDDEN_KEEP);
    assert_eq!(held[0].text, MAX_BATCH.to_string());
    assert!(skipped_notice(5).contains("5 older lines"));
}

const DEPLOY: &str = "/apis/apps/v1/namespaces/shop/deployments/web";
const PODS: &str = "/api/v1/namespaces/shop/pods";

fn deployment(selector: serde_json::Value) -> serde_json::Value {
    object("apps/v1", "Deployment", Some("shop"), "web", json!({"spec": {"selector": selector}}))
}

#[tokio::test]
async fn workloads_merge_every_container_by_time() {
    let api = MockApi::new();
    api.on("GET", DEPLOY, deployment(json!({"matchLabels": {"app": "web"}})));
    let with_sidecar = pod("shop", "web-a", "node-1", json!({"spec": {"initContainers": [
        {"name": "proxy", "image": "acme/proxy:1", "restartPolicy": "Always"},
        {"name": "migrate", "image": "acme/app:1"}
    ]}}));
    let terminating = pod("shop", "web-old", "node-1", json!({"metadata": {"deletionTimestamp": "2026-10-10T00:00:00Z"}}));
    let plain = pod("shop", "web-b", "node-2", json!({}));
    api.on_query("GET", PODS, "labelSelector=app%3Dweb", list("PodList", vec![plain, terminating, with_sidecar]));
    api.on_text("GET", "/api/v1/namespaces/shop/pods/web-a/log", 200, "2026-10-10T00:00:03.000000000Z a3\n2026-10-10T00:00:01.000000000Z a1\n");
    api.on_text("GET", "/api/v1/namespaces/shop/pods/web-b/log", 200, "2026-10-10T00:00:02.000000000Z b2\n");
    let (result, out) = batches(api.client(), workload("web"), false).await;
    result.unwrap();

    let all = notices(&out);
    assert_eq!(all[0], "Following 3 containers in 2 pods (pods started later aren't added).");
    for label in ["web-a/proxy", "web-a/app", "web-b/app"] {
        assert!(all.contains(&format!("{label}: stream ended")), "{all:?}");
    }
    assert_eq!(all.last().unwrap(), "All streams ended.");
    assert!(api.calls_to("GET", "/api/v1/namespaces/shop/pods/web-old/log").is_empty());
    let log_calls = api.calls_to("GET", "/api/v1/namespaces/shop/pods/web-a/log");
    assert_eq!(log_calls.len(), 2);
    assert!(log_calls.iter().all(|c| c.query.contains("tailLines=200")));
    let got = lines(&out);
    assert_eq!(got.len(), 5);
    assert!(got.iter().all(|l| l.source.as_deref().is_some_and(|s| s.starts_with("web-"))));
    // Within each batch, lines are sorted by time.
    for b in &out {
        assert!(b.lines.windows(2).all(|w| w[0].time <= w[1].time), "{:?}", b.lines);
    }
}

#[tokio::test]
async fn workloads_without_selector_or_pods() {
    let api = MockApi::new();
    api.on("GET", DEPLOY, deployment(json!(null)));
    let (result, out) = batches(api.client(), workload("web"), false).await;
    result.unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].notices, ["Deployment web has no pod selector.", "No running containers to follow."]);

    let api = MockApi::new();
    api.on("GET", DEPLOY, deployment(json!({"app": "web"})));
    api.on("GET", PODS, list("PodList", vec![pod("shop", "web-a", "node-1", json!({}))]));
    api.on_text("GET", "/api/v1/namespaces/shop/pods/web-a/log", 200, "");
    let (_, out) = batches(api.client(), workload("web"), false).await;
    assert_eq!(notices(&out)[0], "Following 1 container in 1 pod (pods started later aren't added).");

    let api = MockApi::new();
    api.on("GET", DEPLOY, deployment(json!({"matchLabels": {"app": "web"}})));
    api.on("GET", PODS, list("PodList", vec![]));
    let (_, out) = batches(api.client(), workload("web"), false).await;
    assert_eq!(out[0].notices, ["Following 0 containers in 0 pods (pods started later aren't added).", "No running containers to follow."]);
}

#[tokio::test]
async fn workloads_follow_at_most_twenty_pods() {
    let api = MockApi::new();
    api.on("GET", DEPLOY, deployment(json!({"matchLabels": {"app": "web"}})));
    let pods: Vec<_> = (0..25).map(|i| pod("shop", &format!("web-{i:02}"), "node-1", json!({}))).collect();
    api.on("GET", PODS, list("PodList", pods));
    let (result, out) = batches(api.client(), workload("web"), false).await;
    result.unwrap();
    let all = notices(&out);
    assert_eq!(all[0], "Following the first 20 of 25 pods.");
    assert!(all[1].starts_with("Following 20 containers in 20 pods"));
    // Pods sort by name; the last five are left out.
    assert!(api.calls_to("GET", "/api/v1/namespaces/shop/pods/web-19/log").len() == 1);
    assert!(api.calls_to("GET", "/api/v1/namespaces/shop/pods/web-20/log").is_empty());
    // Their logs 404, which shows as a notice per container.
    assert!(all.iter().any(|n| n.starts_with("web-00/app: ")), "{all:?}");
}

#[tokio::test]
async fn missing_workload_is_an_error() {
    let api = MockApi::new();
    let (result, out) = batches(api.client(), workload("web"), false).await;
    assert!(matches!(result, Err(crate::Error::Kube(kube::Error::Api(s))) if s.code == 404));
    assert!(out.is_empty());
}

#[test]
fn selector_forms() {
    let sel = json!({"matchLabels": {"app": "web"}, "matchExpressions": [
        {"key": "env", "operator": "NotIn", "values": ["dev"]},
        {"key": "tier", "operator": "Exists"},
    ]});
    assert_eq!(label_selector(&sel).as_deref(), Some("app=web,env notin (dev),tier"));
    assert_eq!(label_selector(&json!({"matchExpressions": [{"key": "a", "operator": "Gt"}]})), None);
    assert_eq!(label_selector(&json!({"matchExpressions": [{"operator": "Exists"}]})), None);
    assert_eq!(label_selector(&json!({"matchExpressions": [{"key": "a"}]})), None);
    assert_eq!(label_selector(&json!({"app": 3})), None);
    assert_eq!(label_selector(&json!("app=web")), None);
    assert_eq!(label_selector(&json!({"matchLabels": {}})), None);
}

#[test]
fn text_helpers() {
    assert_eq!(plural(1), "");
    assert_eq!(plural(0), "s");
    // Too short, or not a date, is kept as text.
    assert_eq!(split_timestamp("2026-10-10Z x"), (None, "2026-10-10Z x"));
    assert_eq!(split_timestamp("aaaaaaaaaaaaaaaaaaaaaaZ x"), (None, "aaaaaaaaaaaaaaaaaaaaaaZ x"));
    assert_eq!(split_timestamp("nospace"), (None, "nospace"));
    // Non-CSI escapes drop one character; unterminated CSI drops the rest.
    assert_eq!(strip_ansi("a\u{1b}7b"), "ab");
    assert_eq!(strip_ansi("a\u{1b}[1;3"), "a");
    assert_eq!(strip_ansi("end\u{1b}"), "end");
}

#[test]
fn pod_streams_need_a_spec() {
    let bare: Pod = serde_json::from_value(json!({"metadata": {"name": "x"}})).unwrap();
    assert!(pod_streams(&bare).is_empty());
}

#[test]
fn flush_skips_empty_batches() {
    let emitted = RefCell::new(vec![]);
    let emit = |b: LogBatch| emitted.borrow_mut().push(b);
    let mut batch = LogBatch::default();
    flush(&mut batch, true, &emit);
    assert!(emitted.borrow().is_empty());
    batch.notices.push("x".into());
    flush(&mut batch, false, &emit);
    assert_eq!(emitted.borrow().len(), 1);
    assert!(batch.notices.is_empty());
    // Merged batches are put in time order.
    let line = |time: &str| LogLine { source: None, time: Some(time.into()), text: time.into() };
    batch.lines = vec![line("2026-10-10T00:00:02Z"), line("2026-10-10T00:00:01Z")];
    flush(&mut batch, true, &emit);
    let texts: Vec<String> = emitted.borrow()[1].lines.iter().map(|l| l.text.clone()).collect();
    assert_eq!(texts, ["2026-10-10T00:00:01Z", "2026-10-10T00:00:02Z"]);
}

fn web_stream(label: Option<&str>) -> Stream {
    Stream { pod: "web".into(), container: "app".into(), label: label.map(str::to_owned) }
}

#[tokio::test]
async fn following_stops_once_nobody_listens() {
    let api = MockApi::new();
    api.on_text("GET", WEB_LOG, 200, "one\ntwo\nthree\n");
    let (tx, rx) = mpsc::unbounded_channel();
    drop(rx);
    let pods: Api<Pod> = Api::namespaced(api.client(), "shop");
    tokio::time::timeout(Duration::from_secs(10), follow(pods, web_stream(Some("web/app")), 10, false, None, tx)).await.expect("kept following");
    assert_eq!(api.calls_to("GET", WEB_LOG).len(), 1);
}

/// A plain HTTP server answering one request with `body` (any bytes).
async fn raw_server(body: &'static [u8]) -> Client {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0u8; 4096];
        let _ = socket.read(&mut request).await;
        let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(body).await.unwrap();
        let _ = socket.shutdown().await;
    });
    Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap()
}

#[tokio::test]
async fn unreadable_log_text_ends_the_stream_with_a_notice() {
    // Not UTF-8: the line reader fails.
    let client = raw_server(b"fine\n\xff\xfe broken\n").await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let pods: Api<Pod> = Api::namespaced(client, "shop");
    tokio::time::timeout(Duration::from_secs(10), follow(pods, web_stream(None), 10, false, None, tx)).await.expect("kept following");
    let Some(Msg::Line(first)) = rx.recv().await else { panic!("expected a line") };
    assert_eq!(first.text, "fine");
    let Some(Msg::Notice(notice)) = rx.recv().await else { panic!("expected a notice") };
    assert!(notice.starts_with("app: stream error: "), "{notice}");
    assert!(rx.recv().await.is_none());
}
