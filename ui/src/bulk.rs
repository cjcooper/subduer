//! Several rows selected at once (Deployments, StatefulSets, DaemonSets,
//! Jobs, CronJobs, Helm releases): how clicks change the selection, the detail pane that
//! lists them with the actions they share, and the dialog that runs one
//! action on each, one after another. Gated like the single-object actions;
//! deleting needs the count typed. The logic lives in [`crate::logic::bulk`].

use std::collections::HashMap;

use leptos::prelude::*;
use leptos::task::spawn_local;
use subduer_types::{KindRef, ResourceRow};

use crate::app::{Store, guard, select_row};
use crate::logic::bulk::{
    self as logic, Click, Outcome, can_confirm, confirm_label, count_text, multi_select, must_type, namespaces_text, note,
    ops_for, request, row_label, selection_hint, succeeded, summary, title,
};
pub use crate::logic::bulk::{BulkOp, BulkTarget};
use crate::modal::Modal;
use crate::tauri::invoke;

/// A table row was clicked. Shift and ⌘/Ctrl build a selection of several
/// rows where the kind allows it; otherwise the row is selected on its own.
/// `shown` is the table's rows in display order.
pub(crate) fn row_click(store: Store, row: ResourceRow, how: Click, shown: &[ResourceRow]) {
    let several = store.kind.with_untracked(|k| k.as_ref().is_some_and(multi_select));
    if !several || how == Click::default() {
        store.anchor.set(Some(row.id.clone()));
        guard(store, move || select_row(store, row));
        return;
    }
    let current: Vec<String> = if store.multi.with_untracked(Vec::is_empty) {
        store.selected.with_untracked(|s| s.iter().map(|r| r.id.clone()).collect())
    } else {
        store.multi.with_untracked(|m| m.iter().map(|r| r.id.clone()).collect())
    };
    let shown_ids: Vec<String> = shown.iter().map(|r| r.id.clone()).collect();
    let anchor = store.anchor.get_untracked();
    let (ids, anchor) = logic::click(&current, anchor.as_deref(), &shown_ids, &row.id, how);
    store.anchor.set(anchor);
    let known = store.multi.get_untracked();
    let rows: Vec<ResourceRow> = ids
        .iter()
        .filter_map(|id| shown.iter().chain(&known).find(|r| &r.id == id).cloned())
        .collect();
    guard(store, move || match rows.len() {
        0 => clear(store),
        1 => select_row(store, rows.into_iter().next().unwrap_or(row)),
        _ => {
            store.selected.set(None);
            store.yaml.set(None);
            store.pod.set(None);
            store.workload.set(None);
            store.object.set(None);
            store.revealed.set(HashMap::new());
            store.images.set(HashMap::new());
            store.multi.set(rows);
        }
    });
}

/// Nothing selected.
pub(crate) fn clear(store: Store) {
    store.multi.set(vec![]);
    store.selected.set(None);
    store.revealed.set(HashMap::new());
    store.images.set(HashMap::new());
}

/// A new table arrived: the selected rows get their new cells, and the ones
/// it no longer lists drop out. One left is selected on its own, unless the
/// dialog is still working through them.
pub(crate) fn refresh(store: Store, rows: &[ResourceRow]) {
    if store.multi.with_untracked(Vec::is_empty) {
        return;
    }
    let kept = store.multi.with_untracked(|m| logic::refresh(m, rows));
    match kept.len() {
        0 => store.multi.set(vec![]),
        1 if store.bulk_prompt.with_untracked(Option::is_none) => select_row(store, kept.into_iter().next().expect("one row")),
        _ => {
            if store.multi.with_untracked(|m| *m != kept) {
                store.multi.set(kept);
            }
        }
    }
}

/// Opens the dialog, or the unlock prompt first if the context is read-only.
fn request_bulk(store: Store, kind: KindRef, rows: Vec<ResourceRow>, op: BulkOp) {
    let Some(context) = store.current_context_untracked() else { return };
    let target = BulkTarget { context: context.clone(), kind, rows, op };
    if context.unlocked {
        store.bulk_prompt.set(Some(target));
    } else {
        store.pending_bulk.set(Some(target));
        store.unlock_prompt.set(Some(context));
    }
}

