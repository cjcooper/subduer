//! Port-forwarding: the start dialog (from a pod container or a Service) and
//! the Port Forwards page listing running forwards.

use leptos::prelude::*;
use leptos::task::spawn_local;
use subduer_types::{ForwardInfo, ForwardSource, PortOption};
use wasm_bindgen::{JsCast, JsValue};

use crate::app::Store;
use crate::logic::forward::{self as logic, HEADERS, IdArgs, address};
pub use crate::logic::forward::ForwardPrompt;
use crate::modal::Modal;
use crate::tauri::invoke;

pub fn request(store: Store, namespace: String, source: ForwardSource) {
    store.forward_prompt.set(Some(ForwardPrompt { namespace, source }));
}

fn open_in_browser(store: Store, id: u64) {
    spawn_local(async move {
        if let Err(e) = invoke::<_, ()>("open_forward", &IdArgs { id }).await {
            store.error.set(Some(e));
        }
    });
}

fn stop(store: Store, id: u64) {
    spawn_local(async move {
        if let Err(e) = invoke::<_, ()>("stop_forward", &IdArgs { id }).await {
            store.error.set(Some(e));
        }
    });
}

pub(crate) fn copy(text: &str) {
    let navigator = js_sys::Reflect::get(&window(), &"navigator".into()).unwrap_or(JsValue::UNDEFINED);
    let clipboard = js_sys::Reflect::get(&navigator, &"clipboard".into()).unwrap_or(JsValue::UNDEFINED);
    if let Ok(write) = js_sys::Reflect::get(&clipboard, &"writeText".into())
        && let Ok(write) = write.dyn_into::<js_sys::Function>()
    {
        let _ = write.call1(&clipboard, &text.into());
    }
}

/// Fetches the current list (e.g. after a reload); changes then arrive as events.
pub fn load(store: Store) {
    spawn_local(async move {
        if let Ok(list) = invoke::<_, Vec<ForwardInfo>>("list_forwards", &crate::tauri::NoArgs {}).await {
            store.forwards.set(list);
        }
    });
}

#[component]
pub fn ForwardDialog(store: Store) -> impl IntoView {
    let options = RwSignal::new(None::<Result<Vec<PortOption>, String>>);
    let chosen = RwSignal::new(None::<u16>);
    let local = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let started = RwSignal::new(None::<ForwardInfo>);

    // Load the ports whenever the dialog opens.
    Effect::new(move |_| {
        let Some(prompt) = store.forward_prompt.get() else { return };
        options.set(None);
        chosen.set(None);
        error.set(None);
        started.set(None);
        busy.set(false);
        let asked = prompt.clone();
        spawn_local(async move {
            let result = invoke::<_, Vec<PortOption>>("forward_ports", &logic::ports_args(prompt)).await;
            // Cancelled while loading, maybe reopened for something else.
            if store.forward_prompt.with_untracked(|p| p.as_ref() != Some(&asked)) {
                return;
            }
            if let Some((first, port)) = logic::first_choice(&result) {
                chosen.set(first);
                local.set(port);
            }
            options.set(Some(result));
        });
    });

    let close = move || store.forward_prompt.set(None);
    let local_port = move || local.with(|l| logic::local_port(l));
    let start = move |_| {
        let (Some(prompt), Some(remote), Some(local_port)) = (store.forward_prompt.get_untracked(), chosen.get_untracked(), local_port())
        else {
            return;
        };
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match invoke::<_, ForwardInfo>("start_forward", &logic::start_args(prompt, remote, local_port)).await {
                Ok(info) => started.set(Some(info)),
                Err(e) => error.set(Some(e)),
            }
            busy.set(false);
        });
    };

    move || {
        store.forward_prompt.get().map(|prompt| {
            let target = logic::target(&prompt.namespace, &prompt.source);
            let body = move || match (started.get(), options.get()) {
                (Some(f), _) => {
                    let (addr, id) = (address(&f), f.id);
                    let backend = f.backend.clone().unwrap_or_default();
                    view! {
                        <p>"Forwarding "<strong class="mono">{addr.clone()}</strong>" → "<span class="mono">{backend}</span></p>
                        <p class="muted">"It keeps running until you stop it on the Port Forwards page or quit the app."</p>
                        <div class="modal-actions">
                            <button on:click=move |_| copy(&addr)>"Copy address"</button>
                            <button on:click=move |_| open_in_browser(store, id)>"Open in browser"</button>
                            <button class="primary" on:click=move |_| close()>"Done"</button>
                        </div>
                    }
                    .into_any()
                }
                (None, None) => view! {
                    <p class="muted loading">"Loading ports…"</p>
                    <div class="modal-actions"><button on:click=move |_| close()>"Cancel"</button></div>
                }
                .into_any(),
                (None, Some(Err(e))) => view! {
                    <p class="warn">{e}</p>
                    <div class="modal-actions"><button on:click=move |_| close()>"Close"</button></div>
                }
                .into_any(),
                (None, Some(Ok(ports))) if ports.is_empty() => view! {
                    <p class="muted">"No TCP ports are declared here. Port-forwarding a pod needs its container ports listed."</p>
                    <div class="modal-actions"><button on:click=move |_| close()>"Close"</button></div>
                }
                .into_any(),
                (None, Some(Ok(ports))) => {
                    let rows = ports
                        .into_iter()
                        .map(|p| {
                            let port = p.port;
                            let label = logic::port_label(&p);
                            view! {
                                <label class="port-option">
                                    <input
                                        type="radio"
                                        name="remote-port"
                                        prop:checked=move || chosen.get() == Some(port)
                                        on:change=move |_| {
                                            chosen.set(Some(port));
                                            local.set(port.to_string());
                                        }
                                    />
                                    <span class="mono">{label}</span>
                                </label>
                            }
                        })
                        .collect_view();
                    view! {
                        <div class="port-options">{rows}</div>
                        <label class="local-port">
                            "Local port on 127.0.0.1"
                            <input
                                class="confirm-input"
                                inputmode="numeric"
                                prop:value=move || local.get()
                                on:input=move |ev| local.set(event_target_value(&ev))
                            />
                            <span class="muted">"0 picks a free port."</span>
                        </label>
                        {move || error.get().map(|e| view! { <p class="warn">{e}</p> })}
                        <div class="modal-actions">
                            <button prop:disabled=move || busy.get() on:click=move |_| close()>"Cancel"</button>
                            <button class:loading=move || busy.get()
                                class="primary"
                                prop:disabled=move || local.with(|l| !logic::can_start(busy.get(), chosen.get(), l))
                                on:click=start
                            >{move || if busy.get() { "Starting…" } else { "Start forwarding" }}</button>
                        </div>
                    }
                    .into_any()
                }
            };
            view! {
                <Modal on_cancel=move |()| close() busy=busy>
                    <h2>"Port forward"</h2>
                    <p class="mono">{target}</p>
                    {body}
                </Modal>
            }
        })
    }
}

