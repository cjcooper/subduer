//! IPC commands invoked from the UI. Errors are returned as display strings.

use std::sync::atomic::Ordering;

use subduer_core::types::{
    ClusterInfo, ClusterOverview, ContextList, DataChange, ImageMetadata, KindRef, ObjectDetails, PodDetails, PodHistory,
    Replicas, SecretValues, WorkloadDetails, events,
};
use subduer_core::{actions, cluster, config, contexts, image, overview, pod_details, watch, workload};
use tauri::{AppHandle, Emitter, Runtime};

use crate::{Session, Win, WindowState};

pub(crate) type CmdResult<T> = Result<T, String>;

pub(crate) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// A core error as the UI shows it.
pub(crate) fn user(e: subduer_core::Error) -> String {
    e.user_message()
}

/// Re-reads the kubeconfig every time so external edits show up.
#[tauri::command]
pub fn list_contexts(app_state: tauri::State<'_, crate::AppState>, state: Win) -> CmdResult<ContextList> {
    let kubeconfig = contexts::load_kubeconfig().map_err(err)?;
    Ok(contexts::list_contexts(&kubeconfig, &state.gate, &app_state.prod.lock().unwrap()))
}

/// How long discovering a cluster's kinds and namespaces may take once it
/// has answered. Discovery is many requests, and the client has no read
/// timeout, so a cluster that stops answering midway would otherwise hold
/// the window on "Connecting…" forever.
pub(crate) const DISCOVER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

/// What a connect returns once the user has picked another context meanwhile.
pub(crate) const SUPERSEDED: &str = "superseded by a newer connection";

#[tauri::command]
pub async fn connect<R: Runtime>(app: AppHandle<R>, state: Win, context: String) -> CmdResult<ClusterInfo> {
    state.stop_watch();
    let attempt = state.connect_attempt.fetch_add(1, Ordering::SeqCst) + 1;
    let changed = state.chosen.lock().unwrap().replace(context.clone()).as_ref() != Some(&context);
    if changed {
        crate::add_cluster::in_use_changed(&app);
    }
    let kubeconfig = contexts::load_kubeconfig().map_err(err)?;
    let client = contexts::client_for(&kubeconfig, &context).await.map_err(err)?;
    open_session(&app, &state, context, client, attempt, DISCOVER_TIMEOUT).await
}

/// Checks that the cluster answers, discovers it (within `discover_timeout`),
/// and makes it the window's session unless a newer connect (attempt) has
/// started since.
pub(crate) async fn open_session<R: Runtime>(
    app: &AppHandle<R>,
    state: &Win,
    context: String,
    client: subduer_core::kube::Client,
    attempt: u64,
    discover_timeout: std::time::Duration,
) -> CmdResult<ClusterInfo> {
    let latest = || state.connect_attempt.load(Ordering::SeqCst) == attempt;
    // One cheap request first, so an unreachable cluster (a VPN that's down)
    // fails within `CHECK_TIMEOUT` rather than partway through discovery.
    cluster::check_connection(&client).await.map_err(err)?;
    if !latest() {
        return Err(SUPERSEDED.into());
    }
    let discover = async {
        let kinds = cluster::discover_kinds(&client).await?;
        // Listing namespaces can be forbidden by RBAC; fall back to the context's default.
        let namespaces = match cluster::list_namespaces(&client).await {
            Ok(ns) => ns,
            Err(e) => {
                tracing::warn!(error = %e, "cannot list namespaces");
                vec![client.default_namespace().to_owned()]
            }
        };
        Ok::<_, subduer_core::Error>((kinds, namespaces))
    };
    let (kinds, namespaces) = match tokio::time::timeout(discover_timeout, discover).await {
        Ok(found) => found.map_err(err)?,
        Err(_) => {
            return Err(format!(
                "the cluster stopped answering while it was being read ({}s); check your network or VPN",
                discover_timeout.as_secs()
            ));
        }
    };
    {
        let mut session = state.session.write().await;
        if !latest() {
            return Err(SUPERSEDED.into());
        }
        *session = Some(Session {
            context: context.clone(),
            client,
            history: Default::default(),
        });
    }
    // With more than one main window, the Window menu tells them apart by this.
    if let Some(window) = tauri::Manager::get_webview_window(app, &state.label) {
        let _ = window.set_title(&format!("{context} · {}", app.package_info().name));
    }
    Ok(ClusterInfo {
        context,
        kinds,
        namespaces,
    })
}

