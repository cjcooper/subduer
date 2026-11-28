//! Notices kubeconfig changes made outside the app (`kubectl config
//! delete-context`, an editor, a cloud's CLI) and keeps the windows on
//! contexts that exist: a window whose context went moves to kubectl's
//! current context (else the first), and when none are left all main
//! windows but one close and that one offers Add Cluster.
//!
//! The system says when something in the files' folders changes (FSEvents,
//! inotify, ReadDirectoryChangesW), so nothing runs while they stay put.
//! Where a folder can't be watched (it doesn't exist yet), the files are
//! also checked every [`FALLBACK_EVERY`]. A change is acted on only once it
//! has settled (the same on a check [`SETTLE_EVERY`] later, and no
//! `<file>.lock`), so a file another program is halfway through writing
//! isn't read as "no contexts".

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use notify::{RecursiveMode, Watcher};
use subduer_core::types::{ContextRemoved, cluster_events};
use subduer_core::{add_cluster, manage_clusters};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tokio::sync::mpsc;

use crate::{AppState, MAIN_LABEL};

/// How soon a change is checked again to see that it has settled.
const SETTLE_EVERY: Duration = Duration::from_secs(2);

/// How often the files are checked when a folder couldn't be watched.
const FALLBACK_EVERY: Duration = Duration::from_secs(10);

/// Each file's modified time and size (`None` if missing), and whether its lock is held.
type Signature = Vec<(PathBuf, Option<(SystemTime, u64)>, bool)>;

fn lock_file(f: &std::path::Path) -> PathBuf {
    PathBuf::from(format!("{}.lock", f.display()))
}

fn signature(files: &[PathBuf]) -> Signature {
    files
        .iter()
        .map(|f| {
            let meta = std::fs::metadata(f).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
            (f.clone(), meta, lock_file(f).exists())
        })
        .collect()
}

/// Watches kubectl's kubeconfig files until the app quits.
pub fn run<R: Runtime>(app: AppHandle<R>) -> impl std::future::Future<Output = ()> + Send {
    watch(app, || add_cluster::kubeconfig_files().unwrap_or_default(), SETTLE_EVERY)
}

/// Asks the system to report changes to `files` (or their locks), by
/// watching their folders. `None` where a folder couldn't be watched, so
/// the caller checks the files on a timer as well.
fn watch_folders(files: &[PathBuf], changed: mpsc::UnboundedSender<()>) -> Option<notify::RecommendedWatcher> {
    // Matched by name: the system may report the folder by another path
    // (macOS: `/private/var` for `/var`).
    let names: BTreeSet<OsString> = files
        .iter()
        .flat_map(|f| [f.file_name().map(OsString::from), lock_file(f).file_name().map(OsString::from)])
        .flatten()
        .collect();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event
            && event.paths.iter().any(|p| p.file_name().is_some_and(|n| names.contains(n)))
        {
            let _ = changed.send(());
        }
    })
    .map_err(|err| tracing::warn!(%err, "can't watch the kubeconfig; checking it on a timer"))
    .ok()?;
    let folders: BTreeSet<PathBuf> = files.iter().filter_map(|f| f.parent().map(PathBuf::from)).collect();
    let mut all = !folders.is_empty();
    for folder in folders {
        if let Err(err) = watcher.watch(&folder, RecursiveMode::NonRecursive) {
            tracing::info!(%err, folder = %folder.display(), "can't watch a kubeconfig folder; checking it on a timer");
            all = false;
        }
    }
    all.then_some(watcher)
}

/// Follows `files`, acting on each change once it has settled: checked
/// again every `settle_every` until it has.
pub(crate) async fn watch<R: Runtime>(app: AppHandle<R>, files: impl Fn() -> Vec<PathBuf>, settle_every: Duration) {
    let (tx, mut changed) = mpsc::unbounded_channel();
    // Dropping it stops the system's reports.
    let watcher = watch_folders(&files(), tx);
    let fallback = if watcher.is_some() { None } else { Some(FALLBACK_EVERY.max(settle_every)) };
    let mut seen = signature(&files());
    let mut pending = false;
    loop {
        if pending {
            tokio::time::sleep(settle_every).await;
        } else {
            match fallback {
                Some(every) => {
                    let _ = tokio::time::timeout(every, changed.recv()).await;
                }
                None => {
                    if changed.recv().await.is_none() {
                        return;
                    }
                }
            }
        }
        while changed.try_recv().is_ok() {}
        let now = signature(&files());
        if now != seen {
            seen = now;
            pending = true;
            continue;
        }
        if !pending || now.iter().any(|(_, _, locked)| *locked) {
            continue;
        }
        pending = false;
        settle(&app, &files()).await;
    }
}