/// The detail pane for several selected rows: what they are, the actions
/// they share, and their rows from the table, kept current.
#[component]
pub fn BulkPanel(store: Store, close: Callback<()>) -> impl IntoView {
    let kind = move || store.kind.get();
    let heading = move || {
        let n = store.multi.with(Vec::len);
        kind().map(|k| format!("{} selected", count_text(&k, n))).unwrap_or_default()
    };
    let buttons = move || {
        let kind = kind()?;
        let ops = store.cluster.with(|c| ops_for(&kind, c.as_ref()));
        let locked = move || store.current_context().is_some_and(|c| !c.unlocked);
        Some(
            ops.into_iter()
                .map(|op| {
                    let hint = op.hint(&kind);
                    let title = move || crate::logic::workload::button_title(hint, locked());
                    let kind = kind.clone();
                    view! {
                        <button
                            class="btn small"
                            class:danger-outline=op == BulkOp::Delete
                            title=title
                            on:click=move |_| request_bulk(store, kind.clone(), store.multi.get_untracked(), op)
                        >{op.label()}</button>
                    }
                })
                .collect_view(),
        )
    };
    let table = move || {
        let columns = store.table.with(|t| t.as_ref().map(|t| t.columns.clone()).unwrap_or_default());
        let single_ns = store.namespace.with(Option::is_some);
        let headers = crate::logic::app::visible(&columns, single_ns)
            .map(|(_, c)| view! { <th class=crate::logic::app::column_class(c.kind)>{c.header.clone()}</th> })
            .collect_view();
        let rows = store
            .multi
            .get()
            .into_iter()
            .map(|row| {
                let cells = crate::logic::app::visible(&columns, single_ns)
                    .filter_map(|(i, c)| row.cells.get(i).map(|v| crate::app::cell_view(store, c.kind, v.clone())))
                    .collect_view();
                view! {
                    <tr title="Show only this one" on:click=move |_| {
                        let row = row.clone();
                        store.anchor.set(Some(row.id.clone()));
                        guard(store, move || select_row(store, row));
                    }>{cells}</tr>
                }
            })
            .collect_view();
        view! {
            <table class="resources bulk-rows">
                <thead><tr>{headers}</tr></thead>
                <tbody>{rows}</tbody>
            </table>
        }
    };
    view! {
        <div class="detail-header">
            <div>
                <div class="detail-title">{heading}</div>
                <div class="muted">{move || store.multi.with(|m| namespaces_text(m))}</div>
            </div>
            <div class="detail-actions">
                {buttons}
                <button class="close" title="Clear the selection (Esc)" on:click=move |_| close.run(())>"×"</button>
            </div>
        </div>
        <div class="detail-body">
            <p class="muted pad bulk-hint">{selection_hint(crate::prefs::desktop())}</p>
            <div class="bulk-table">{table}</div>
        </div>
    }
}

