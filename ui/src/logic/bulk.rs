//! Selecting several rows of one table (shift-click for a range, ⌘/Ctrl-click
//! to add or remove one) and acting on them together: Restart, Run now and
//! Delete. Only the kinds where that makes sense allow it.

use serde::Serialize;
use subduer_types::{ClusterInfo, ContextInfo, KindRef, ResourceRow, is_restartable_workload};

use crate::logic::delete::allows;
use crate::logic::prefs::Desktop;

/// Kinds whose tables allow selecting several rows.
pub(crate) fn multi_select(kind: &KindRef) -> bool {
    matches!(
        (kind.group.as_str(), kind.kind.as_str()),
        ("apps", "Deployment" | "StatefulSet" | "DaemonSet") | ("batch", "Job" | "CronJob") | ("helm.sh", "Release")
    )
}

/// A Helm release, deleted with `helm uninstall` rather than the API.
pub(crate) fn is_release(kind: &KindRef) -> bool {
    kind.group == "helm.sh" && kind.kind == "Release"
}

/// How a click was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Click {
    /// Shift: select from the anchor to here.
    pub(crate) range: bool,
    /// ⌘ (macOS) or Ctrl: add or remove this row.
    pub(crate) toggle: bool,
}

/// The selection after clicking `clicked`: (row ids, new anchor).
/// `current` is what's selected now, `shown` the table's rows in display
/// order, `anchor` where the last plain or ⌘-click landed.
pub(crate) fn click(
    current: &[String],
    anchor: Option<&str>,
    shown: &[String],
    clicked: &str,
    how: Click,
) -> (Vec<String>, Option<String>) {
    let at = |id: &str| shown.iter().position(|s| s == id);
    if how.range
        && let Some((from, to)) = anchor.and_then(at).zip(at(clicked))
    {
        let (lo, hi) = if from <= to { (from, to) } else { (to, from) };
        let mut ids: Vec<String> = if how.toggle { current.to_vec() } else { Vec::new() };
        for id in &shown[lo..=hi] {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        // Shift keeps the anchor, so the range can be dragged out again.
        return (in_order(ids, shown), anchor.map(str::to_owned));
    }
    if how.toggle || how.range {
        // ⌘-click, or shift-click with no anchor yet.
        let mut ids = current.to_vec();
        if how.toggle && ids.iter().any(|i| i == clicked) {
            ids.retain(|i| i != clicked);
        } else if !ids.iter().any(|i| i == clicked) {
            ids.push(clicked.to_owned());
        }
        return (in_order(ids, shown), Some(clicked.to_owned()));
    }
    (vec![clicked.to_owned()], Some(clicked.to_owned()))
}

/// `ids` in the table's order; ids it no longer shows go last.
fn in_order(ids: Vec<String>, shown: &[String]) -> Vec<String> {
    let mut sorted: Vec<String> = shown.iter().filter(|s| ids.contains(s)).cloned().collect();
    sorted.extend(ids.into_iter().filter(|i| !shown.contains(i)));
    sorted
}

/// The selected rows, refreshed from a new table: rows it no longer lists
/// are dropped, the others get their new cells.
pub(crate) fn refresh(selected: &[ResourceRow], rows: &[ResourceRow]) -> Vec<ResourceRow> {
    selected.iter().filter_map(|s| rows.iter().find(|r| r.id == s.id).cloned()).collect()
}

/// An action on several objects at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BulkOp {
    Restart,
    Run,
    Delete,
}

impl BulkOp {
    pub(crate) fn label(self) -> &'static str {
        match self {
            BulkOp::Restart => "Restart",
            BulkOp::Run => "Run now",
            BulkOp::Delete => "Delete",
        }
    }

    pub(crate) fn hint(self, kind: &KindRef) -> &'static str {
        match self {
            BulkOp::Restart => "Rollout restart each one",
            BulkOp::Run => "Start a Job from each one's template now",
            BulkOp::Delete if is_release(kind) => "Delete each release and everything it created, with helm uninstall",
            BulkOp::Delete => "Delete each one",
        }
    }
}

/// The actions offered for several objects of `kind`, each left out when the
/// API doesn't allow it.
pub(crate) fn ops_for(kind: &KindRef, cluster: Option<&ClusterInfo>) -> Vec<BulkOp> {
    let kinds = cluster.map_or(&[][..], |c| &c.kinds[..]);
    let mut ops = Vec::new();
    if is_restartable_workload(kind) && allows(kinds, kind, "patch") {
        ops.push(BulkOp::Restart);
    }
    if kind.group == "batch" && kind.kind == "CronJob" && kinds.iter().any(|k| k.kind.key() == "batch/Job" && k.verbs.iter().any(|v| v == "create")) {
        ops.push(BulkOp::Run);
    }
    // Helm runs with your own credentials, so the listed verbs don't apply.
    if is_release(kind) || allows(kinds, kind, "delete") {
        ops.push(BulkOp::Delete);
    }
    ops
}

/// What the bulk dialog acts on, captured when it opens.
#[derive(Debug, Clone, PartialEq)]
pub struct BulkTarget {
    pub context: ContextInfo,
    pub kind: KindRef,
    pub rows: Vec<ResourceRow>,
    pub op: BulkOp,
}

/// How one object's change went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    Waiting,
    Running,
    Done,
    Failed(String),
    /// Stop was clicked before its turn.
    Skipped,
}

