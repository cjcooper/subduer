use std::collections::{HashMap, HashSet};

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use subduer_types::{Category, ClusterInfo, ClusterOverview, ForwardInfo, PodDetails, PodHistory, ColumnKind, ContextInfo, ContextList, KindRef, ResourceRow, ResourceTable, events};

use subduer_types::containers::{self, State};

use crate::columns::{ColumnWidths, ResizableTh};
use crate::connect_scene::Stage;
use crate::dropdown::{Choice, Dropdown, plain};
use crate::logic::app::{self as logic, OpenPlan, Page, column_class, visible};
pub(crate) use crate::logic::app::{age_since, format_span};
use crate::modal::Modal;
use crate::tauri::{NoArgs, invoke, listen};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DetailTab {
    Details,
    Yaml,
}

/// Backend event: the Settings… menu item was chosen.
const OPEN_SETTINGS: &str = "open-settings";

/// Backend event: File › Manage Clusters… was chosen.
const OPEN_MANAGE_CLUSTERS: &str = "open-manage-clusters";

/// Backend event: closing the window or quitting was held for unsaved edits.
const UNSAVED_CLOSE: &str = "unsaved-close";

/// App-wide reactive state. Every field is a `Copy` signal handle.
#[derive(Clone, Copy)]
pub(crate) struct Store {
    pub(crate) contexts: RwSignal<Vec<ContextInfo>>,
    pub(crate) context: RwSignal<Option<String>>,
    pub(crate) cluster: RwSignal<Option<ClusterInfo>>,
    pub(crate) connecting: RwSignal<bool>,
    /// Why the context isn't connected (connecting failed, or the connection
    /// was lost); the main area then offers Connect instead of retrying.
    pub(crate) disconnected: RwSignal<Option<String>>,
    /// Bumped on every connect; results from an older connection are dropped
    /// (on a dead VPN they may arrive very late, or never).
    pub(crate) generation: RwSignal<u32>,
    /// Background connection checks that failed in a row, and whether one is
    /// in flight.
    pub(crate) probe_failures: RwSignal<u32>,
    pub(crate) probing: RwSignal<bool>,
    /// Just woke from sleep: failed connection checks don't count until
    /// then (ms), and the watch restarts once a check answers.
    pub(crate) wake_grace_until: RwSignal<f64>,
    pub(crate) restart_after_probe: RwSignal<bool>,
    /// Bumped by Retry to restart a watch that gave up.
    pub(crate) watch_retry: RwSignal<u32>,
    /// Cluster page refreshes that failed in a row; polling stops at
    /// `overview::MAX_FAILURES`.
    pub(crate) overview_failures: RwSignal<u32>,
    pub(crate) error: RwSignal<Option<String>>,
    /// Something the app did on its own that the user should know about
    /// (a context removed outside it, say); dismissed with a click.
    pub(crate) notice: RwSignal<Option<String>>,
    /// The kubeconfig has no contexts: the page says so and Add Cluster opens.
    pub(crate) no_clusters: RwSignal<bool>,
    pub(crate) kind: RwSignal<Option<KindRef>>,
    /// `None` = all namespaces. Kept when switching kinds.
    pub(crate) namespace: RwSignal<Option<String>>,
    pub(crate) kind_filter: RwSignal<String>,
    /// Expanded sidebar sections; all start closed.
    pub(crate) expanded: RwSignal<HashSet<Category>>,
    /// User's sidebar section order (drag and drop), persisted locally.
    pub(crate) section_order: RwSignal<Vec<Category>>,
    /// Section being dragged, and the section it's hovering over.
    pub(crate) dragging: RwSignal<Option<Category>>,
    pub(crate) drop_target: RwSignal<Option<Category>>,
    pub(crate) row_filter: RwSignal<String>,
    pub(crate) table: RwSignal<Option<ResourceTable>>,
    /// Snapshots from watches older than this id are ignored.
    pub(crate) min_watch_id: RwSignal<u64>,
    pub(crate) selected: RwSignal<Option<ResourceRow>>,
    /// Several rows selected at once (shift- or ⌘-click), in table order;
    /// `selected` is then `None`. Empty otherwise.
    pub(crate) multi: RwSignal<Vec<ResourceRow>>,
    /// Row id a shift-click selects from: the last plain or ⌘-clicked row.
    pub(crate) anchor: RwSignal<Option<String>>,
    /// An action on several objects awaiting confirmation, and one waiting
    /// for the unlock prompt.
    pub(crate) bulk_prompt: RwSignal<Option<crate::bulk::BulkTarget>>,
    pub(crate) pending_bulk: RwSignal<Option<crate::bulk::BulkTarget>>,
    pub(crate) yaml: RwSignal<Option<Result<String, String>>>,
    /// Current time (ms), ticking so ages stay fresh.
    pub(crate) now: RwSignal<f64>,
    /// Context awaiting unlock confirmation.
    pub(crate) unlock_prompt: RwSignal<Option<ContextInfo>>,
    /// Object awaiting delete confirmation.
    pub(crate) delete_prompt: RwSignal<Option<crate::delete::DeleteTarget>>,
    /// Delete to confirm once the unlock prompt succeeds.
    pub(crate) pending_delete: RwSignal<Option<crate::delete::DeleteTarget>>,
    /// Restart or Scale awaiting confirmation, and one waiting for the unlock prompt.
    pub(crate) workload_prompt: RwSignal<Option<crate::workload::WorkloadTarget>>,
    pub(crate) pending_workload: RwSignal<Option<crate::workload::WorkloadTarget>>,
    /// Shell to open once the unlock prompt succeeds: (context, target).
    pub(crate) pending_exec: RwSignal<Option<(String, subduer_types::ExecTarget)>>,
    /// Upload dialog, and one waiting for the unlock prompt.
    pub(crate) upload_prompt: RwSignal<Option<crate::upload::UploadPrompt>>,
    pub(crate) pending_upload: RwSignal<Option<crate::upload::UploadPrompt>>,
    pub(crate) download_prompt: RwSignal<Option<crate::download::DownloadPrompt>>,
    /// Showing the Cluster page instead of a kind's table.
    pub(crate) overview_open: RwSignal<bool>,
    /// Showing the Port Forwards page.
    pub(crate) forwards_open: RwSignal<bool>,
    /// Running port-forwards, kept current by backend events.
    pub(crate) forwards: RwSignal<Vec<ForwardInfo>>,
    pub(crate) forward_prompt: RwSignal<Option<crate::forward::ForwardPrompt>>,
    pub(crate) overview: RwSignal<Option<ClusterOverview>>,
    pub(crate) overview_error: RwSignal<Option<String>>,
    pub(crate) overview_loading: RwSignal<bool>,
    /// When `overview` was fetched (ms).
    pub(crate) overview_at: RwSignal<f64>,
    pub(crate) col_widths: ColumnWidths,
    /// Each table's sorted column.
    pub(crate) sorts: crate::sort::Sorts,
    /// The detail panel's find bar, and what it looks for.
    pub(crate) find_open: RwSignal<bool>,
    pub(crate) find_query: RwSignal<String>,
    pub(crate) detail_tab: RwSignal<DetailTab>,
    /// Details of the selected pod.
    pub(crate) pod: RwSignal<Option<Result<PodDetails, String>>>,
    /// Details of the selected Deployment or StatefulSet (loading shares `pod_loading`).
    pub(crate) workload: RwSignal<Option<Result<subduer_types::WorkloadDetails, String>>>,
    /// Details of the selected Config-section object (loading shares `pod_loading`).
    pub(crate) object: RwSignal<Option<Result<subduer_types::ObjectDetails, String>>>,
    /// A ConfigMap or Secret is being edited: background refreshes pause so
    /// they don't replace the draft.
    pub(crate) editing: RwSignal<bool>,
    /// The New namespace dialog is open, or waits for the unlock prompt.
    pub(crate) new_namespace: RwSignal<bool>,
    pub(crate) pending_new_namespace: RwSignal<bool>,
    /// The Settings dialog is open, and the Appearance setting.
    pub(crate) settings_open: RwSignal<bool>,
    /// The Manage Clusters dialog is open (File › Manage Clusters…), and its
    /// Add Cluster dialog on top of it.
    pub(crate) clusters_open: RwSignal<bool>,
    pub(crate) add_cluster_open: RwSignal<bool>,
    /// The contexts other main windows are on (the backend says), which
    /// can't be removed.
    pub(crate) in_use_elsewhere: RwSignal<Vec<String>>,
    pub(crate) theme: RwSignal<crate::prefs::Theme>,
    /// Settings › Transparency, and whether the system has a material for it
    /// (the backend says; until then, no).
    pub(crate) transparency: RwSignal<bool>,
    pub(crate) transparency_supported: RwSignal<bool>,
    /// What has unsaved edits, e.g. `ConfigMap app-config`; `None` when
    /// nothing would be lost. Leaving goes through [`guard`].
    pub(crate) dirty: RwSignal<Option<String>>,
    /// The discard prompt is open, and what to do if the user discards.
    pub(crate) discard_prompt: RwSignal<bool>,
    pub(crate) discard_then: StoredValue<Option<Box<dyn FnOnce()>>, LocalStorage>,
    /// Row id to select once the next table arrives (jumping to a workload's pod).
    pub(crate) pending_select: RwSignal<Option<String>>,
    pub(crate) pod_loading: RwSignal<bool>,
    /// Last-hour CPU and memory of the selected pod, refreshed with it.
    pub(crate) pod_history: RwSignal<Option<Result<PodHistory, String>>>,
    pub(crate) history_loading: RwSignal<bool>,
    /// Collapsed detail sections, kept across selections.
    pub(crate) detail_collapsed: RwSignal<HashSet<String>>,
    /// Secret values the user chose to reveal for the selected pod, by
    /// (secret, key). Cleared whenever the selection changes.
    pub(crate) revealed: RwSignal<HashMap<(String, String), Result<String, String>>>,
    /// Image metadata read for the selected pod's containers, by container.
    /// Cleared with `revealed`.
    pub(crate) images: RwSignal<HashMap<crate::logic::image::ImageArgs, crate::logic::image::Loaded>>,
    /// The running trace, kept current by backend events and polling.
    pub(crate) trace: RwSignal<Option<subduer_types::TraceStatus>>,
    /// The trace dialog is open, and the start form's choices.
    pub(crate) trace_open: RwSignal<bool>,
    pub(crate) trace_draft: RwSignal<Option<crate::trace::Draft>>,
    /// The trace dialog is starting or stopping a trace; it stays open.
    pub(crate) trace_busy: RwSignal<bool>,
    /// A trace just stopped: its summary, or why it didn't close cleanly.
    pub(crate) trace_saved: RwSignal<Option<Result<subduer_types::TraceSummary, String>>>,
    /// Closing (`false`) or quitting (`true`) is held for the running trace.
    pub(crate) trace_quit: RwSignal<Option<bool>>,
    /// Switching to this context waits for the trace to be stopped, then runs `trace_then`.
    pub(crate) trace_switch: RwSignal<Option<String>>,
    pub(crate) trace_then: StoredValue<Option<Box<dyn FnOnce()>>, LocalStorage>,
    /// Showing the Traces page, the file under review, its review and the selected row.
    pub(crate) traces_open: RwSignal<bool>,
    pub(crate) review_path: RwSignal<Option<String>>,
    pub(crate) review: RwSignal<Option<Result<subduer_types::TraceReview, String>>>,
    pub(crate) review_sel: RwSignal<Option<subduer_types::TraceKey>>,
    pub(crate) recent_traces: RwSignal<Vec<crate::prefs::RecentTrace>>,
    /// Review rows ticked for Apply selected.
    pub(crate) review_checked: RwSignal<HashSet<subduer_types::TraceKey>>,
    /// The apply dialog is open with these changes (one per workload).
    pub(crate) apply_prompt: RwSignal<Option<Vec<subduer_types::RightsizeChange>>>,
    /// The pod (namespace, name) the Capture traffic dialog is open for.
    pub(crate) capture_prompt: RwSignal<Option<(String, String)>>,
    /// Comparing these trace files, and the comparison.
    pub(crate) compare_paths: RwSignal<Option<Vec<String>>>,
    pub(crate) comparison: RwSignal<Option<Result<subduer_types::TraceComparison, String>>>,
    /// Where the open review's report was last saved.
    pub(crate) report_saved: RwSignal<Option<Result<String, String>>>,
}