#[component]
pub fn BulkDialog(store: Store) -> impl IntoView {
    let typed = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let finished = RwSignal::new(false);
    let stop = RwSignal::new(false);
    let keep_history = RwSignal::new(false);
    let outcomes = RwSignal::new(Vec::<Outcome>::new());
    let close = move || {
        typed.set(String::new());
        busy.set(false);
        finished.set(false);
        stop.set(false);
        keep_history.set(false);
        store.bulk_prompt.set(None);
    };
    Effect::new(move |_| {
        if let Some(t) = store.bulk_prompt.get() {
            outcomes.set(vec![Outcome::Waiting; t.rows.len()]);
        }
    });
    let set = move |i: usize, o: Outcome| {
        outcomes.update(|v| {
            if let Some(slot) = v.get_mut(i) {
                *slot = o;
            }
        })
    };

    move || {
        store.bulk_prompt.get().map(|target| {
            let BulkTarget { context, kind, rows, op } = target.clone();
            let n = rows.len();
            let ok = move || can_confirm(op, n, &typed.get(), busy.get(), finished.get());
            let confirm = {
                let target = target.clone();
                move |_| {
                    let target = target.clone();
                    busy.set(true);
                    let keep = keep_history.get_untracked();
                    spawn_local(async move {
                        for (i, row) in target.rows.iter().enumerate() {
                            if stop.get_untracked() {
                                set(i, Outcome::Skipped);
                                continue;
                            }
                            set(i, Outcome::Running);
                            let (command, args) = request(&target, row, keep);
                            match invoke::<_, serde_json::Value>(command, &args).await {
                                Ok(_) => set(i, Outcome::Done),
                                Err(e) => set(i, Outcome::Failed(e)),
                            }
                        }
                        // The dialog was closed some other way (it can't be while busy).
                        if store.bulk_prompt.with_untracked(|p| p.as_ref() != Some(&target)) {
                            return;
                        }
                        busy.set(false);
                        finished.set(true);
                        let results = outcomes.get_untracked();
                        if target.op == BulkOp::Delete {
                            // They're gone; the table drops them when the watch catches up.
                            let gone = succeeded(&target.rows, &results);
                            store.multi.update(|m| m.retain(|r| !gone.contains(&r.id)));
                            if store.selected.with_untracked(|s| s.as_ref().is_some_and(|s| gone.contains(&s.id))) {
                                store.selected.set(None);
                            }
                            if store.multi.with_untracked(Vec::len) == 1 {
                                let last = store.multi.get_untracked().remove(0);
                                select_row(store, last);
                            }
                        }
                        if summary(&results).is_none() {
                            close();
                        }
                    });
                }
            };
            let items = {
                let rows = rows.clone();
                move || {
                    let results = outcomes.get();
                    rows.iter()
                        .zip(results)
                        .map(|(row, o)| {
                            let (class, mark, detail) = match o {
                                Outcome::Waiting => ("", "", None),
                                Outcome::Running => ("running", "…", None),
                                Outcome::Done => ("done", "✓", None),
                                Outcome::Failed(e) => ("failed", "✕", Some(e)),
                                Outcome::Skipped => ("muted", "–", Some("not started".to_owned())),
                            };
                            view! {
                                <li class=format!("bulk-item {class}")>
                                    <span class="bulk-mark">{mark}</span>
                                    <span class="mono">{row_label(row)}</span>
                                    {detail.map(|d| view! { <div class="bulk-error">{d}</div> })}
                                </li>
                            }
                        })
                        .collect_view()
                }
            };
            let (heading, doing) = title(op, &kind, n);
            let label = move || outcomes.with(|o| confirm_label(op, doing, o, busy.get()));
            let release = logic::is_release(&kind);
            view! {
                <Modal on_cancel=move |()| close() busy=busy prod=context.prod_like>
                    <h2>{heading}</h2>
                    <p>"On context "<strong>{context.name.clone()}</strong>", one at a time:"</p>
                    <ul class="bulk-items">{items}</ul>
                    {note(op, &kind).map(|n| view! { <p class=if op == BulkOp::Delete { "warn-text" } else { "" }>{n}</p> })}
                    {(op == BulkOp::Delete && release).then(|| view! {
                        <label class="check-row">
                            <input type="checkbox" prop:checked=move || keep_history.get() on:change=move |ev| keep_history.set(event_target_checked(&ev)) />
                            " Keep their history, so they can be rolled back later"
                        </label>
                    })}
                    {context.prod_like.then(|| view! {
                        <p>"This context looks like "<strong>"PRODUCTION"</strong>"."</p>
                    })}
                    {(must_type(op)).then(|| view! {
                        <p>"Type "<strong>{n}</strong>" to confirm:"</p>
                        <input
                            class="confirm-input"
                            prop:disabled=move || busy.get() || finished.get()
                            prop:value=move || typed.get()
                            on:input=move |ev| typed.set(event_target_value(&ev))
                        />
                    })}
                    {move || finished.get().then(|| outcomes.with(|o| summary(o))).flatten().map(|s| view! { <p class="warn">{s}</p> })}
                    <div class="modal-actions">
                        {move || if busy.get() {
                            view! {
                                <button class:loading=move || stop.get() prop:disabled=move || stop.get() on:click=move |_| stop.set(true)>
                                    {move || if stop.get() { "Stopping…" } else { "Stop" }}
                                </button>
                            }.into_any()
                        } else {
                            view! { <button on:click=move |_| close()>{move || if finished.get() { "Close" } else { "Cancel" }}</button> }.into_any()
                        }}
                        {move || (!finished.get()).then(|| view! {
                            <button
                                class=if op == BulkOp::Delete { "danger" } else { "primary" }
                                prop:disabled=move || !ok()
                                on:click=confirm.clone()
                            >{label}</button>
                        })}
                    </div>
                </Modal>
            }
        })
    }
}