/// The kubeconfig changed: every window's context menu follows, and windows
/// on a context that's gone move.
pub(crate) async fn settle<R: Runtime>(app: &AppHandle<R>, files: &[PathBuf]) {
    // Unreadable (being rewritten, or broken): wait for the next change.
    let Ok(list) = manage_clusters::list(files) else { return };
    let names: Vec<String> = list.contexts.into_iter().map(|c| c.name).collect();
    let state = app.state::<AppState>();
    for window in state.main_windows() {
        let _ = app.emit_to(&window.label, cluster_events::CONTEXTS_CHANGED, ());
    }
    let windows: Vec<(String, Option<String>)> =
        state.main_windows().into_iter().map(|w| (w.label.clone(), w.chosen.lock().unwrap().clone())).collect();
    let focused = app.webview_windows().into_iter().find(|(_, w)| w.is_focused().unwrap_or(false)).map(|(l, _)| l);
    let plan = plan(&windows, &names, list.current.as_deref(), focused.as_deref());
    for label in &plan.close {
        tracing::info!(window = %label, "closing: the kubeconfig has no contexts");
        if let Some(w) = app.get_webview_window(label) {
            // Asks first about unsaved edits or a running trace, as any close does.
            let _ = w.close();
        }
    }
    if let Some(label) = &plan.empty {
        empty(app, label).await;
    }
    for (label, moved) in plan.switch {
        tracing::info!(window = %label, removed = %moved.removed, to = %moved.switch_to, "context removed from the kubeconfig");
        let _ = app.emit_to(&label, cluster_events::CONTEXT_REMOVED, moved);
    }
}

/// No contexts are left: main window `label`, the one kept, disconnects and
/// offers Add Cluster.
pub(crate) async fn empty<R: Runtime>(app: &AppHandle<R>, label: &str) {
    let Some(w) = app.state::<AppState>().window(label) else { return };
    w.stop_watch();
    *w.session.write().await = None;
    *w.chosen.lock().unwrap() = None;
    let _ = app.emit_to(label, cluster_events::NO_CONTEXTS, ());
    crate::add_cluster::in_use_changed(app);
}

/// What to do to the main windows (label, context picked) now that the
/// kubeconfig has `names`.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Plan {
    /// Windows to close: there's nothing left to show in them.
    pub close: Vec<String>,
    /// The one window kept when there are no contexts.
    pub empty: Option<String>,
    /// Windows whose context went, and where they go.
    pub switch: Vec<(String, ContextRemoved)>,
}

pub(crate) fn plan(windows: &[(String, Option<String>)], names: &[String], current: Option<&str>, focused: Option<&str>) -> Plan {
    let mut plan = Plan::default();
    if windows.is_empty() {
        return plan;
    }
    if names.is_empty() {
        // The focused window stays, else the first one, else any.
        let labels: Vec<&str> = windows.iter().map(|(l, _)| l.as_str()).collect();
        let keep = focused.filter(|f| labels.contains(f)).or_else(|| labels.iter().copied().find(|l| *l == MAIN_LABEL)).unwrap_or(labels[0]);
        plan.close = labels.iter().filter(|l| **l != keep).map(|l| (*l).to_owned()).collect();
        plan.empty = Some(keep.to_owned());
        return plan;
    }
    let to = current.filter(|c| names.iter().any(|n| n == c)).unwrap_or(&names[0]);
    for (label, chosen) in windows {
        if let Some(removed) = chosen.as_ref().filter(|c| !names.contains(c)) {
            plan.switch.push((label.clone(), ContextRemoved { removed: removed.clone(), switch_to: to.to_owned() }));
        }
    }
    plan
}

#[cfg(test)]
#[path = "kubeconfig_watch_tests.rs"]
mod tests;