impl Store {
    fn new() -> Self {
        let mut store = Self::with(crate::prefs::load_section_order(), crate::prefs::load_theme(), js_sys::Date::now(), ColumnWidths::load());
        store.sorts = crate::sort::Sorts::load();
        store.recent_traces.set(crate::prefs::load_recent_traces());
        store.transparency.set(crate::prefs::load_transparency());
        store
    }

    /// A fresh store from the saved preferences and the current time.
    fn with(section_order: Vec<Category>, theme: crate::prefs::Theme, now: f64, col_widths: ColumnWidths) -> Self {
        Self {
            contexts: RwSignal::new(vec![]),
            context: RwSignal::new(None),
            cluster: RwSignal::new(None),
            connecting: RwSignal::new(false),
            disconnected: RwSignal::new(None),
            generation: RwSignal::new(0),
            probe_failures: RwSignal::new(0),
            probing: RwSignal::new(false),
            wake_grace_until: RwSignal::new(0.0),
            restart_after_probe: RwSignal::new(false),
            watch_retry: RwSignal::new(0),
            overview_failures: RwSignal::new(0),
            error: RwSignal::new(None),
            kind: RwSignal::new(None),
            namespace: RwSignal::new(None),
            kind_filter: RwSignal::new(String::new()),
            expanded: RwSignal::new(HashSet::new()),
            section_order: RwSignal::new(section_order),
            dragging: RwSignal::new(None),
            drop_target: RwSignal::new(None),
            row_filter: RwSignal::new(String::new()),
            table: RwSignal::new(None),
            min_watch_id: RwSignal::new(0),
            selected: RwSignal::new(None),
            multi: RwSignal::new(vec![]),
            anchor: RwSignal::new(None),
            bulk_prompt: RwSignal::new(None),
            pending_bulk: RwSignal::new(None),
            yaml: RwSignal::new(None),
            now: RwSignal::new(now),
            unlock_prompt: RwSignal::new(None),
            delete_prompt: RwSignal::new(None),
            pending_delete: RwSignal::new(None),
            workload_prompt: RwSignal::new(None),
            pending_workload: RwSignal::new(None),
            pending_exec: RwSignal::new(None),
            upload_prompt: RwSignal::new(None),
            pending_upload: RwSignal::new(None),
            download_prompt: RwSignal::new(None),
            overview_open: RwSignal::new(true),
            forwards_open: RwSignal::new(false),
            forwards: RwSignal::new(vec![]),
            forward_prompt: RwSignal::new(None),
            overview: RwSignal::new(None),
            overview_error: RwSignal::new(None),
            overview_loading: RwSignal::new(false),
            overview_at: RwSignal::new(0.0),
            col_widths,
            sorts: crate::sort::Sorts::from_saved(""),
            find_open: RwSignal::new(false),
            find_query: RwSignal::new(String::new()),
            detail_tab: RwSignal::new(DetailTab::Yaml),
            pod: RwSignal::new(None),
            workload: RwSignal::new(None),
            object: RwSignal::new(None),
            editing: RwSignal::new(false),
            settings_open: RwSignal::new(false),
            clusters_open: RwSignal::new(false),
            in_use_elsewhere: RwSignal::new(vec![]),
            notice: RwSignal::new(None),
            no_clusters: RwSignal::new(false),
            add_cluster_open: RwSignal::new(false),
            new_namespace: RwSignal::new(false),
            pending_new_namespace: RwSignal::new(false),
            theme: RwSignal::new(theme),
            transparency: RwSignal::new(true),
            transparency_supported: RwSignal::new(false),
            dirty: RwSignal::new(None),
            discard_prompt: RwSignal::new(false),
            discard_then: StoredValue::new_local(None),
            pending_select: RwSignal::new(None),
            pod_loading: RwSignal::new(false),
            pod_history: RwSignal::new(None),
            history_loading: RwSignal::new(false),
            detail_collapsed: RwSignal::new(HashSet::new()),
            revealed: RwSignal::new(HashMap::new()),
            images: RwSignal::new(HashMap::new()),
            trace: RwSignal::new(None),
            trace_open: RwSignal::new(false),
            trace_draft: RwSignal::new(None),
            trace_busy: RwSignal::new(false),
            trace_saved: RwSignal::new(None),
            trace_quit: RwSignal::new(None),
            trace_switch: RwSignal::new(None),
            trace_then: StoredValue::new_local(None),
            traces_open: RwSignal::new(false),
            review_path: RwSignal::new(None),
            review: RwSignal::new(None),
            review_sel: RwSignal::new(None),
            recent_traces: RwSignal::new(vec![]),
            review_checked: RwSignal::new(HashSet::new()),
            apply_prompt: RwSignal::new(None),
            capture_prompt: RwSignal::new(None),
            compare_paths: RwSignal::new(None),
            comparison: RwSignal::new(None),
            report_saved: RwSignal::new(None),
        }
    }

    pub(crate) fn current_context(&self) -> Option<ContextInfo> {
        self.context.with(|name| self.contexts.with(|cs| logic::context_named(cs, name.as_deref())))
    }

    pub(crate) fn current_context_untracked(&self) -> Option<ContextInfo> {
        self.context.with_untracked(|name| self.contexts.with_untracked(|cs| logic::context_named(cs, name.as_deref())))
    }

    /// The Node kind is shown with the Cluster page's node table.
    pub(crate) fn node_page(&self) -> bool {
        let overview_open = self.overview_open.get();
        self.kind.with(|k| logic::is_node_page(overview_open, k.as_ref()))
    }

    /// Whether the visible page is built from `cluster_overview` data.
    pub(crate) fn needs_overview(&self) -> bool {
        self.overview_open.get() || self.node_page()
    }

    pub(crate) async fn refresh_contexts(self) {
        match invoke::<_, ContextList>("list_contexts", &NoArgs {}).await {
            // A context appeared while there were none (added here, or with
            // kubectl): connect to kubectl's current one, else the first.
            Ok(list) if self.no_clusters.get_untracked() && !list.contexts.is_empty() => {
                self.no_clusters.set(false);
                let ctx = logic::first_context(&list).unwrap_or_default();
                self.contexts.set(list.contexts);
                spawn_local(self.connect(ctx));
            }
            Ok(list) => {
                if self.context.get_untracked().is_none() {
                    self.context.set(list.current.clone());
                }
                self.contexts.set(list.contexts);
            }
            Err(e) => self.error.set(Some(e)),
        }
    }

