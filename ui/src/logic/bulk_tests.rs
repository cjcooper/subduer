use super::*;
use crate::app::tests_unit::{context, kind, row};
use subduer_types::{Category, KindInfo};

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

const SHOWN: [&str; 5] = ["a", "b", "c", "d", "e"];
const PLAIN: Click = Click { range: false, toggle: false };
const SHIFT: Click = Click { range: true, toggle: false };
const CMD: Click = Click { range: false, toggle: true };
const CMD_SHIFT: Click = Click { range: true, toggle: true };

#[test]
fn only_workloads_jobs_and_releases_allow_several() {
    for (g, k) in [("apps", "Deployment"), ("apps", "StatefulSet"), ("apps", "DaemonSet"), ("batch", "Job"), ("batch", "CronJob"), ("helm.sh", "Release")] {
        assert!(multi_select(&kind(g, k)), "{g}/{k}");
    }
    for (g, k) in [("", "Pod"), ("apps", "ReplicaSet"), ("", "ConfigMap"), ("acme.io", "Deployment")] {
        assert!(!multi_select(&kind(g, k)), "{g}/{k}");
    }
}

#[test]
fn a_plain_click_selects_just_that_row() {
    let (sel, anchor) = click(&ids(&["a", "b"]), Some("a"), &ids(&SHOWN), "d", PLAIN);
    assert_eq!(sel, ids(&["d"]));
    assert_eq!(anchor.as_deref(), Some("d"));
}

#[test]
fn shift_selects_from_the_anchor_either_way() {
    assert_eq!(click(&ids(&["b"]), Some("b"), &ids(&SHOWN), "d", SHIFT), (ids(&["b", "c", "d"]), Some("b".into())));
    assert_eq!(click(&ids(&["d"]), Some("d"), &ids(&SHOWN), "a", SHIFT), (ids(&["a", "b", "c", "d"]), Some("d".into())));
}

#[test]
fn shift_again_replaces_the_range_from_the_same_anchor() {
    let (sel, anchor) = click(&ids(&["b", "c", "d", "e"]), Some("b"), &ids(&SHOWN), "c", SHIFT);
    assert_eq!(sel, ids(&["b", "c"]));
    assert_eq!(anchor.as_deref(), Some("b"));
}

#[test]
fn shift_without_an_anchor_adds_the_row() {
    let (sel, anchor) = click(&[], None, &ids(&SHOWN), "c", SHIFT);
    assert_eq!(sel, ids(&["c"]));
    assert_eq!(anchor.as_deref(), Some("c"));
}

#[test]
fn shift_from_an_anchor_filtered_out_adds_the_row() {
    let (sel, _) = click(&ids(&["z"]), Some("z"), &ids(&SHOWN), "c", SHIFT);
    assert_eq!(sel, ids(&["c", "z"]));
}

#[test]
fn cmd_adds_and_removes_one_row_in_table_order() {
    let (sel, anchor) = click(&ids(&["d"]), Some("d"), &ids(&SHOWN), "b", CMD);
    assert_eq!(sel, ids(&["b", "d"]));
    assert_eq!(anchor.as_deref(), Some("b"));
    let (sel, _) = click(&sel, Some("b"), &ids(&SHOWN), "d", CMD);
    assert_eq!(sel, ids(&["b"]));
    let (sel, _) = click(&sel, Some("d"), &ids(&SHOWN), "b", CMD);
    assert!(sel.is_empty());
}

#[test]
fn cmd_shift_adds_a_range_to_the_selection() {
    let (sel, _) = click(&ids(&["a", "c"]), Some("c"), &ids(&SHOWN), "e", CMD_SHIFT);
    assert_eq!(sel, ids(&["a", "c", "d", "e"]));
}

#[test]
fn refresh_keeps_listed_rows_with_their_new_cells() {
    let mut fresh = row(Some("shop"), "web");
    fresh.cells = vec!["3/3".into()];
    let got = refresh(&[row(Some("shop"), "web"), row(Some("shop"), "gone")], &[row(Some("shop"), "api"), fresh.clone()]);
    assert_eq!(got, vec![fresh]);
}

fn cluster(kinds: Vec<(KindRef, &[&str])>) -> ClusterInfo {
    ClusterInfo {
        context: "acme-dev".into(),
        kinds: kinds
            .into_iter()
            .map(|(kind, verbs)| KindInfo { kind, verbs: verbs.iter().map(|v| (*v).to_owned()).collect(), category: Category::Workloads })
            .collect(),
        namespaces: vec![],
    }
}

#[test]
fn ops_follow_the_kind_and_the_allowed_verbs() {
    let deploy = kind("apps", "Deployment");
    let cron = kind("batch", "CronJob");
    let job = kind("batch", "Job");
    let release = kind("helm.sh", "Release");
    let all = cluster(vec![
        (deploy.clone(), &["patch", "delete"]),
        (cron.clone(), &["patch", "delete"]),
        (job.clone(), &["create", "delete"]),
        (release.clone(), &["list"]),
    ]);
    assert_eq!(ops_for(&deploy, Some(&all)), vec![BulkOp::Restart, BulkOp::Delete]);
    let ds = kind("apps", "DaemonSet");
    assert_eq!(ops_for(&ds, Some(&cluster(vec![(ds.clone(), &["patch", "delete"])]))), vec![BulkOp::Restart, BulkOp::Delete]);
    assert_eq!(ops_for(&cron, Some(&all)), vec![BulkOp::Run, BulkOp::Delete]);
    assert_eq!(ops_for(&job, Some(&all)), vec![BulkOp::Delete]);
    // Helm uses your own credentials: always offered.
    assert_eq!(ops_for(&release, Some(&all)), vec![BulkOp::Delete]);

    let read_only = cluster(vec![(deploy.clone(), &["get"]), (cron.clone(), &["get"]), (job.clone(), &["get"])]);
    assert!(ops_for(&deploy, Some(&read_only)).is_empty());
    assert!(ops_for(&cron, Some(&read_only)).is_empty());
    assert!(ops_for(&deploy, None).is_empty());
}

