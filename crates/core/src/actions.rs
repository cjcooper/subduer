//! Operations that change cluster state. Each one checks the safety gate
//! before touching the cluster.

use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use kube::api::{Api, DeleteParams, Patch, PatchParams, PostParams, PropagationPolicy};
use kube::{Client, ResourceExt};
use serde_json::json;

use crate::cluster::dynamic_api;
use crate::safety::SafetyGate;
use crate::types::{
    DataChange, KindRef, Replicas, has_editable_data, is_batch_workload, is_restartable_workload, is_scalable_workload,
};
use crate::{Error, Result};

/// The annotation `kubectl rollout restart` sets on the pod template.
pub(crate) const RESTARTED_AT: &str = "kubectl.kubernetes.io/restartedAt";

/// Deletes one object, letting the garbage collector remove dependents in the
/// background (kubectl's default). A `dry_run` is validated by the server but
/// changes nothing, so it skips the gate.
pub async fn delete(
    client: &Client,
    gate: &SafetyGate,
    context: &str,
    kind: &KindRef,
    namespace: Option<&str>,
    name: &str,
    dry_run: bool,
) -> Result<()> {
    if !dry_run {
        gate.ensure_writable(context)?;
    }
    let params = DeleteParams {
        dry_run,
        propagation_policy: Some(PropagationPolicy::Background),
        ..DeleteParams::default()
    };
    dynamic_api(client, kind, namespace).delete(name, &params).await?;
    tracing::info!(%context, kind = %kind.key(), ?namespace, %name, dry_run, "deleted");
    Ok(())
}

/// Rolls out new pods the way `kubectl rollout restart` does: stamping the pod
/// template with the current time, so the controller replaces its pods
/// following the workload's update strategy.
pub async fn restart(
    client: &Client,
    gate: &SafetyGate,
    context: &str,
    kind: &KindRef,
    namespace: &str,
    name: &str,
    dry_run: bool,
) -> Result<()> {
    if !is_restartable_workload(kind) {
        return Err(Error::Message(format!("{} can't be restarted here", kind.kind)));
    }
    if !dry_run {
        gate.ensure_writable(context)?;
    }
    // Rounding fails only at the very end of jiff's range; keep the time as is then.
    let now = jiff::Timestamp::now();
    let now = now.round(jiff::Unit::Second).unwrap_or(now);
    let patch = json!({
        "spec": { "template": { "metadata": { "annotations": { RESTARTED_AT: now.to_string() } } } }
    });
    let params = PatchParams { dry_run, ..PatchParams::default() };
    dynamic_api(client, kind, Some(namespace))
        .patch(name, &params, &Patch::Merge(&patch))
        .await?;
    tracing::info!(%context, kind = %kind.key(), %namespace, %name, dry_run, "restarted");
    Ok(())
}

/// Reads the scale subresource. A read, so not gated.
pub async fn replicas(client: &Client, kind: &KindRef, namespace: &str, name: &str) -> Result<Replicas> {
    ensure_scalable(kind)?;
    let scale = dynamic_api(client, kind, Some(namespace)).get_scale(name).await?;
    Ok(Replicas {
        desired: scale.spec.and_then(|s| s.replicas).unwrap_or(0),
        current: scale.status.map_or(0, |s| s.replicas),
    })
}

/// Sets the replica count through the scale subresource, like `kubectl scale`.
#[allow(clippy::too_many_arguments)]
pub async fn scale(
    client: &Client,
    gate: &SafetyGate,
    context: &str,
    kind: &KindRef,
    namespace: &str,
    name: &str,
    replicas: i32,
    dry_run: bool,
) -> Result<()> {
    ensure_scalable(kind)?;
    if replicas < 0 {
        return Err(Error::Message("replicas can't be negative".into()));
    }
    if !dry_run {
        gate.ensure_writable(context)?;
    }
    let patch = json!({ "spec": { "replicas": replicas } });
    let params = PatchParams { dry_run, ..PatchParams::default() };
    dynamic_api(client, kind, Some(namespace))
        .patch_scale(name, &params, &Patch::Merge(&patch))
        .await?;
    tracing::info!(%context, kind = %kind.key(), %namespace, %name, replicas, dry_run, "scaled");
    Ok(())
}