    pub(crate) async fn connect(self, context: String) {
        #[derive(Serialize)]
        struct Args<'a> {
            context: &'a str,
        }
        // Connecting again after losing the connection keeps the namespace.
        let resume = logic::resumes(self.disconnected.with_untracked(Option::is_some), self.context.get_untracked().as_deref(), &context);
        self.connecting.set(true);
        self.generation.update(|g| *g += 1);
        let generation = self.generation.get_untracked();
        self.probe_failures.set(0);
        self.probing.set(false);
        self.overview_loading.set(false);
        self.disconnected.set(None);
        self.error.set(None);
        self.cluster.set(None);
        self.overview.set(None);
        self.overview_error.set(None);
        self.overview_failures.set(0);
        self.table.set(None);
        self.selected.set(None);
        self.multi.set(vec![]);
        self.images.set(HashMap::new());
        self.context.set(Some(context.clone()));
        let result = invoke::<_, ClusterInfo>("connect", &Args { context: &context }).await;
        // Another context was picked while this one was still connecting
        // (an unreachable one, say): that connect owns the state now.
        if self.generation.get_untracked() != generation {
            return;
        }
        match result {
            Ok(info) => {
                let current = self.namespace.get_untracked();
                let namespace = self.contexts.with_untracked(|cs| logic::namespace_after_connect(resume, current, cs, &context, &info.namespaces));
                self.namespace.set(namespace);
                let kind = self.kind.with_untracked(|k| logic::kind_after_connect(k.as_ref(), &info.kinds));
                self.kind.set(kind);
                self.cluster.set(Some(info));
            }
            Err(e) => self.disconnected.set(Some(e)),
        }
        self.connecting.set(false);
    }

    /// Something kept failing (a watch gave up, refreshes failed): ask the
    /// backend once whether the cluster still answers. If it doesn't, stop
    /// everything and offer Connect; otherwise the failing view shows Retry.
    pub(crate) fn gave_up(self) {
        let generation = self.generation.get_untracked();
        spawn_local(async move {
            let check = invoke::<_, ()>("check_connection", &NoArgs {}).await;
            if let Err(e) = check
                && self.generation.get_untracked() == generation
                && self.cluster.with_untracked(Option::is_some)
            {
                self.lose(e);
            }
        });
    }

    /// The background check: [`logic::MAX_PROBE_FAILURES`] failures in a row
    /// (a dropped VPN, say) count as a lost connection.
    fn probe(self) {
        if !logic::should_probe(self.probing.get_untracked(), self.connecting.get_untracked(), self.cluster.with_untracked(Option::is_some)) {
            return;
        }
        self.probing.set(true);
        let generation = self.generation.get_untracked();
        spawn_local(async move {
            let check = invoke::<_, ()>("check_connection", &NoArgs {}).await;
            if self.generation.get_untracked() != generation {
                return;
            }
            self.probing.set(false);
            match check {
                Ok(()) => {
                    self.probe_failures.set(0);
                    // Connections open before sleep may be dead: start afresh.
                    if self.restart_after_probe.get_untracked() {
                        self.restart_after_probe.set(false);
                        self.watch_retry.update(|n| *n += 1);
                    }
                }
                Err(_) if !crate::logic::power::counts_failure(js_sys::Date::now(), self.wake_grace_until.get_untracked()) => {}
                Err(e) => {
                    self.probe_failures.update(|n| *n += 1);
                    if logic::probe_gives_up(self.probe_failures.get_untracked(), self.cluster.with_untracked(Option::is_some)) {
                        self.lose(e);
                    }
                }
            }
        });
    }

    /// The computer woke from sleep: check the connection now (the network
    /// may still be coming back, so failures don't count for a moment), and
    /// restart the watch once it answers.
    pub(crate) fn woke(self) {
        if self.cluster.with_untracked(Option::is_none) {
            return;
        }
        self.wake_grace_until.set(js_sys::Date::now() + crate::logic::power::WAKE_GRACE_MS);
        self.restart_after_probe.set(true);
        self.probe();
    }

    /// The kubeconfig has no contexts left (the backend closed the other
    /// windows): forget this one's cluster and offer Add Cluster.
    pub(crate) fn no_contexts(self) {
        self.generation.update(|g| *g += 1);
        self.connecting.set(false);
        self.disconnected.set(None);
        self.cluster.set(None);
        self.table.set(None);
        self.overview.set(None);
        self.overview_error.set(None);
        self.selected.set(None);
        self.multi.set(vec![]);
        self.namespace.set(None);
        self.context.set(None);
        self.contexts.set(vec![]);
        self.no_clusters.set(true);
        self.clusters_open.set(false);
        self.add_cluster_open.set(true);
    }

    /// Stops the watch and refreshes. The selection and detail panel stay,
    /// so unsaved edits there aren't dropped; Connect asks about them.
    fn lose(self, reason: String) {
        self.disconnected.set(Some(reason));
        self.cluster.set(None);
        self.table.set(None);
        self.overview.set(None);
        self.overview_error.set(None);
        spawn_local(async move {
            let _ = invoke::<_, ()>("stop_watch", &NoArgs {}).await;
        });
    }
}