fn target(op: BulkOp, k: KindRef) -> BulkTarget {
    BulkTarget { context: context("acme-dev", true), kind: k, rows: vec![row(Some("shop"), "web")], op }
}

#[test]
fn requests_match_the_single_object_commands() {
    let json = |op, k: KindRef, keep| {
        let t = target(op, k);
        let (cmd, args) = request(&t, &t.rows[0], keep);
        format!("{cmd} {}", serde_json::to_string(&args).unwrap())
    };
    assert_eq!(
        json(BulkOp::Restart, kind("apps", "Deployment"), false),
        r#"restart_workload {"context":"acme-dev","kind":{"group":"apps","version":"v1","kind":"Deployment","plural":"deployments","namespaced":true},"namespace":"shop","name":"web"}"#
    );
    assert_eq!(json(BulkOp::Run, kind("batch", "CronJob"), false), r#"run_cron_job {"context":"acme-dev","namespace":"shop","name":"web"}"#);
    assert_eq!(
        json(BulkOp::Delete, kind("helm.sh", "Release"), true),
        r#"helm_uninstall {"context":"acme-dev","namespace":"shop","name":"web","keep_history":true,"wait":false}"#
    );
    assert!(json(BulkOp::Delete, kind("batch", "Job"), false).starts_with(r#"delete_resource {"context":"acme-dev","kind":{"group":"batch""#));
}

#[test]
fn delete_of_a_cluster_scoped_object_sends_no_namespace() {
    let mut t = target(BulkOp::Delete, kind("apps", "Deployment"));
    t.rows = vec![row(None, "web")];
    let (_, args) = request(&t, &t.rows[0], false);
    assert!(serde_json::to_string(&args).unwrap().contains(r#""namespace":null"#));
}

#[test]
fn texts_name_the_count_and_kind() {
    assert_eq!(count_text(&kind("apps", "Deployment"), 3), "3 Deployments");
    assert_eq!(count_text(&kind("helm.sh", "Release"), 1), "1 Helm release");
    assert_eq!(title(BulkOp::Run, &kind("batch", "CronJob"), 2).0, "Run 2 CronJobs now?");
    assert_eq!(title(BulkOp::Delete, &kind("helm.sh", "Release"), 4).0, "Delete 4 Helm releases?");
    assert_eq!(note(BulkOp::Delete, &kind("apps", "StatefulSet")), Some("Their pods are deleted too."));
    assert!(note(BulkOp::Delete, &kind("helm.sh", "Release")).unwrap().contains("helm uninstall"));
    assert!(note(BulkOp::Restart, &kind("apps", "StatefulSet")).unwrap().contains("highest ordinal"));
}

#[test]
fn delete_needs_the_count_typed() {
    assert!(!can_confirm(BulkOp::Delete, 3, "", false, false));
    assert!(!can_confirm(BulkOp::Delete, 3, "2", false, false));
    assert!(can_confirm(BulkOp::Delete, 3, " 3 ", false, false));
    assert!(can_confirm(BulkOp::Restart, 3, "", false, false));
    assert!(!can_confirm(BulkOp::Restart, 3, "", true, false));
    assert!(!can_confirm(BulkOp::Restart, 3, "", false, true));
    assert!(!can_confirm(BulkOp::Restart, 0, "", false, false));
}

#[test]
fn confirm_label_counts_progress() {
    let o = [Outcome::Done, Outcome::Running, Outcome::Waiting];
    assert_eq!(confirm_label(BulkOp::Delete, "Deleting", &o, true), "Deleting 2 of 3…");
    assert_eq!(confirm_label(BulkOp::Run, "Starting", &o, false), "Run now 3");
}

#[test]
fn summary_only_when_something_did_not_work() {
    assert_eq!(summary(&[Outcome::Done, Outcome::Done]), None);
    assert_eq!(summary(&[Outcome::Done, Outcome::Failed("x".into()), Outcome::Skipped]).as_deref(), Some("1 done, 1 failed, 1 not started."));
}

#[test]
fn succeeded_lists_the_rows_that_worked() {
    let rows = [row(Some("a"), "x"), row(Some("a"), "y")];
    assert_eq!(succeeded(&rows, &[Outcome::Failed("no".into()), Outcome::Done]), ids(&["a/y"]));
}

#[test]
fn namespaces_text_names_one_or_counts_several() {
    assert_eq!(namespaces_text(&[row(Some("shop"), "a"), row(Some("shop"), "b")]), "in shop");
    assert_eq!(namespaces_text(&[row(Some("shop"), "a"), row(Some("ops"), "b")]), "in 2 namespaces");
    assert_eq!(namespaces_text(&[row(None, "a")]), "");
}