#[component]
pub fn ForwardsPage(store: Store) -> impl IntoView {
    let rows = move || {
        let mut forwards = store.forwards.get();
        crate::sort::sort(&mut forwards, store.sorts.by("forwards", &HEADERS), logic::forward_key);
        forwards
            .into_iter()
            .map(|f| {
                let (id, addr) = (f.id, address(&f));
                let copy_addr = addr.clone();
                let target = logic::target(&f.namespace, &f.source);
                let remote = logic::remote(&f);
                let connections = logic::connections(&f);
                view! {
                    <tr>
                        <td class="mono">{target}</td>
                        <td>{f.context.clone()}</td>
                        <td class="mono">{addr}</td>
                        <td class="mono">{remote}</td>
                        <td>{connections}</td>
                        <td class="forward-error" title=f.last_error.clone().unwrap_or_default()>
                            {f.last_error.clone().map(|e| view! { <span class="warn-text">{e}</span> })}
                        </td>
                        <td>
                            <div class="forward-actions">
                                <button class="btn small" on:click=move |_| open_in_browser(store, id)>"Open"</button>
                                <button class="btn small" on:click=move |_| copy(&copy_addr)>"Copy"</button>
                                <button class="btn small danger-outline" on:click=move |_| stop(store, id)>"Stop"</button>
                            </div>
                        </td>
                    </tr>
                }
            })
            .collect_view()
    };
    view! {
        <div class="resource-header">
            <h1>"Port Forwards"</h1>
            <span class="muted">"127.0.0.1 only · they keep running across contexts until stopped"</span>
        </div>
        {move || if store.forwards.with(Vec::is_empty) {
            view! {
                <p class="muted pad">
                    "No port forwards. Start one from a pod container's Forward button or a Service's detail panel."
                </p>
            }
            .into_any()
        } else {
            view! {
                <div class="table-wrap">
                <table class="resources forwards">
                    <thead><tr>
                        {HEADERS.map(|h| view! { <crate::sort::SortTh sorts=store.sorts table="forwards" header=h /> })}
                        <th></th>
                    </tr></thead>
                    <tbody>{rows}</tbody>
                </table>
                </div>
            }
            .into_any()
        }}
    }
}

#[cfg(test)]
#[path = "forward_tests.rs"]
mod tests_unit;