#[component]
pub fn App() -> impl IntoView {
    let store = Store::new();

    spawn_local(async move {
        listen::<ResourceTable>(events::RESOURCE_TABLE, move |table| {
            if logic::takes_table(table.watch_id, store.min_watch_id.get_untracked()) {
                store.min_watch_id.set(table.watch_id);
                if table.stopped {
                    store.gave_up();
                }
                let row = store.pending_select.with_untracked(|id| logic::pending_row(&table, id.as_deref()));
                crate::bulk::refresh(store, &table.rows);
                store.table.set(Some(table));
                if let Some(row) = row {
                    store.pending_select.set(None);
                    select_row(store, row);
                }
            }
        })
        .await;
        listen::<Vec<ForwardInfo>>(subduer_types::forward_events::CHANGED, move |list| store.forwards.set(list)).await;
        listen::<()>(OPEN_SETTINGS, move |()| store.settings_open.set(true)).await;
        listen::<()>(OPEN_MANAGE_CLUSTERS, move |()| store.clusters_open.set(true)).await;
        listen::<Vec<String>>(subduer_types::cluster_events::IN_USE_ELSEWHERE, move |names| store.in_use_elsewhere.set(names)).await;
        // This window's context was deleted outside the app (kubectl, an editor):
        // move to the one the backend picked, as if chosen from the menu.
        listen::<subduer_types::ContextRemoved>(subduer_types::cluster_events::CONTEXT_REMOVED, move |moved| {
            store.notice.set(Some(logic::removed_notice(&moved)));
            spawn_local(async move {
                store.refresh_contexts().await;
                let to = moved.switch_to;
                crate::trace::before_switch(store, to.clone(), move || guard(store, move || spawn_local(store.connect(to))));
            });
        })
        .await;
        listen::<()>(subduer_types::cluster_events::NO_CONTEXTS, move |()| {
            store.notice.set(Some(logic::NO_CONTEXTS_NOTICE.into()));
            store.no_contexts();
        })
        .await;
        // A window added, removed or reordered the kubeconfig's contexts.
        listen::<()>(subduer_types::cluster_events::CONTEXTS_CHANGED, move |()| {
            spawn_local(async move { store.refresh_contexts().await });
        })
        .await;
        // An edit window saved: refresh what's shown of that object, and the
        // contexts (the edit window may have allowed changes).
        listen::<subduer_types::EditTarget>(subduer_types::edit_events::SAVED, move |target| {
            let shown = store.selected.with_untracked(|s| store.kind.with_untracked(|k| logic::edit_shows(s.as_ref(), k.as_ref(), &target)));
            if shown {
                load_yaml(store);
                if selected_has_details(store) {
                    crate::pod_detail::load(store, true);
                }
            }
            spawn_local(async move { store.refresh_contexts().await });
        })
        .await;
        // Closing the window or quitting was held for unsaved edits or a
        // running trace.
        listen::<bool>(UNSAVED_CLOSE, move |quit| {
            crate::trace::on_close_held(store, quit, move || {
                guard(store, move || {
                    #[derive(Serialize)]
                    struct Args {
                        quit: bool,
                    }
                    spawn_local(async move {
                        let _ = invoke::<_, ()>("close_discarding", &Args { quit }).await;
                    });
                });
            });
        })
        .await;
        crate::trace::listen_events(store).await;
        crate::forward::load(store);
        if let Ok(names) = invoke::<_, Vec<String>>("contexts_in_use_elsewhere", &NoArgs {}).await {
            store.in_use_elsewhere.set(names);
        }
        store.refresh_contexts().await;
        if store.contexts.with_untracked(Vec::is_empty) {
            store.no_clusters.set(true);
            store.add_cluster_open.set(true);
        } else if let Some(ctx) = store.context.get_untracked() {
            store.connect(ctx).await;
        }
    });

    crate::power::every(|| crate::logic::power::CLOCK, move || store.now.set(js_sys::Date::now()));
    // The connection is checked so a dropped VPN is noticed even when nothing
    // else is failing (a watch on a dead connection just waits).
    // [`logic::MAX_PROBE_FAILURES`] failures in a row count as disconnected.
    crate::power::every(|| crate::power::prefs().connection, move || store.probe());
    // The trace indicator's last pull, gaps and sampled pods.
    crate::power::every(
        || crate::logic::power::TRACE_STATUS,
        move || {
            if store.trace.with_untracked(Option::is_some) {
                crate::trace::refresh(store);
            }
        },
    );
    // After sleep: check the connection now, and restart the watch once it answers.
    spawn_local(async move {
        crate::tauri::listen::<()>(subduer_types::power_events::WOKE, move |()| store.woke()).await;
    });
    // Title bars and native controls follow the Appearance setting too.
    Effect::new(move |_| {
        #[derive(Serialize)]
        struct Args {
            theme: &'static str,
        }
        let theme = store.theme.get();
        spawn_local(async move {
            let _ = invoke::<_, ()>("set_app_theme", &Args { theme: theme.as_str() }).await;
        });
    });
    // The system material behind main windows, where there is one: the
    // backend turns it on or off, the CSS draws the sidebar and top bar clear.
    Effect::new(move |_| {
        #[derive(Serialize)]
        struct Args {
            on: bool,
        }
        let on = store.transparency.get();
        spawn_local(async move {
            let supported = invoke::<_, bool>("set_transparency", &Args { on }).await.unwrap_or(false);
            store.transparency_supported.set(supported);
            crate::prefs::apply_vibrancy(on && supported);
        });
    });
    // Another main window changed it.
    let _transparency = window_event_listener_untyped("storage", move |_| {
        store.transparency.set(crate::prefs::load_transparency());
    });
    // The backend holds window close and quit while there are unsaved edits.
    Effect::new(move |was: Option<bool>| {
        #[derive(Serialize)]
        struct Args {
            unsaved: bool,
        }
        let unsaved = store.dirty.with(Option::is_some);
        if was != Some(unsaved) {
            spawn_local(async move {
                let _ = invoke::<_, ()>("set_unsaved", &Args { unsaved }).await;
            });
        }
        unsaved
    });
    crate::overview::start_refresh(store);
    crate::power::every(
        || crate::power::prefs().details,
        move || {
            if logic::refreshes_details(
                store.cluster.with_untracked(Option::is_some),
                store.selected.with_untracked(Option::is_some),
                selected_has_details(store),
                store.detail_tab.get_untracked() == DetailTab::Details,
            ) {
                crate::pod_detail::load(store, true);
            }
        },
    );

    // (Re)start the watch whenever the cluster, kind or namespace changes.
    Effect::new(move |_| {
        #[derive(Serialize)]
        struct Args {
            kind: KindRef,
            namespace: Option<String>,
        }
        let connected = store.cluster.with(Option::is_some);
        store.watch_retry.track();
        let kind = store.kind.get();
        let namespace = store.namespace.get();
        if store.needs_overview() {
            store.table.set(None);
            store.selected.set(None);
            store.multi.set(vec![]);
            if connected {
                spawn_local(async move {
                    let _ = invoke::<_, ()>("stop_watch", &NoArgs {}).await;
                });
            }
            return;
        }
        let Some(kind) = kind.filter(|_| connected) else { return };
        store.table.set(None);
        store.selected.set(None);
        store.multi.set(vec![]);
        store.anchor.set(None);
        // Backend ids are sequential; anything older than the next one is stale.
        store.min_watch_id.update(|id| *id += 1);
        spawn_local(async move {
            match invoke::<_, u64>("watch_resources", &Args { kind, namespace }).await {
                Ok(id) => store.min_watch_id.update(|min| *min = (*min).max(id)),
                Err(e) => store.error.set(Some(e)),
            }
        });
    });

    let scene = crate::connect_scene::follow(store);
    // Traces and Port Forwards work without a connection, so they stay in view.
    let scene_shows = Memo::new(move |_| {
        scene.stage.get() != Stage::Idle && logic::page_needs_cluster(store.traces_open.get(), store.forwards_open.get(), store.no_clusters.get())
    });

    view! {
        <div class="app">
            <TopBar store=store />
            <div
                class="body"
                class:connecting=move || scene_shows.get() && scene.stage.get() == Stage::Connecting
                class:landing=move || scene.landing.get()
                style=move || scene_shows.get().then(|| scene.colours())
            >
                <Sidebar store=store />
                <main class="main">
                    {move || match logic::page(
                        store.traces_open.get(),
                        store.forwards_open.get(),
                        store.no_clusters.get(),
                        store.disconnected.with(Option::is_some),
                        store.overview_open.get(),
                    ) {
                        Page::Traces => view! { <crate::trace_review::TracesPage store=store /> }.into_any(),
                        Page::Forwards => view! { <crate::forward::ForwardsPage store=store /> }.into_any(),
                        Page::NoClusters => view! { <NoClusters /> }.into_any(),
                        Page::Disconnected => view! { <Disconnected store=store /> }.into_any(),
                        Page::Overview => view! { <crate::overview::Overview store=store /> }.into_any(),
                        Page::Resources => view! { <ResourceView store=store /> }.into_any(),
                    }}
                </main>
                <DetailPanel store=store />
                <Show when=move || scene_shows.get()>
                    <crate::connect_scene::ConnectScene store=store scene=scene />
                </Show>
            </div>
            <UnlockDialog store=store />
            <crate::delete::DeleteDialog store=store />
            <crate::workload::WorkloadDialog store=store />
            <crate::bulk::BulkDialog store=store />
            <DiscardDialog store=store />
            <SettingsDialog store=store />
            <crate::clusters::ManageClustersDialog store=store />
            <crate::add_cluster::AddClusterDialog store=store />
            <crate::namespace::NewNamespaceDialog store=store />
            <crate::forward::ForwardDialog store=store />
            <crate::upload::UploadDialog store=store />
            <crate::download::DownloadDialog store=store />
            <crate::trace::TraceDialog store=store />
            <crate::trace::TraceSavedDialog store=store />
            <crate::trace::TraceQuitDialog store=store />
            <crate::trace::TraceSwitchDialog store=store />
            <crate::rightsize::ApplyDialog store=store />
            <crate::capture::CaptureDialog store=store />
            {move || store.notice.get().map(|n| view! {
                <div class="notice-bar" role="status" on:click=move |_| store.notice.set(None)>{n}<span class="dismiss">"×"</span></div>
            })}
            {move || store.error.get().map(|e| view! {
                <div class="error-bar" on:click=move |_| store.error.set(None)>{e}<span class="dismiss">"×"</span></div>
            })}
        </div>
    }
}

/// Shown instead of the page when the kubeconfig has no contexts.
#[component]
fn NoClusters() -> impl IntoView {
    view! {
        <div class="disconnected">
            <h1>"No clusters"</h1>
            <p class="muted">
                "Your kubeconfig has no contexts. Add one with File › Manage Clusters…, or with kubectl or your cloud's CLI: it shows up here as soon as it's added."
            </p>
        </div>
    }
}

/// Shown instead of the page when connecting failed or the connection was
/// lost: nothing retries until Connect is clicked.
#[component]
fn Disconnected(store: Store) -> impl IntoView {
    let connect = move |_| {
        if let Some(ctx) = store.context.get_untracked() {
            guard(store, move || spawn_local(store.connect(ctx)));
        }
    };
    view! {
        <div class="disconnected">
            <h1>{move || store.context.with(|c| logic::not_connected_title(c.as_deref()))}</h1>
            <p class="muted">
                "Stopped trying after repeated failures. If your credentials have expired, sign in again, then Connect."
            </p>
            <pre class="reason">{move || store.disconnected.get()}</pre>
            <button class="btn primary" prop:disabled=move || store.connecting.get() on:click=connect>
                {move || logic::connect_label(store.connecting.get())}
            </button>
        </div>
    }
}

#[component]
fn TopBar(store: Store) -> impl IntoView {
    // A change held by the discard prompt shows the old choice until the
    // user discards.
    let on_namespace = move |ns: String| guard(store, move || store.namespace.set(logic::namespace_choice(ns)));
    let namespaces = Signal::derive(move || {
        let mut choices = vec![Choice::new("", "All namespaces")];
        store.cluster.with(|c| choices.extend(plain(c.iter().flat_map(|c| c.namespaces.iter().cloned()))));
        choices
    });

    view! {
        <header class="topbar">
            <span class="brand">"Subduer"</span>
            <div class="field">
                <span id="context-label">"Context"</span>
                <crate::context_picker::ContextPicker store=store />
            </div>
            // The Cluster and Node pages are cluster-wide, so the namespace means nothing there.
            <Show when=move || !store.needs_overview()>
                <div class="field">
                    <span aria-hidden="true">"Namespace"</span>
                    <Dropdown
                        label="Namespace"
                        choices=namespaces
                        value=Signal::derive(move || store.namespace.get().unwrap_or_default())
                        on_pick=on_namespace
                        disabled=Signal::derive(move || store.cluster.with(Option::is_none))
                    />
                </div>
            </Show>
            <span class="spacer"></span>
            {move || store.connecting.get().then(|| view! { <span class="muted">"Connecting…"</span> })}
            <crate::trace::TraceButton store=store />
            <LockToggle store=store />
        </header>
    }
}