/// Asked by the UI after a watch or a refresh gives up: an error means the
/// connection itself is gone (an expired token, say), and the UI offers
/// Connect instead of retrying.
#[tauri::command]
pub async fn check_connection(state: Win) -> CmdResult<()> {
    let client = connected_client(&state).await?;
    cluster::check_connection(&client).await.map_err(err)
}

/// Unlocking is confirmed in the UI (twice for production-like contexts).
#[tauri::command]
pub fn set_unlocked(state: Win, context: String, unlocked: bool) {
    tracing::info!(%context, unlocked, "safety gate changed");
    state.gate.set_unlocked(&context, unlocked);
}

/// Replaces the current watch. Snapshots arrive as `resource-table` events
/// tagged with the returned id.
#[tauri::command]
pub async fn watch_resources<R: Runtime>(
    app: AppHandle<R>,
    state: Win,
    kind: KindRef,
    namespace: Option<String>,
) -> CmdResult<u64> {
    let client = connected_client(&state).await?;
    let watch_id = state.next_watch_id.fetch_add(1, Ordering::Relaxed) + 1;
    let label = state.label.clone();
    // Held while the window can't be seen.
    let shown = tauri::Manager::state::<crate::AppState>(&app).power.shown(&label);
    let emit = move |table: subduer_core::types::ResourceTable| crate::log_err(app.emit_to(&label, events::RESOURCE_TABLE, table), "emit failed");
    let handle = tauri::async_runtime::spawn(watch::watch_table(client, kind, namespace, watch_id, shown, emit));
    if let Some(old) = state.watch.lock().unwrap().replace(handle) {
        old.abort();
    }
    Ok(watch_id)
}

#[tauri::command]
pub fn stop_watch(state: Win) {
    state.stop_watch();
}