/// Suspends or resumes a Job or CronJob through `spec.suspend`. A suspended
/// CronJob starts no new Jobs; a suspended Job stops its running pods.
#[allow(clippy::too_many_arguments)]
pub async fn set_suspended(
    client: &Client,
    gate: &SafetyGate,
    context: &str,
    kind: &KindRef,
    namespace: &str,
    name: &str,
    suspend: bool,
    dry_run: bool,
) -> Result<()> {
    if !is_batch_workload(kind) {
        return Err(Error::Message(format!("{} can't be suspended here", kind.kind)));
    }
    if !dry_run {
        gate.ensure_writable(context)?;
    }
    let patch = json!({ "spec": { "suspend": suspend } });
    let params = PatchParams { dry_run, ..PatchParams::default() };
    dynamic_api(client, kind, Some(namespace))
        .patch(name, &params, &Patch::Merge(&patch))
        .await?;
    tracing::info!(%context, kind = %kind.key(), %namespace, %name, suspend, dry_run, "suspend set");
    Ok(())
}

/// Starts a Job from a CronJob's template now, like `kubectl create job
/// --from=cronjob/<name>`: same labels and annotations, marked as manual, and
/// owned by the CronJob so it shows among its Jobs. Returns the Job's name.
pub async fn run_cron_job(
    client: &Client,
    gate: &SafetyGate,
    context: &str,
    namespace: &str,
    name: &str,
    dry_run: bool,
) -> Result<String> {
    if !dry_run {
        gate.ensure_writable(context)?;
    }
    let cron_job = Api::<CronJob>::namespaced(client.clone(), namespace).get(name).await?;
    let job = manual_job(&cron_job, jiff::Timestamp::now());
    let params = PostParams { dry_run, ..PostParams::default() };
    let created = Api::<Job>::namespaced(client.clone(), namespace).create(&params, &job).await?;
    let job_name = created.name_any();
    tracing::info!(%context, %namespace, cron_job = %name, job = %job_name, dry_run, "cron job run");
    Ok(job_name)
}

fn manual_job(cron_job: &CronJob, now: jiff::Timestamp) -> Job {
    let template = cron_job.spec.job_template.clone();
    let meta = template.metadata.unwrap_or_default();
    let mut annotations = meta.annotations.unwrap_or_default();
    annotations.insert("cronjob.kubernetes.io/instantiate".to_owned(), "manual".to_owned());
    Job {
        metadata: ObjectMeta {
            name: Some(manual_job_name(&cron_job.name_any(), now)),
            namespace: cron_job.namespace(),
            labels: meta.labels,
            annotations: Some(annotations),
            owner_references: Some(vec![OwnerReference {
                api_version: "batch/v1".to_owned(),
                kind: "CronJob".to_owned(),
                name: cron_job.name_any(),
                uid: cron_job.uid().unwrap_or_default(),
                controller: Some(true),
                block_owner_deletion: Some(true),
            }]),
            ..ObjectMeta::default()
        },
        spec: template.spec,
        status: None,
    }
}

/// `<cronjob>-manual-<5 characters from the time>`, kept within the 63
/// characters a Job name can have (its pods carry it as a label).
fn manual_job_name(cron_job: &str, now: jiff::Timestamp) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut n = now.as_millisecond().unsigned_abs();
    let suffix: String = (0..5)
        .map(|_| {
            let c = DIGITS[(n % 36) as usize] as char;
            n /= 36;
            c
        })
        .collect();
    let prefix = &cron_job[..cron_job.len().min(63 - "-manual-".len() - suffix.len())];
    format!("{}-manual-{suffix}", prefix.trim_end_matches(['-', '.']))
}