async fn set_unlocked(store: Store, context: String, unlocked: bool) {
    #[derive(Serialize)]
    struct Args {
        context: String,
        unlocked: bool,
    }
    if let Err(e) = invoke::<_, ()>("set_unlocked", &Args { context, unlocked }).await {
        store.error.set(Some(e));
    }
    store.refresh_contexts().await;
}

#[component]
fn LockToggle(store: Store) -> impl IntoView {
    let toggle = move |_| {
        let Some(ctx) = store.current_context() else { return };
        if ctx.unlocked {
            spawn_local(set_unlocked(store, ctx.name, false));
        } else {
            store.unlock_prompt.set(Some(ctx));
        }
    };

    view! {
        {move || store.current_context().map(|ctx| {
            let (class, label, title) = logic::lock_look(ctx.unlocked, ctx.prod_like);
            view! { <button class=class title=title on:click=toggle><crate::icons::LockIcon open=ctx.unlocked />{label}</button> }
        })}
    }
}

/// Confirms unlocking; production-like contexts must have their name typed out.
/// That's the one typed confirmation they get: once writable, each change asks
/// only for a plain OK.
#[component]
fn UnlockDialog(store: Store) -> impl IntoView {
    let typed = RwSignal::new(String::new());
    view! {
        {move || store.unlock_prompt.get().map(|ctx| {
            let name = ctx.name.clone();
            let prod = ctx.prod_like;
            let ok = {
                let name = name.clone();
                move || typed.with(|t| logic::unlock_ok(prod, t, &name))
            };
            let cancel = move || {
                typed.set(String::new());
                store.unlock_prompt.set(None);
                store.pending_delete.set(None);
                store.pending_workload.set(None);
                store.pending_bulk.set(None);
                store.pending_exec.set(None);
                store.pending_upload.set(None);
                store.pending_new_namespace.set(false);
            };
            let confirm = {
                let name = name.clone();
                move |_| {
                    typed.set(String::new());
                    store.unlock_prompt.set(None);
                    let name = name.clone();
                    spawn_local(async move {
                        set_unlocked(store, name.clone(), true).await;
                        // A delete that asked for the unlock continues to its own confirmation.
                        if let Some(mut target) = store.pending_delete.get_untracked()
                            && target.context.name == name
                        {
                            target.context.unlocked = true;
                            store.delete_prompt.set(Some(target));
                        }
                        store.pending_delete.set(None);
                        if let Some(mut target) = store.pending_workload.get_untracked()
                            && target.context.name == name
                        {
                            target.context.unlocked = true;
                            store.workload_prompt.set(Some(target));
                        }
                        store.pending_workload.set(None);
                        if let Some(mut target) = store.pending_bulk.get_untracked()
                            && target.context.name == name
                        {
                            target.context.unlocked = true;
                            store.bulk_prompt.set(Some(target));
                        }
                        store.pending_bulk.set(None);
                        if let Some((context, target)) = store.pending_exec.get_untracked()
                            && context == name
                        {
                            crate::exec::open(store, target);
                        }
                        store.pending_exec.set(None);
                        if store.pending_new_namespace.get_untracked() {
                            store.new_namespace.set(true);
                        }
                        store.pending_new_namespace.set(false);
                        if let Some(prompt) = store.pending_upload.get_untracked()
                            && prompt.context == name
                        {
                            store.upload_prompt.set(Some(prompt));
                        }
                        store.pending_upload.set(None);
                    });
                }
            };
            view! {
                <Modal on_cancel=move |()| cancel() prod=prod>
                        <h2>"Allow changes?"</h2>
                        {if prod {
                            view! {
                                <p><strong>{name.clone()}</strong>" looks like "<strong>"PRODUCTION"</strong>"."</p>
                                <p>"Type the context name to allow changes:"</p>
                                <input
                                    class="confirm-input"
                                    prop:value=move || typed.get()
                                    on:input=move |ev| typed.set(event_target_value(&ev))
                                />
                            }.into_any()
                        } else {
                            view! { <p>"Context "<strong>{name.clone()}</strong>" will become writable for this session."</p> }.into_any()
                        }}
                        <div class="modal-actions">
                            <button on:click=move |_| cancel()>"Cancel"</button>
                            <button class="danger" prop:disabled=move || !ok() on:click=confirm>"Allow changes"</button>
                        </div>
                </Modal>
            }
        })}
    }
}

#[component]
fn Sidebar(store: Store) -> impl IntoView {
    let width = crate::pane::PaneWidth::load(crate::logic::pane::SIDEBAR);
    let in_category = move |category: Category| {
        store.kind_filter.with(|filter| store.cluster.with(|c| logic::kinds_in(c.as_ref(), category, filter)))
    };
    let sections = move || {
        store
            .section_order
            .get()
            .into_iter()
            .map(|category| (category, in_category(category)))
            .filter(|(_, kinds)| !kinds.is_empty())
            .collect::<Vec<_>>()
    };

    view! {
        <nav class="sidebar" style=move || width.style()>
            <input
                class="search"
                type="search"
                placeholder="Filter kinds…"
                prop:value=move || store.kind_filter.get()
                on:input=move |ev| store.kind_filter.set(event_target_value(&ev))
            />
            <div class="kinds">
                <div class="top-level-kinds">
                    <Show when=move || logic::kind_matches_text("Cluster", &store.kind_filter.get().to_lowercase())>
                        <button
                            class="kind"
                            class:active=move || logic::cluster_active(store.overview_open.get(), store.forwards_open.get(), store.traces_open.get())
                            on:click=move |_| guard(store, move || {
                                store.forwards_open.set(false);
                                store.traces_open.set(false);
                                store.overview_open.set(true);
                            })
                        ><crate::icons::ClusterIcon /><span class="kind-label">"Cluster"</span></button>
                    </Show>
                    <Show when=move || logic::kind_matches_text("Port Forwards", &store.kind_filter.get().to_lowercase())>
                        <button
                            class="kind"
                            class:active=move || logic::forwards_active(store.forwards_open.get(), store.traces_open.get())
                            title="Running port-forwards"
                            on:click=move |_| guard(store, move || {
                                store.selected.set(None);
                                store.multi.set(vec![]);
                                store.traces_open.set(false);
                                store.forwards_open.set(true);
                            })
                        >
                            <crate::icons::ForwardIcon />
                            <span class="kind-label">"Port Forwards"</span>
                            {move || {
                                let n = store.forwards.with(Vec::len);
                                (n > 0).then(|| view! { <span class="count">{n}</span> })
                            }}
                        </button>
                    </Show>
                    <Show when=move || logic::kind_matches_text("Traces", &store.kind_filter.get().to_lowercase())>
                        <button
                            class="kind"
                            class:active=move || store.traces_open.get()
                            title="Recorded usage, for right-sizing"
                            on:click=move |_| crate::trace_review::open_page(store)
                        >
                            <crate::icons::TracesIcon />
                            <span class="kind-label">"Traces"</span>
                            {move || store.trace.with(Option::is_some).then(|| view! { <span class="rec-dot" title="Recording" aria-label="Recording"></span> })}
                        </button>
                    </Show>
                    {move || kind_list(store, Category::TopLevel, in_category(Category::TopLevel))}
                </div>
                {move || sections().into_iter().map(|(category, kinds)| {
                    // Searching shows every match, even in collapsed sections.
                    let open = move || store.kind_filter.with(|f| store.expanded.with(|e| logic::section_open(f, e, category)));
                    let toggle = move |_| store.expanded.update(|c| logic::toggle_section(c, category));
                    let is_dragging = move || store.dragging.get() == Some(category);
                    let is_target = move || logic::is_drop_target(store.drop_target.get(), store.dragging.get(), category);
                    view! {
                        <div
                            class=logic::kind_section_class(category)
                            class:dragging=is_dragging
                            class:drop-target=is_target
                            on:dragover=move |ev: web_sys::DragEvent| {
                                if store.dragging.get_untracked().is_some() {
                                    ev.prevent_default();
                                    store.drop_target.set(Some(category));
                                }
                            }
                            on:drop=move |ev: web_sys::DragEvent| {
                                ev.prevent_default();
                                if let Some(moved) = store.dragging.get_untracked() {
                                    move_section(store, moved, category);
                                }
                                end_drag(store);
                            }
                        >
                            <button
                                class="kind-section-title"
                                draggable="true"
                                title="Drag to reorder"
                                on:click=toggle
                                on:dragstart=move |ev: web_sys::DragEvent| {
                                    // WebKit only starts a drag when data is set.
                                    if let Some(dt) = ev.data_transfer() {
                                        dt.set_effect_allowed("move");
                                        let _ = dt.set_data("text/plain", category.label());
                                    }
                                    store.dragging.set(Some(category));
                                }
                                on:dragend=move |_| end_drag(store)
                            >
                                <crate::icons::Chevron open=Signal::derive(open) />
                                <crate::icons::CategoryIcon category=category />
                                <span class="kind-label">{category.label()}</span>
                            </button>
                            <Show when=open>
                                {kind_list(store, category, kinds.clone())}
                            </Show>
                        </div>
                    }
                }).collect_view()}
            </div>
        </nav>
        <crate::pane::PaneResizer pane=width label="navigation" />
    }
}