#[tauri::command]
pub async fn get_yaml(
    state: Win,
    kind: KindRef,
    namespace: Option<String>,
    name: String,
) -> CmdResult<String> {
    let client = connected_client(&state).await?;
    cluster::get_yaml(&client, &kind, namespace.as_deref(), &name)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn cluster_overview(state: Win) -> CmdResult<ClusterOverview> {
    let (client, history) = {
        let session = state.session.read().await;
        let session = session.as_ref().ok_or("not connected to a cluster")?;
        (session.client.clone(), session.history.clone())
    };
    overview::cluster_overview(&client, &history).await.map_err(err)
}

#[tauri::command]
pub async fn pod_details(state: Win, namespace: String, name: String) -> CmdResult<PodDetails> {
    let client = connected_client(&state).await?;
    pod_details::pod_details(&client, &namespace, &name).await.map_err(err)
}

/// The pod's CPU and memory over the last hour, polled by the UI every 15 s.
#[tauri::command]
pub async fn pod_history(state: Win, namespace: String, name: String) -> CmdResult<PodHistory> {
    let (client, history) = {
        let session = state.session.read().await;
        let session = session.as_ref().ok_or("not connected to a cluster")?;
        (session.client.clone(), session.history.clone())
    };
    history.pod_history(&client, &namespace, &name).await.map_err(err)
}

/// Details tab data for a Deployment or StatefulSet.
#[tauri::command]
pub async fn workload_details(
    state: Win,
    kind: KindRef,
    namespace: String,
    name: String,
) -> CmdResult<WorkloadDetails> {
    let client = connected_client(&state).await?;
    workload::workload_details(&client, &kind, &namespace, &name)
        .await
        .map_err(user)
}

/// Last hour of a workload's CPU/memory, summed over its pods; polled every 15 s.
#[tauri::command]
pub async fn workload_history(
    state: Win,
    kind: KindRef,
    namespace: String,
    name: String,
) -> CmdResult<PodHistory> {
    let (client, history) = {
        let session = state.session.read().await;
        let session = session.as_ref().ok_or("not connected to a cluster")?;
        (session.client.clone(), session.history.clone())
    };
    history
        .workload_history(&client, &kind, &namespace, &name)
        .await
        .map_err(user)
}

/// Last hour of a node's CPU/memory, every container on it summed; polled every 15 s.
#[tauri::command]
pub async fn node_history(state: Win, name: String) -> CmdResult<PodHistory> {
    let (client, history) = {
        let session = state.session.read().await;
        let session = session.as_ref().ok_or("not connected to a cluster")?;
        (session.client.clone(), session.history.clone())
    };
    history.node_history(&client, &name).await.map_err(user)
}

/// Deletes one object. Refused unless the current context is unlocked, and
/// unless `context` (what the confirmation showed) is still the connected one.
#[tauri::command]
pub async fn delete_resource(
    state: Win,
    context: String,
    kind: KindRef,
    namespace: Option<String>,
    name: String,
) -> CmdResult<()> {
    let client = client_for_change(&state, &context, "deleted").await?;
    actions::delete(&client, &state.gate, &context, &kind, namespace.as_deref(), &name, false)
        .await
        .map_err(user)
}

/// Desired and current replicas of a Deployment or StatefulSet, for the Scale dialog.
#[tauri::command]
pub async fn get_replicas(
    state: Win,
    kind: KindRef,
    namespace: String,
    name: String,
) -> CmdResult<Replicas> {
    let client = connected_client(&state).await?;
    actions::replicas(&client, &kind, &namespace, &name)
        .await
        .map_err(user)
}

/// Rollout restart, checked like `delete_resource`.
#[tauri::command]
pub async fn restart_workload(
    state: Win,
    context: String,
    kind: KindRef,
    namespace: String,
    name: String,
) -> CmdResult<()> {
    let client = client_for_change(&state, &context, "restarted").await?;
    actions::restart(&client, &state.gate, &context, &kind, &namespace, &name, false)
        .await
        .map_err(user)
}

/// Sets replicas, checked like `delete_resource`.
#[tauri::command]
pub async fn scale_workload(
    state: Win,
    context: String,
    kind: KindRef,
    namespace: String,
    name: String,
    replicas: i32,
) -> CmdResult<()> {
    let client = client_for_change(&state, &context, "scaled").await?;
    actions::scale(&client, &state.gate, &context, &kind, &namespace, &name, replicas, false)
        .await
        .map_err(user)
}

/// Suspends or resumes a Job or CronJob, checked like `delete_resource`.
#[tauri::command]
pub async fn suspend_workload(
    state: Win,
    context: String,
    kind: KindRef,
    namespace: String,
    name: String,
    suspend: bool,
) -> CmdResult<()> {
    let client = client_for_change(&state, &context, if suspend { "suspended" } else { "resumed" }).await?;
    actions::set_suspended(&client, &state.gate, &context, &kind, &namespace, &name, suspend, false)
        .await
        .map_err(user)
}

/// Starts a Job from a CronJob now, checked like `delete_resource`. Returns the Job's name.
#[tauri::command]
pub async fn run_cron_job(state: Win, context: String, namespace: String, name: String) -> CmdResult<String> {
    let client = client_for_change(&state, &context, "started").await?;
    actions::run_cron_job(&client, &state.gate, &context, &namespace, &name, false)
        .await
        .map_err(user)
}

/// The connected client, provided `context` (what a confirmation dialog
/// showed) is still the connected one. `done` names the change for the error.
/// What applying new requests to one workload would do: planned values, the
/// Helm release, and a server dry run. Needs the change's context to be the
/// connected one; changes nothing, so not gated.
#[tauri::command]
pub async fn rightsize_preview(
    state: Win,
    context: String,
    change: subduer_types::RightsizeChange,
) -> CmdResult<subduer_types::RightsizePreview> {
    let client = client_for_change(&state, &context, "previewed").await?;
    subduer_core::rightsize::preview(&client, &change).await.map_err(user)
}

/// Applies new requests to one workload (one patch, one rollout), checked
/// like `delete_resource`.
#[tauri::command]
pub async fn rightsize_apply(state: Win, context: String, change: subduer_types::RightsizeChange) -> CmdResult<()> {
    let client = client_for_change(&state, &context, "changed").await?;
    subduer_core::rightsize::apply(&client, &state.gate, &context, &change).await.map_err(user)
}

async fn client_for_change(state: &WindowState, context: &str, done: &str) -> CmdResult<subduer_core::kube::Client> {
    let session = state.session.read().await;
    let session = session.as_ref().ok_or("not connected to a cluster")?;
    if session.context != context {
        return Err(format!("connected to {} now, not {context}; nothing was {done}", session.context));
    }
    Ok(session.client.clone())
}

/// Details tab of a Config-section kind (ConfigMap, Secret, HPA, PDB, …).
#[tauri::command]
pub async fn object_details(
    state: Win,
    kind: KindRef,
    namespace: Option<String>,
    name: String,
) -> CmdResult<ObjectDetails> {
    let client = connected_client(&state).await?;
    config::object_details(&client, &kind, namespace.as_deref(), &name)
        .await
        .map_err(user)
}

/// Every value of a Secret, when the user starts editing it. Returned to the
/// UI only; never logged.
#[tauri::command]
pub async fn secret_values(state: Win, namespace: String, name: String) -> CmdResult<SecretValues> {
    let client = connected_client(&state).await?;
    tracing::info!(%namespace, secret = %name, "secret values revealed for editing");
    pod_details::secret_values(&client, &namespace, &name).await.map_err(err)
}

/// Saves edited ConfigMap or Secret data, checked like `delete_resource`.
#[tauri::command(rename_all = "snake_case")]
#[allow(clippy::too_many_arguments)]
pub async fn save_config_data(
    state: Win,
    context: String,
    kind: KindRef,
    namespace: String,
    name: String,
    resource_version: String,
    changes: Vec<DataChange>,
) -> CmdResult<()> {
    let client = client_for_change(&state, &context, "saved").await?;
    actions::save_data(&client, &state.gate, &context, &kind, &namespace, &name, &resource_version, &changes, false)
        .await
        .map_err(user)
}

/// Sets an HPA's min and max replicas, checked like `delete_resource`.
#[tauri::command]
pub async fn set_hpa_range(
    state: Win,
    context: String,
    kind: KindRef,
    namespace: String,
    name: String,
    min: i32,
    max: i32,
) -> CmdResult<()> {
    let client = client_for_change(&state, &context, "changed").await?;
    actions::set_hpa_range(&client, &state.gate, &context, &kind, &namespace, &name, min, max, false)
        .await
        .map_err(user)
}

/// Grows a PersistentVolumeClaim, checked like `delete_resource`.
#[tauri::command]
pub async fn expand_claim(
    state: Win,
    context: String,
    namespace: String,
    name: String,
    size: String,
) -> CmdResult<()> {
    let client = client_for_change(&state, &context, "changed").await?;
    actions::expand_claim(&client, &state.gate, &context, &namespace, &name, &size, false)
        .await
        .map_err(user)
}

/// Sets a PersistentVolume's reclaim policy, checked like `delete_resource`.
#[tauri::command]
pub async fn set_reclaim_policy(state: Win, context: String, name: String, policy: String) -> CmdResult<()> {
    let client = client_for_change(&state, &context, "changed").await?;
    actions::set_reclaim_policy(&client, &state.gate, &context, &name, &policy, false)
        .await
        .map_err(user)
}

/// Annotates an ExternalSecret or ClusterExternalSecret with `force-sync`,
/// so External Secrets fetches from its store now; checked like
/// `delete_resource`. An empty namespace means cluster-scoped. Returns how
/// many ExternalSecrets were annotated.
#[tauri::command]
pub async fn force_sync(state: Win, context: String, kind: KindRef, namespace: String, name: String) -> CmdResult<usize> {
    let client = client_for_change(&state, &context, "synced").await?;
    let namespace = Some(namespace.as_str()).filter(|n| !n.is_empty());
    subduer_core::external_secrets::force_sync(&client, &state.gate, &context, &kind, namespace, &name, false)
        .await
        .map_err(user)
}

/// Pauses (optionally holding a ScaledObject at `replicas`) or resumes a
/// ScaledObject or ScaledJob, checked like `delete_resource`.
#[tauri::command]
pub async fn pause_scaling(
    state: Win,
    context: String,
    kind: KindRef,
    namespace: String,
    name: String,
    paused: bool,
    replicas: Option<i32>,
) -> CmdResult<()> {
    let client = client_for_change(&state, &context, if paused { "paused" } else { "resumed" }).await?;
    subduer_core::keda::set_paused(&client, &state.gate, &context, &kind, &namespace, &name, paused, replicas, false)
        .await
        .map_err(user)
}

/// Sets a ScaledObject's or ScaledJob's min and max replicas, checked like
/// `delete_resource`.
#[tauri::command]
pub async fn set_scaling_range(
    state: Win,
    context: String,
    kind: KindRef,
    namespace: String,
    name: String,
    min: i32,
    max: i32,
) -> CmdResult<()> {
    let client = client_for_change(&state, &context, "changed").await?;
    subduer_core::keda::set_replica_range(&client, &state.gate, &context, &kind, &namespace, &name, min, max, false)
        .await
        .map_err(user)
}

/// Whether a ServiceAccount may do something (a SubjectAccessReview). A
/// question to the API server: nothing is changed, so it isn't gated.
#[tauri::command(rename_all = "snake_case")]
pub async fn check_access(
    state: Win,
    account_namespace: String,
    account: String,
    verb: String,
    resource: String,
    namespace: String,
    name: String,
) -> CmdResult<subduer_core::types::AccessCheck> {
    let client = connected_client(&state).await?;
    subduer_core::rbac::check_access(&client, &account_namespace, &account, &verb, &resource, &namespace, &name)
        .await
        .map_err(user)
}

/// Rolls a Helm release back with the helm CLI, checked like
/// `delete_resource`. Returns Helm's output.
#[tauri::command]
pub async fn helm_rollback(
    state: Win,
    context: String,
    namespace: String,
    name: String,
    revision: i64,
    wait: bool,
) -> CmdResult<String> {
    client_for_change(&state, &context, "rolled back").await?;
    subduer_core::helm::rollback(&state.gate, &context, &namespace, &name, revision, wait, false)
        .await
        .map_err(user)
}

/// Deletes a Helm release with `helm uninstall`, checked like
/// `delete_resource`. Returns Helm's output.
#[tauri::command(rename_all = "snake_case")]
pub async fn helm_uninstall(
    state: Win,
    context: String,
    namespace: String,
    name: String,
    keep_history: bool,
    wait: bool,
) -> CmdResult<String> {
    client_for_change(&state, &context, "deleted").await?;
    subduer_core::helm::uninstall(&state.gate, &context, &namespace, &name, keep_history, wait, false)
        .await
        .map_err(user)
}

/// Creates a namespace, checked like `delete_resource`.
#[tauri::command]
pub async fn create_namespace(state: Win, context: String, name: String) -> CmdResult<()> {
    let client = client_for_change(&state, &context, "created").await?;
    subduer_core::namespace::create_namespace(&client, &state.gate, &context, &name, false)
        .await
        .map_err(user)
}

/// Opens an Ingress URL in the browser. Only plain http(s) addresses are
/// accepted.
#[tauri::command]
pub fn open_url(app_state: tauri::State<'_, crate::AppState>, url: String) -> CmdResult<()> {
    let ok = (url.starts_with("http://") || url.starts_with("https://"))
        && url.len() < 2048
        && !url.chars().any(|c| c.is_whitespace() || c.is_control());
    if !ok {
        return Err(format!("not an http(s) address: {url:?}"));
    }
    app_state.launcher.open_in_browser(&url)
}

/// Sets every window's native appearance (title bar, scroll bars, form
/// controls): `light`, `dark`, or `auto` to follow the system.
#[tauri::command]
pub fn set_app_theme<R: Runtime>(app: AppHandle<R>, theme: String) {
    apply_theme(&app, &theme, AppHandle::set_theme);
}

/// [`set_app_theme`], setting the theme with `set` (Tauri's, in the app).
pub(crate) fn apply_theme<R: Runtime>(app: &AppHandle<R>, theme: &str, set: fn(&AppHandle<R>, Option<tauri::Theme>)) {
    let theme = match theme {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    };
    set(app, theme);
    crate::app_icon::refresh(app);
}

/// The UI reports whether it holds unsaved edits, so closing the window or
/// quitting can ask first.
#[tauri::command]
pub fn set_unsaved(state: Win, unsaved: bool) {
    state.unsaved.store(unsaved, Ordering::SeqCst);
}

/// Closes the calling main window (or quits) after the user chose to discard edits
/// and stop any running trace. The trace's file is closed first.
#[tauri::command]
pub async fn close_discarding<R: Runtime>(app: AppHandle<R>, state: Win, quit: bool) -> CmdResult<()> {
    if let Some(result) = state.traces.stop(subduer_types::TraceEnd::Quit).await {
        crate::log_err(result, "closing the trace on quit failed");
    }
    state.unsaved.store(false, Ordering::SeqCst);
    if quit {
        app.exit(0);
    } else if let Some(main) = tauri::Manager::get_webview_window(&app, &state.label) {
        let _ = main.close();
    }
    Ok(())
}

/// Reveals one Secret value on explicit user request. The value is returned
/// to the UI only; it is never logged.
#[tauri::command]
pub async fn secret_value(state: Win, namespace: String, secret: String, key: String) -> CmdResult<String> {
    let client = connected_client(&state).await?;
    tracing::info!(%namespace, %secret, %key, "secret value revealed");
    pod_details::secret_value(&client, &namespace, &secret, &key).await.map_err(err)
}

/// A container's image config and history, read from its registry (read-only).
/// For ECR, the AWS CLI signs in with the profile the context itself uses.
#[tauri::command]
pub async fn image_metadata(state: Win, namespace: String, pod: String, container: String) -> CmdResult<ImageMetadata> {
    let (client, context) = {
        let session = state.session.read().await;
        let session = session.as_ref().ok_or("not connected to a cluster")?;
        (session.client.clone(), session.context.clone())
    };
    let profile = contexts::load_kubeconfig().ok().and_then(|k| image::aws_profile(&k, &context));
    let env = image::RegistryEnv::system(profile);
    image::image_metadata(&client, &namespace, &pod, &container, &env).await.map_err(user)
}

pub(crate) async fn connected_client(state: &WindowState) -> CmdResult<subduer_core::kube::Client> {
    state
        .session
        .read()
        .await
        .as_ref()
        .map(|s| s.client.clone())
        .ok_or_else(|| "not connected to a cluster".to_owned())
}