/// The backend command for one object and its arguments.
pub(crate) fn request(t: &BulkTarget, row: &ResourceRow, keep_history: bool) -> (&'static str, Request) {
    let namespace = row.namespace.clone();
    let base = Request { context: t.context.name.clone(), kind: None, namespace: None, name: row.name.clone(), keep_history: None, wait: None };
    match t.op {
        BulkOp::Restart => ("restart_workload", Request { kind: Some(t.kind.clone()), namespace: Some(namespace.unwrap_or_default()), ..base }),
        BulkOp::Run => ("run_cron_job", Request { namespace: Some(namespace.unwrap_or_default()), ..base }),
        BulkOp::Delete if is_release(&t.kind) => (
            "helm_uninstall",
            Request { namespace: Some(namespace.unwrap_or_default()), keep_history: Some(keep_history), wait: Some(false), ..base },
        ),
        // A cluster-scoped object has no namespace: sent as null.
        BulkOp::Delete => ("delete_resource", Request { kind: Some(t.kind.clone()), namespace, ..base }),
    }
}

/// One object's request. `namespace` is always sent for Delete (null when
/// cluster-scoped), and only set for the others.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Request {
    context: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<KindRef>,
    namespace: Option<String>,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    keep_history: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wait: Option<bool>,
}

/// `Deployment` or `Deployments`; Helm's are `Helm releases`.
pub(crate) fn kind_noun(kind: &KindRef, n: usize) -> String {
    let base = if is_release(kind) { "Helm release".to_owned() } else { kind.kind.clone() };
    if n == 1 { base } else { format!("{base}s") }
}

/// "3 Deployments".
pub(crate) fn count_text(kind: &KindRef, n: usize) -> String {
    format!("{n} {}", kind_noun(kind, n))
}

/// The dialog's title and its button's text while the changes run.
pub(crate) fn title(op: BulkOp, kind: &KindRef, n: usize) -> (String, &'static str) {
    let what = count_text(kind, n);
    match op {
        BulkOp::Restart => (format!("Restart {what}?"), "Restarting"),
        BulkOp::Run => (format!("Run {what} now?"), "Starting"),
        BulkOp::Delete => (format!("Delete {what}?"), "Deleting"),
    }
}

/// What the action does to each one.
pub(crate) fn note(op: BulkOp, kind: &KindRef) -> Option<&'static str> {
    match op {
        BulkOp::Restart => Some(crate::logic::workload::restart_note(kind)),
        BulkOp::Run => Some("A Job is started from each one's template, outside its schedule, and listed with its other Jobs."),
        BulkOp::Delete if is_release(kind) => Some(
            "Each is removed with helm uninstall, which deletes what the release created. Data in those objects is lost. Objects marked helm.sh/resource-policy: keep stay.",
        ),
        BulkOp::Delete => crate::logic::delete::consequence(kind).map(|c| match c {
            "Its pods are deleted too." => "Their pods are deleted too.",
            c => c,
        }),
    }
}

/// Deleting several needs their count typed out.
pub(crate) fn must_type(op: BulkOp) -> bool {
    op == BulkOp::Delete
}

/// Whether Confirm can be clicked.
pub(crate) fn can_confirm(op: BulkOp, n: usize, typed: &str, busy: bool, finished: bool) -> bool {
    !busy && !finished && n > 0 && (!must_type(op) || typed.trim() == n.to_string())
}

/// The Confirm button's text: `Delete 3`, or `Deleting 2 of 3…` while running.
pub(crate) fn confirm_label(op: BulkOp, doing: &str, outcomes: &[Outcome], busy: bool) -> String {
    let n = outcomes.len();
    if busy {
        let at = outcomes.iter().position(|o| *o == Outcome::Running).map_or(n, |i| i + 1);
        return format!("{doing} {at} of {n}…");
    }
    format!("{} {n}", op.label())
}

/// The summary once every change has run: `None` when they all worked.
pub(crate) fn summary(outcomes: &[Outcome]) -> Option<String> {
    let failed = outcomes.iter().filter(|o| matches!(o, Outcome::Failed(_))).count();
    let skipped = outcomes.iter().filter(|o| **o == Outcome::Skipped).count();
    let done = outcomes.iter().filter(|o| **o == Outcome::Done).count();
    if failed == 0 && skipped == 0 {
        return None;
    }
    let mut parts = vec![format!("{done} done")];
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    if skipped > 0 {
        parts.push(format!("{skipped} not started"));
    }
    Some(parts.join(", ") + ".")
}

/// The ids of the rows whose change worked.
pub(crate) fn succeeded(rows: &[ResourceRow], outcomes: &[Outcome]) -> Vec<String> {
    rows.iter().zip(outcomes).filter(|(_, o)| **o == Outcome::Done).map(|(r, _)| r.id.clone()).collect()
}

/// The namespaces the selected rows are in, for the panel's subtitle.
pub(crate) fn namespaces_text(rows: &[ResourceRow]) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for ns in rows.iter().filter_map(|r| r.namespace.as_deref()) {
        if !seen.contains(&ns) {
            seen.push(ns);
        }
    }
    match seen.as_slice() {
        [] => String::new(),
        [one] => format!("in {one}"),
        many => format!("in {} namespaces", many.len()),
    }
}

/// A row's label in lists: `shop/web`, or `web` when cluster-scoped.
pub(crate) fn row_label(row: &ResourceRow) -> String {
    row.id.clone()
}

/// The panel's hint on how to change the selection.
pub(crate) fn selection_hint(desktop: Desktop) -> &'static str {
    if desktop == Desktop::Mac { "Shift-click selects a range; ⌘-click adds or removes one." } else { "Shift-click selects a range; Ctrl-click adds or removes one." }
}

#[cfg(test)]
#[path = "bulk_tests.rs"]
mod tests;