/// Moves `moved` to where `target` is, shifting the sections in between.
fn move_section(store: Store, moved: Category, target: Category) {
    if moved == target {
        return;
    }
    store.section_order.update(|order| logic::reorder(order, moved, target));
    crate::prefs::save_section_order(&store.section_order.get_untracked());
}

fn end_drag(store: Store) {
    store.dragging.set(None);
    store.drop_target.set(None);
}

/// Kind buttons for one section. Custom resources get a sub-heading per API group.
fn kind_list(store: Store, category: Category, kinds: Vec<KindRef>) -> impl IntoView {
    let headings = logic::group_headings(category.groups_by_api_group(), &kinds);
    kinds
        .into_iter()
        .zip(headings)
        .map(|(k, heading)| {
            let heading = heading
                .then(|| {
                    view! {
                        <div class="kind-group-title">
                            <crate::icons::GroupIcon group=k.group.clone() />
                            <span class="kind-label">{k.group.clone()}</span>
                        </div>
                    }
                });
            let key = k.key();
            let active = move || {
                let (overview, forwards, traces) = (store.overview_open.get(), store.forwards_open.get(), store.traces_open.get());
                store.kind.with(|cur| logic::kind_active(overview, forwards, traces, cur.as_ref(), &key))
            };
            let label = k.kind.clone();
            let title = logic::kind_title(&k);
            let icon = view! {
                <crate::icons::KindIcon kind=k.clone() custom=category.groups_by_api_group() />
            };
            view! {
                {heading}
                <button
                    class="kind"
                    class:active=active
                    title=title
                    on:click=move |_| {
                        let k = k.clone();
                        guard(store, move || {
                            store.overview_open.set(false);
                            store.forwards_open.set(false);
                                store.traces_open.set(false);
                            store.kind.set(Some(k));
                        })
                    }
                >{icon}<span class="kind-label">{label}</span></button>
            }
        })
        .collect_view()
}

#[component]
fn ResourceView(store: Store) -> impl IntoView {

    let rows = move || {
        let filter = store.row_filter.get();
        let Some(table) = store.table.get() else { return vec![] };
        let table_id = store.kind.get_untracked().map(|k| k.key()).unwrap_or_default();
        let by = store.sorts.by(&table_id, &logic::column_headers(&table.columns));
        logic::table_rows(table, &filter, by, crate::sort::js_date)
    };

    let header = move || {
        let kind = store.kind.get();
        let title = kind.as_ref().map(|k| k.kind.clone()).unwrap_or_default();
        let scope = store.namespace.with(|ns| logic::scope_text(kind.as_ref(), ns.as_deref()));
        let count = if store.node_page() {
            store.overview.with(|o| o.as_ref().map(|o| o.nodes.len()))
        } else {
            store.table.get().map(|t| t.rows.len())
        };
        view! {
            <h1>{title}</h1>
            <span class="muted">{scope}</span>
            {count.map(|n| view! { <span class="count">{n}</span> })}
        }
    };

    view! {
        <div class="resource-header">
            {header}
            <span class="spacer"></span>
            <crate::namespace::NewNamespaceButton store=store />
            {move || store.node_page().then(|| view! { <crate::overview::RefreshStatus store=store /> })}
            <input
                class="search"
                type="search"
                placeholder="Filter by name…"
                prop:value=move || store.row_filter.get()
                on:input=move |ev| store.row_filter.set(event_target_value(&ev))
            />
        </div>
        {move || store.table.with(|t| t.as_ref().and_then(logic::watch_problem)).map(|(e, stopped)| if stopped {
            view! {
                <div class="warn">
                    "Stopped after repeated failures: " {e}
                    " "<button class="btn small" on:click=move |_| store.watch_retry.update(|n| *n += 1)>"Retry"</button>
                </div>
            }.into_any()
        } else {
            view! { <div class="warn">"Watch error (retrying): " {e}</div> }.into_any()
        })}
        {move || store.node_page().then(|| store.overview_error.get()).flatten().map(|e| view! {
            <div class="warn">{e}</div>
        })}
        <div class="table-wrap">
            {move || if store.node_page() {
                view! { <crate::overview::NodePage store=store /> }.into_any()
            } else { match store.table.get() {
                None if store.cluster.with(Option::is_some) => view! { <p class="muted loading pad">"Loading…"</p> }.into_any(),
                None => view! { <p class="muted pad">"Not connected."</p> }.into_any(),
                Some(table) => {
                    let table_id = store.kind.get_untracked().map(|k| k.key()).unwrap_or_default();
                    let single_ns = store.namespace.get().is_some();
                    let headers = logic::visible_headers(&table.columns, single_ns);
                    let style = {
                        let table_id = table_id.clone();
                        move || store.col_widths.table_style(&table_id, &headers)
                    };
                    view! {
                    <table class="resources" class:fixed={let t = table_id.clone(); move || store.col_widths.has_table(&t)} style=style>
                        <thead><tr>
                            {visible(&table.columns, single_ns)
                                .map(|(_, c)| {
                                    let title = logic::column_title(c.kind);
                                    view! {
                                        <ResizableTh
                                            widths=store.col_widths
                                            table=table_id.clone()
                                            header=c.header.clone()
                                            class=column_class(c.kind)
                                            title=title
                                            sorts=store.sorts
                                        />
                                    }
                                })
                                .collect_view()}
                        </tr></thead>
                        <tbody>
                            <For
                                each=rows
                                key=|r| r.clone()
                                children=move |row| {
                                    let columns = store.table.with_untracked(|t| t.as_ref().map(|t| t.columns.clone()).unwrap_or_default());
                                    let single_ns = store.namespace.get_untracked().is_some();
                                    let id = row.id.clone();
                                    let selected = move || {
                                        store.selected.with(|s| s.as_ref().is_some_and(|s| s.id == id))
                                            || store.multi.with(|m| m.iter().any(|r| r.id == id))
                                    };
                                    let clicked = row.clone();
                                    let cells = visible(&columns, single_ns)
                                        .filter_map(|(i, c)| row.cells.get(i).map(|v| cell_view(store, c.kind, v.clone())))
                                        .collect_view();
                                    view! {
                                        <tr
                                            class:selected=selected
                                            // Shift-click would select the page's text.
                                            on:mousedown=move |ev: web_sys::MouseEvent| {
                                                if ev.shift_key() || ev.meta_key() || ev.ctrl_key() {
                                                    ev.prevent_default();
                                                }
                                            }
                                            on:click=move |ev: web_sys::MouseEvent| {
                                                let how = crate::logic::bulk::Click { range: ev.shift_key(), toggle: ev.meta_key() || ev.ctrl_key() };
                                                let shown = untrack(rows);
                                                crate::bulk::row_click(store, clicked.clone(), how, &shown);
                                            }
                                        >
                                            {cells}
                                        </tr>
                                    }
                                }
                            />
                        </tbody>
                    </table>
                    }.into_any()
                }
            }}}
        </div>
    }
}

pub(crate) fn cell_view(store: Store, kind: ColumnKind, value: String) -> AnyView {
    let class = column_class(kind);
    match kind {
        ColumnKind::Age => {
            let age = move || format_age(store.now.get(), &value);
            view! { <td class=class>{age}</td> }.into_any()
        }
        ColumnKind::Containers => view! { <td><ContainerIcons cell=value /></td> }.into_any(),
        ColumnKind::LongText => {
            let title = value.clone();
            view! { <td class=class title=title>{value}</td> }.into_any()
        }
        ColumnKind::Badge => {
            // e.g. "Completed (OOM)" -> badge-completed-oom
            let badge = crate::workload_detail::badge_class(&value);
            view! { <td><span class=badge>{value}</span></td> }.into_any()
        }
        _ => view! { <td class=class>{value}</td> }.into_any(),
    }
}

/// One icon per container. Each state has its own symbol, so colour is never
/// the only cue: ✓ running, ◐ starting, ■ stopped (exited cleanly), ✕ failed.
#[component]
fn ContainerIcons(cell: String) -> impl IntoView {
    view! {
        <span class="ctr-icons">
            {containers::decode(&cell).into_iter().map(container_icon).collect_view()}
        </span>
    }
}

#[component]
pub(crate) fn ContainerIcon(c: containers::Container) -> impl IntoView {
    container_icon(c)
}

fn container_icon(c: containers::Container) -> impl IntoView {
    let (class, title, aria) = logic::container_look(&c);
    let shape = match c.state {
        State::Running => view! {
            <circle cx="7" cy="7" r="6.5" fill="currentColor" />
            <path d="M4 7.2 L6.1 9.2 L10 5" fill="none" stroke="var(--icon-ink)" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
        }
        .into_any(),
        State::Starting => view! {
            <circle cx="7" cy="7" r="5.6" fill="none" stroke="currentColor" stroke-width="1.6" />
            <path d="M7 1.4 A5.6 5.6 0 0 0 7 12.6 Z" fill="currentColor" />
        }
        .into_any(),
        State::Stopped => view! {
            <circle cx="7" cy="7" r="5.6" fill="none" stroke="currentColor" stroke-width="1.6" />
            <rect x="4.9" y="4.9" width="4.2" height="4.2" rx="0.6" fill="currentColor" />
        }
        .into_any(),
        State::Failed => view! {
            <circle cx="7" cy="7" r="6.5" fill="currentColor" />
            <path d="M4.8 4.8 L9.2 9.2 M9.2 4.8 L4.8 9.2" stroke="var(--icon-ink)" stroke-width="1.8" stroke-linecap="round" />
        }
        .into_any(),
    };
    view! {
        <span class=class title=title role="img" aria-label=aria>
            <svg width="14" height="14" viewBox="0 0 14 14">{shape}</svg>
        </span>
    }
}