/// Saves edits to a ConfigMap's or Secret's data as one merge patch. The
/// patch carries the `resource_version` the edit started from, so a change
/// made meanwhile by someone else is refused rather than overwritten. Keys not
/// in `changes` are left as they are. Values are never logged.
#[allow(clippy::too_many_arguments)]
pub async fn save_data(
    client: &Client,
    gate: &SafetyGate,
    context: &str,
    kind: &KindRef,
    namespace: &str,
    name: &str,
    resource_version: &str,
    changes: &[DataChange],
    dry_run: bool,
) -> Result<()> {
    if !has_editable_data(kind) {
        return Err(Error::Message(format!("{} data can't be edited here", kind.kind)));
    }
    if changes.is_empty() {
        return Err(Error::Message("nothing to save".into()));
    }
    if let Some(bad) = changes.iter().find(|c| !crate::config::valid_key(&c.key)) {
        return Err(Error::Message(format!(
            "{:?} isn't a valid key: use letters, digits, '-', '_' and '.'",
            bad.key
        )));
    }
    if !dry_run {
        gate.ensure_writable(context)?;
    }
    let patch = crate::config::data_patch(kind.kind == "Secret", resource_version, changes);
    let params = PatchParams { dry_run, ..PatchParams::default() };
    match dynamic_api(client, kind, Some(namespace)).patch(name, &params, &Patch::Merge(&patch)).await {
        Err(kube::Error::Api(status)) if status.code == 409 => {
            return Err(Error::Message(format!(
                "{} {name} was changed by someone else since you started editing. Cancel, and edit it again to start from the current version.",
                kind.kind
            )));
        }
        other => other?,
    };
    let keys: Vec<&str> = changes.iter().map(|c| c.key.as_str()).collect();
    tracing::info!(%context, kind = %kind.key(), %namespace, %name, ?keys, dry_run, "data saved");
    Ok(())
}

/// Sets an HPA's replica range.
#[allow(clippy::too_many_arguments)]
pub async fn set_hpa_range(
    client: &Client,
    gate: &SafetyGate,
    context: &str,
    kind: &KindRef,
    namespace: &str,
    name: &str,
    min: i32,
    max: i32,
    dry_run: bool,
) -> Result<()> {
    if kind.key() != "autoscaling/HorizontalPodAutoscaler" {
        return Err(Error::Message(format!("{} has no replica range", kind.kind)));
    }
    if min < 1 || max < min {
        return Err(Error::Message("the range needs 1 ≤ min ≤ max".into()));
    }
    if !dry_run {
        gate.ensure_writable(context)?;
    }
    let patch = json!({ "spec": { "minReplicas": min, "maxReplicas": max } });
    let params = PatchParams { dry_run, ..PatchParams::default() };
    dynamic_api(client, kind, Some(namespace))
        .patch(name, &params, &Patch::Merge(&patch))
        .await?;
    tracing::info!(%context, %namespace, %name, min, max, dry_run, "hpa range set");
    Ok(())
}

/// Grows a PersistentVolumeClaim to `size` (e.g. `20Gi`). Claims can only
/// grow, and only if their StorageClass allows expansion; the API server
/// enforces the latter.
#[allow(clippy::too_many_arguments)]
pub async fn expand_claim(
    client: &Client,
    gate: &SafetyGate,
    context: &str,
    namespace: &str,
    name: &str,
    size: &str,
    dry_run: bool,
) -> Result<()> {
    let new = crate::quantity::parse(size).filter(|b| *b > 0.0).ok_or_else(|| {
        Error::Message(format!("{size:?} isn't a size: use e.g. 20Gi or 500Mi"))
    })?;
    if !dry_run {
        gate.ensure_writable(context)?;
    }
    let api = Api::<k8s_openapi::api::core::v1::PersistentVolumeClaim>::namespaced(client.clone(), namespace);
    let claim = api.get(name).await?;
    let current = claim
        .spec
        .as_ref()
        .and_then(|s| s.resources.as_ref())
        .and_then(|r| r.requests.as_ref())
        .and_then(|r| r.get("storage"))
        .map(|q| q.0.clone())
        .unwrap_or_default();
    if crate::quantity::parse(&current).is_some_and(|c| new <= c) {
        return Err(Error::Message(format!("claims can only grow: it's {current} now")));
    }
    let patch = json!({ "spec": { "resources": { "requests": { "storage": size } } } });
    let params = PatchParams { dry_run, ..PatchParams::default() };
    api.patch(name, &params, &Patch::Merge(&patch)).await?;
    tracing::info!(%context, %namespace, %name, from = %current, to = %size, dry_run, "claim expanded");
    Ok(())
}