pub(crate) fn selected_is_pod(store: Store) -> bool {
    store.kind.with_untracked(|k| logic::is_kind(k.as_ref(), "core/Pod"))
}

/// Pods, workloads and the Config section's kinds get a Details tab besides YAML.
fn selected_has_details(store: Store) -> bool {
    store.kind.with_untracked(|k| logic::has_details(k.as_ref()))
}

/// Runs `then` now, or, if there are unsaved edits, once the user chooses to
/// discard them. Edits are never saved on the way out: only Save saves. A
/// clean edit in progress just ends.
pub(crate) fn guard(store: Store, then: impl FnOnce() + 'static) {
    if store.dirty.with_untracked(Option::is_some) {
        store.discard_then.set_value(Some(Box::new(then)));
        store.discard_prompt.set(true);
    } else {
        store.editing.set(false);
        then();
    }
}

/// Settings: Appearance as preview cards (Auto where the system reports one,
/// Light, Dark). Changes apply straight away, in every window.
#[component]
fn SettingsDialog(store: Store) -> impl IntoView {
    use crate::prefs::Theme;
    let auto = crate::prefs::auto_supported();
    let choose = move |t: Theme| {
        crate::prefs::save_theme(t);
        crate::prefs::apply_theme(t);
        store.theme.set(t);
    };
    let close = move || store.settings_open.set(false);
    let transparency = move |_| {
        let on = !store.transparency.get_untracked();
        crate::prefs::save_transparency(on);
        store.transparency.set(on);
    };
    let card = move |t: Theme, label: &'static str| {
        // Auto shows both, split diagonally, like the system's own setting.
        let preview = match t {
            Theme::Light => view! { <img src="assets/appearance-light.jpg" alt="" /> }.into_any(),
            Theme::Dark => view! { <img src="assets/appearance-dark.jpg" alt="" /> }.into_any(),
            Theme::Auto => view! {
                <img src="assets/appearance-light.jpg" alt="" />
                <img class="split" src="assets/appearance-dark.jpg" alt="" />
            }
            .into_any(),
        };
        view! {
            <button
                class="theme-card"
                class:on=move || store.theme.get() == t
                aria-pressed=move || (store.theme.get() == t).to_string()
                on:click=move |_| choose(t)
            >
                <span class="theme-preview">{preview}</span>
                <span class="theme-name">{label}</span>
            </button>
        }
    };
    let note = move || logic::theme_note(store.theme.get());
    move || {
        store.settings_open.get().then(|| view! {
            <Modal on_cancel=move |()| close() wide=true dismiss_outside=true>
                    <h2>"Settings"</h2>
                    <fieldset class="settings-group">
                        <legend>"Appearance"</legend>
                        <div class="theme-cards" role="group" aria-label="Appearance">
                            {auto.then(|| card(Theme::Auto, "Auto"))}
                            {card(Theme::Light, "Light")}
                            {card(Theme::Dark, "Dark")}
                        </div>
                        <p class="muted small settings-note">{note}</p>
                        {move || store.transparency_supported.get().then(|| view! {
                            <label class="check settings-check">
                                <input type="checkbox" prop:checked=move || store.transparency.get() on:change=transparency />
                                "Transparency"
                            </label>
                            <p class="muted small settings-note">"Lets the desktop show through the sidebar and top bar."</p>
                        })}
                    </fieldset>
                    <RefreshSettings />
                    <div class="modal-actions">
                        <button class="primary" on:click=move |_| close()>"Done"</button>
                    </div>
            </Modal>
        })
    }
}

/// Settings › Refresh: how often each background refresh runs with the
/// window in front and behind other windows, and how much slower on battery.
/// Changes apply straight away, in every window.
#[component]
fn RefreshSettings() -> impl IntoView {
    use crate::logic::power::{self as p, Intervals};
    use crate::power::{RefreshPrefs, prefs, save_prefs};
    type Field = fn(&mut RefreshPrefs) -> &mut Intervals;
    let row = |label: &'static str, field: Field| {
        let get = move || {
            let mut current = prefs();
            *field(&mut current)
        };
        let set = move |change: &dyn Fn(&mut Intervals)| {
            let mut next = prefs();
            change(field(&mut next));
            save_prefs(next);
        };
        view! {
            <span>{label}</span>
            <Dropdown
                label=format!("{label}, in front")
                choices=p::FRONT_CHOICES.map(|c| Choice::new(p::choice_value(Some(c)), p::choice_text(Some(c)))).to_vec()
                value=Signal::derive(move || p::choice_value(Some(get().front)))
                on_pick=move |v: String| if let Some(secs) = p::choice_from(&v) { set(&|i| i.front = secs) }
            />
            <Dropdown
                label=format!("{label}, in background")
                choices=p::BACK_CHOICES.map(|c| Choice::new(p::choice_value(c), p::choice_text(c))).to_vec()
                value=Signal::derive(move || p::choice_value(get().back))
                on_pick=move |v: String| {
                    let back = p::choice_from(&v);
                    set(&|i| i.back = back);
                }
            />
        }
    };
    let battery = move |v: String| {
        if let Ok(factor) = v.parse() {
            save_prefs(RefreshPrefs { battery_factor: factor, ..prefs() });
        }
    };
    view! {
        <fieldset class="settings-group">
            <legend>"Refresh"</legend>
            <div class="refresh-grid">
                <span></span>
                <span class="muted small">"In front"</span>
                <span class="muted small">"In background"</span>
                {row("Connection check", |r| &mut r.connection)}
                {row("Cluster overview", |r| &mut r.overview)}
                {row("Details", |r| &mut r.details)}
            </div>
            <div class="field refresh-battery">
                <span aria-hidden="true">"On battery or in Low Power Mode, background windows refresh"</span>
                <Dropdown
                    label="On battery or in Low Power Mode, background windows refresh"
                    choices=p::BATTERY_CHOICES.map(|f| Choice::new(f.to_string(), p::battery_text(f))).to_vec()
                    value=Signal::derive(move || prefs().battery_factor.to_string())
                    on_pick=battery
                />
            </div>
            <p class="muted small settings-note">
                "Hidden and minimised windows don't refresh or receive updates, and catch up when shown. "
                "A slower connection check takes longer to notice a dropped VPN."
            </p>
        </fieldset>
    }
}

/// "Discard unsaved changes?", shown by [`guard`].
#[component]
fn DiscardDialog(store: Store) -> impl IntoView {
    let keep = move || {
        store.discard_then.set_value(None);
        store.discard_prompt.set(false);
    };
    let discard = move |_| {
        store.discard_prompt.set(false);
        store.dirty.set(None);
        store.editing.set(false);
        let then = store.discard_then.try_update_value(Option::take).flatten();
        if let Some(then) = then {
            then();
        }
    };
    move || {
        store.discard_prompt.get().then(|| {
            let what = logic::dirty_what(store.dirty.get_untracked());
            view! {
                <Modal on_cancel=move |()| keep()>
                        <h2>"Discard unsaved changes?"</h2>
                        <p>"Your edits to "<strong class="mono">{what}</strong>" haven't been saved."</p>
                        <p>"If you continue, they're lost. Nothing is saved unless you click "<strong>"Save…"</strong></p>
                        <div class="modal-actions">
                            <button class="danger" on:click=discard>"Discard changes"</button>
                            <button class="primary" autofocus on:click=move |_| keep()>"Keep editing"</button>
                        </div>
                </Modal>
            }
        })
    }
}

pub(crate) fn selected_is_object(store: Store) -> bool {
    store.kind.with_untracked(|k| logic::is_object(k.as_ref()))
}

/// Switches to the Pod list and selects one pod once it's listed.
pub(crate) fn open_pod(store: Store, namespace: String, name: String) {
    open_object(store, "core/Pod", Some(namespace), name);
}

/// Switches to the list of `kind_key` (e.g. `batch/Job`) and selects one
/// object once it's listed.
pub(crate) fn open_object(store: Store, kind_key: &str, namespace: Option<String>, name: String) {
    let kind_key = kind_key.to_owned();
    guard(store, move || open_object_now(store, &kind_key, namespace, name));
}

fn open_object_now(store: Store, kind_key: &str, namespace: Option<String>, name: String) {
    let plan = store.cluster.with_untracked(|c| {
        let kinds = c.as_ref().map_or(&[][..], |c| &c.kinds[..]);
        store.kind.with_untracked(|k| logic::open_plan(kinds, kind_key, namespace, name, k.as_ref(), store.namespace.get_untracked()))
    });
    match plan {
        OpenPlan::Missing(e) => store.error.set(Some(e)),
        OpenPlan::List { kind, namespace } => {
            store.overview_open.set(false);
            store.forwards_open.set(false);
            store.traces_open.set(false);
            store.selected.set(None);
            store.namespace.set(namespace);
            store.kind.set(Some(kind));
        }
        OpenPlan::Select { kind, id, filter, same_list } => {
            store.overview_open.set(false);
            store.forwards_open.set(false);
            store.traces_open.set(false);
            if store.namespace.with_untracked(|f| *f != filter) {
                store.namespace.set(filter);
            }
            if same_list && let Some(row) = store.table.with_untracked(|t| t.as_ref().and_then(|t| logic::pending_row(t, Some(&id)))) {
                select_row(store, row);
                return;
            }
            store.pending_select.set(Some(id));
            store.kind.set(Some(kind));
        }
    }
}

pub(crate) fn select_row(store: Store, row: ResourceRow) {
    if store.multi.with_untracked(|m| !m.is_empty()) {
        store.multi.set(vec![]);
    }
    store.yaml.set(None);
    store.pod.set(None);
    store.workload.set(None);
    store.object.set(None);
    store.editing.set(false);
    store.pod_history.set(None);
    store.revealed.set(HashMap::new());
    store.images.set(HashMap::new());
    store.selected.set(Some(row));
    if selected_has_details(store) {
        store.detail_tab.set(DetailTab::Details);
        crate::pod_detail::load(store, false);
    } else {
        store.detail_tab.set(DetailTab::Yaml);
        load_yaml(store);
    }
}

fn load_yaml(store: Store) {
    #[derive(Serialize)]
    struct Args {
        kind: KindRef,
        namespace: Option<String>,
        name: String,
    }
    let Some(kind) = store.kind.get_untracked() else { return };
    let Some(row) = store.selected.get_untracked() else { return };
    spawn_local(async move {
        let args = Args {
            kind,
            namespace: row.namespace.clone(),
            name: row.name.clone(),
        };
        let result = invoke::<_, String>("get_yaml", &args).await;
        // Ignore the response if the user has moved on.
        if store.selected.with_untracked(|s| s.as_ref().is_some_and(|s| s.id == row.id)) {
            store.yaml.set(Some(result));
        }
    });
}

/// Starts a port-forward to a Service; hidden for other kinds.
#[component]
fn ServiceForwardButton(store: Store, row: ResourceRow) -> impl IntoView {
    move || {
        store.kind.with(|k| logic::is_kind(k.as_ref(), "core/Service")).then_some(())?;
        let namespace = row.namespace.clone()?;
        let source = subduer_types::ForwardSource::Service { service: row.name.clone() };
        Some(view! {
            <button
                class="btn small"
                title="Forward a local port to this service"
                on:click=move |_| crate::forward::request(store, namespace.clone(), source.clone())
            >"Forward"</button>
        })
    }
}

/// Opens merged logs for a workload's pods; hidden for other kinds.
#[component]
fn WorkloadLogsButton(store: Store, row: ResourceRow) -> impl IntoView {
    move || {
        let kind = store.kind.get().filter(subduer_types::has_workload_logs)?;
        let namespace = row.namespace.clone()?;
        let title = logic::workload_logs_title(&kind, &row.name);
        let target = subduer_types::LogTarget {
            namespace,
            source: subduer_types::LogSource::Workload { kind, name: row.name.clone() },
            filter: None,
        };
        Some(view! {
            <button
                class="btn small"
                title=title
                on:click=move |_| crate::logs::open(target.clone(), move |e| store.error.set(Some(e)))
            >"Logs"</button>
        })
    }
}

/// Opens the logs the loaded details point to (an operator's controller,
/// filtered to this object); hidden until they load, and when there are none.
#[component]
fn ObjectLogsButton(store: Store, row: ResourceRow) -> impl IntoView {
    move || {
        let target = store.object.with(|o| logic::object_logs(o.as_ref(), &row))?;
        let title = logic::object_logs_title(&target, &row.name);
        Some(view! {
            <button
                class="btn small"
                title=title
                on:click=move |_| crate::logs::open(target.clone(), move |e| store.error.set(Some(e)))
            >"Controller logs"</button>
        })
    }
}

/// Fields where Esc belongs to the typing, not the detail panel.
const TEXT_FIELD: &str = "textarea, [contenteditable]:not([contenteditable=false]), \
    input:not([type=checkbox]):not([type=radio]):not([type=button]):not([type=submit]):not([type=range]):not([type=file])";

#[component]
fn DetailPanel(store: Store) -> impl IntoView {
    let width = crate::pane::PaneWidth::load(crate::logic::pane::DETAIL);
    let close_now = move || guard(store, move || crate::bulk::clear(store));
    let several = Memo::new(move |_| store.multi.with(|m| !m.is_empty()));
    let close = move |_| close_now();
    // Esc closes the panel, unless a dialog is open (Esc is the dialog's) or a
    // text field has focus. Ignoring repeats means holding Esc closes one thing.
    let esc = window_event_listener(leptos::ev::keydown, move |ev| {
        use wasm_bindgen::JsCast;
        let in_field = ev
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|el| el.closest(TEXT_FIELD).ok().flatten().is_some());
        let selected = store.selected.with_untracked(Option::is_some) || store.multi.with_untracked(|m| !m.is_empty());
        if logic::esc_closes_panel(crate::modal::is_plain_esc(&ev), crate::modal::any_open(), selected, in_field) {
            close_now();
        }
    });
    on_cleanup(move || esc.remove());
    let show_tab = move |tab: DetailTab| {
        let switch = move || {
            store.detail_tab.set(tab);
            if logic::loads_yaml(tab == DetailTab::Yaml, store.yaml.with_untracked(Option::is_some)) {
                load_yaml(store);
            }
        };
        // Leaving Details drops an edit in progress.
        if tab == DetailTab::Yaml {
            guard(store, switch);
        } else {
            switch();
        }
    };
    view! {
        {move || several.get().then(|| view! {
            <crate::pane::PaneResizer pane=width label="details" />
            <aside class="detail" style=move || width.style()>
                <crate::bulk::BulkPanel store=store close=Callback::new(move |()| close_now()) />
            </aside>
        })}
        {move || store.selected.get().filter(|_| !several.get()).map(|row| {
            let has_details = selected_has_details(store);
            view! {
                <crate::pane::PaneResizer pane=width label="details" />
                <aside class="detail" style=move || width.style()>
                    <div class="detail-header">
                        <div>
                            <div class="detail-title">{row.name.clone()}</div>
                            <div class="muted">{row.namespace.clone().unwrap_or_default()}</div>
                        </div>
                        <div class="detail-actions">
                            <crate::namespace::FilterButton store=store row=row.clone() />
                            <ServiceForwardButton store=store row=row.clone() />
                            <WorkloadLogsButton store=store row=row.clone() />
                            <ObjectLogsButton store=store row=row.clone() />
                            <crate::workload::WorkloadButtons store=store row=row.clone() />
                            <crate::trace::TraceThisButton store=store row=row.clone() />
                            <crate::capture::CaptureButton store=store row=row.clone() />
                            <crate::delete::DeleteButton store=store row=row.clone() />
                            <crate::find::FindButton store=store />
                            <button class="close" title="Close (Esc)" on:click=close>"×"</button>
                        </div>
                    </div>
                    {has_details.then(|| view! {
                        <div class="tabs" role="tablist">
                            <button
                                role="tab"
                                class="tab"
                                class:active=move || store.detail_tab.get() == DetailTab::Details
                                on:click=move |_| show_tab(DetailTab::Details)
                            >"Details"</button>
                            <button
                                role="tab"
                                class="tab"
                                class:active=move || store.detail_tab.get() == DetailTab::Yaml
                                on:click=move |_| show_tab(DetailTab::Yaml)
                            >"YAML"</button>
                            <span class="spacer"></span>
                            {move || (store.detail_tab.get() == DetailTab::Details).then(|| view! {
                                <button
                                    class="btn small"
                                    prop:disabled=move || store.pod_loading.get()
                                    on:click=move |_| guard(store, move || crate::pod_detail::load(store, true))
                                >"Refresh"</button>
                            })}
                        </div>
                    })}
                    <crate::find::FindBar store=store root="aside.detail" />
                    <div class="detail-body">
                        {move || if store.detail_tab.get() == DetailTab::Details && has_details {
                            if selected_is_pod(store) {
                                view! { <crate::pod_detail::PodDetailView store=store /> }.into_any()
                            } else if selected_is_object(store) {
                                view! { <crate::object_detail::ObjectDetailView store=store /> }.into_any()
                            } else {
                                view! { <crate::workload_detail::WorkloadDetailView store=store /> }.into_any()
                            }
                        } else {
                            match store.yaml.get() {
                                None => view! { <p class="muted loading pad">"Loading…"</p> }.into_any(),
                                Some(Ok(yaml)) => view! {
                                    <div class="yaml-tools">
                                        <crate::editor::EditButton store=store row=row.clone() />
                                    </div>
                                    // A Secret's YAML holds its values: never searched.
                                    <pre class="yaml" data-find-skip=move || store.kind.with(|k| logic::is_kind(k.as_ref(), "core/Secret")).then_some("")>{yaml}</pre>
                                }
                                .into_any(),
                                Some(Err(e)) => view! { <p class="warn">{e}</p> }.into_any(),
                            }
                        }}
                    </div>
                </aside>
            }
        })}
    }
}

/// kubectl-style age: 45s, 12m, 5h, 3d, 2y.
pub(crate) fn format_age(now_ms: f64, created: &str) -> String {
    age_since(now_ms, js_sys::Date::parse(created))
}

#[cfg(test)]
#[path = "app_tests.rs"]
pub(crate) mod tests_unit;