/// Sets a PersistentVolume's reclaim policy: `Retain` keeps the volume and
/// its data when its claim is deleted, `Delete` removes them.
pub async fn set_reclaim_policy(
    client: &Client,
    gate: &SafetyGate,
    context: &str,
    name: &str,
    policy: &str,
    dry_run: bool,
) -> Result<()> {
    if !matches!(policy, "Retain" | "Delete") {
        return Err(Error::Message(format!("reclaim policy must be Retain or Delete, not {policy:?}")));
    }
    if !dry_run {
        gate.ensure_writable(context)?;
    }
    let patch = json!({ "spec": { "persistentVolumeReclaimPolicy": policy } });
    let params = PatchParams { dry_run, ..PatchParams::default() };
    Api::<k8s_openapi::api::core::v1::PersistentVolume>::all(client.clone())
        .patch(name, &params, &Patch::Merge(&patch))
        .await?;
    tracing::info!(%context, %name, %policy, dry_run, "reclaim policy set");
    Ok(())
}

fn ensure_scalable(kind: &KindRef) -> Result<()> {
    if is_scalable_workload(kind) {
        Ok(())
    } else {
        Err(Error::Message(format!("{} can't be scaled here", kind.kind)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn locked_context_is_refused_before_any_request() {
        // The client points nowhere: reaching the network would fail differently.
        let config = kube::Config::new("http://127.0.0.1:9".parse().unwrap());
        let client = Client::try_from(config).unwrap();
        let kind = KindRef {
            group: String::new(),
            version: "v1".into(),
            kind: "Pod".into(),
            plural: "pods".into(),
            namespaced: true,
        };
        let err = delete(&client, &SafetyGate::default(), "acme-prd", &kind, Some("apps"), "api", false)
            .await
            .unwrap_err();
        assert!(matches!(err, crate::Error::Locked(ctx) if ctx == "acme-prd"));
    }

    fn nowhere() -> Client {
        Client::try_from(kube::Config::new("http://127.0.0.1:9".parse().unwrap())).unwrap()
    }

    fn deployment() -> KindRef {
        KindRef {
            group: "apps".into(),
            version: "v1".into(),
            kind: "Deployment".into(),
            plural: "deployments".into(),
            namespaced: true,
        }
    }

    #[tokio::test]
    async fn restart_and_scale_are_gated() {
        let gate = SafetyGate::default();
        let err = restart(&nowhere(), &gate, "acme-prd", &deployment(), "apps", "api", false)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Locked(_)));
        let err = scale(&nowhere(), &gate, "acme-prd", &deployment(), "apps", "api", 3, false)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Locked(_)));
    }

    #[tokio::test]
    async fn suspend_and_run_are_gated() {
        let gate = SafetyGate::default();
        let cron = KindRef { group: "batch".into(), kind: "CronJob".into(), plural: "cronjobs".into(), ..deployment() };
        let err = set_suspended(&nowhere(), &gate, "acme-prd", &cron, "apps", "nightly", true, false)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Locked(_)));
        let err = run_cron_job(&nowhere(), &gate, "acme-prd", "apps", "nightly", false)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Locked(_)));
        gate.set_unlocked("acme-uat", true);
        let err = set_suspended(&nowhere(), &gate, "acme-uat", &deployment(), "apps", "api", true, false)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Message(_)));
    }

    #[tokio::test]
    async fn saves_and_ranges_are_gated_and_checked() {
        let gate = SafetyGate::default();
        let cm = KindRef { group: String::new(), version: "v1".into(), kind: "ConfigMap".into(), plural: "configmaps".into(), namespaced: true };
        let change = [DataChange { key: "a".into(), value: Some("1".into()) }];
        let err = save_data(&nowhere(), &gate, "acme-prd", &cm, "apps", "app", "1", &change, false).await.unwrap_err();
        assert!(matches!(err, Error::Locked(_)));
        let hpa = KindRef { group: "autoscaling".into(), version: "v2".into(), kind: "HorizontalPodAutoscaler".into(), plural: "horizontalpodautoscalers".into(), namespaced: true };
        let err = set_hpa_range(&nowhere(), &gate, "acme-prd", &hpa, "apps", "api", 2, 5, false).await.unwrap_err();
        assert!(matches!(err, Error::Locked(_)));

        gate.set_unlocked("acme-uat", true);
        let bad = [DataChange { key: "a/b".into(), value: Some("1".into()) }];
        let err = save_data(&nowhere(), &gate, "acme-uat", &cm, "apps", "app", "1", &bad, false).await.unwrap_err();
        assert!(matches!(err, Error::Message(m) if m.contains("valid key")));
        let err = save_data(&nowhere(), &gate, "acme-uat", &cm, "apps", "app", "1", &[], false).await.unwrap_err();
        assert!(matches!(err, Error::Message(_)));
        let err = save_data(&nowhere(), &gate, "acme-uat", &deployment(), "apps", "app", "1", &change, false).await.unwrap_err();
        assert!(matches!(err, Error::Message(_)));
        let err = set_hpa_range(&nowhere(), &gate, "acme-uat", &hpa, "apps", "api", 5, 2, false).await.unwrap_err();
        assert!(matches!(err, Error::Message(_)));
    }

    #[tokio::test]
    async fn storage_changes_are_checked_and_gated() {
        let gate = SafetyGate::default();
        let err = expand_claim(&nowhere(), &gate, "acme-prd", "shop", "data", "20Gi", false).await.unwrap_err();
        assert!(matches!(err, Error::Locked(_)));
        let err = set_reclaim_policy(&nowhere(), &gate, "acme-prd", "pvc-1", "Retain", false).await.unwrap_err();
        assert!(matches!(err, Error::Locked(_)));
        // Bad input is refused before the gate or the network.
        let err = expand_claim(&nowhere(), &gate, "acme-prd", "shop", "data", "lots", false).await.unwrap_err();
        assert!(matches!(err, Error::Message(m) if m.contains("isn't a size")));
        let err = set_reclaim_policy(&nowhere(), &gate, "acme-prd", "pvc-1", "Recycle", false).await.unwrap_err();
        assert!(matches!(err, Error::Message(_)));
    }

    #[test]
    fn manual_jobs_copy_the_template() {
        let cron: CronJob = serde_json::from_value(json!({
            "metadata": {"name": "nightly", "namespace": "apps", "uid": "u-1"},
            "spec": {"schedule": "0 3 * * *", "jobTemplate": {
                "metadata": {"labels": {"app": "nightly"}, "annotations": {"team": "data"}},
                "spec": {"backoffLimit": 2, "template": {"spec": {"containers": [{"name": "run", "image": "busybox"}]}}}
            }}
        }))
        .unwrap();
        let now: jiff::Timestamp = "2026-10-10T12:00:00Z".parse().unwrap();
        let job = manual_job(&cron, now);
        let name = job.name_any();
        assert!(name.starts_with("nightly-manual-") && name.len() == "nightly-manual-".len() + 5, "{name}");
        assert_eq!(job.labels().get("app").unwrap(), "nightly");
        assert_eq!(job.annotations().get("cronjob.kubernetes.io/instantiate").unwrap(), "manual");
        assert_eq!(job.annotations().get("team").unwrap(), "data");
        let owner = &job.owner_references()[0];
        assert_eq!((owner.kind.as_str(), owner.uid.as_str(), owner.controller), ("CronJob", "u-1", Some(true)));
        assert_eq!(job.spec.unwrap().backoff_limit, Some(2));

        let long = manual_job_name(&"x".repeat(80), now);
        assert_eq!(long.len(), 63);
    }

    #[tokio::test]
    async fn other_kinds_and_negative_replicas_are_refused() {
        let gate = SafetyGate::default();
        gate.set_unlocked("acme-uat", true);
        let daemonset = KindRef { kind: "DaemonSet".into(), plural: "daemonsets".into(), ..deployment() };
        let err = scale(&nowhere(), &gate, "acme-uat", &daemonset, "apps", "agent", 1, false)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Message(_)));
        let err = scale(&nowhere(), &gate, "acme-uat", &deployment(), "apps", "api", -1, false)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Message(_)));
    }
}

#[cfg(test)]
#[path = "actions_tests.rs"]
mod coverage_tests;
