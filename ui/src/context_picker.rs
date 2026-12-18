//! The top bar's Context menu: each context with its cloud's logo, and a red
//! sign on production-looking ones. A native `<select>` can't show either,
//! so this is a button, and a filter field over a listbox, worked like the
//! other dropdowns (dropdown.rs): typing narrows the list, arrows, Home and
//! End move, Enter or a click picks, Esc or a click elsewhere closes, and
//! typing on the closed button opens it with that letter in the field.

use std::time::Duration;

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use subduer_types::ContextInfo;
use wasm_bindgen::JsCast;

use crate::app::{Store, guard};
use crate::icons::{ProdIcon, ProviderLogo};
use crate::logic::context_picker as logic;
use crate::logic::dropdown::{self, KeyAction};

#[component]
pub fn ContextPicker(store: Store) -> impl IntoView {
    let open = RwSignal::new(false);
    let filter = RwSignal::new(String::new());
    // A position in `shown`, not in the contexts.
    let active = RwSignal::new(None::<usize>);
    let root = NodeRef::<html::Span>::new();
    let button = NodeRef::<html::Button>::new();
    let input = NodeRef::<html::Input>::new();
    let list = NodeRef::<html::Ul>::new();

    let shown = Memo::new(move |_| store.contexts.with(|cs| filter.with(|f| dropdown::shown(cs.iter().map(|c| c.name.as_str()), f))));
    let current = move || store.contexts.with_untracked(|cs| logic::selected_index(cs, store.context.get_untracked().as_deref()));
    // Typing (or the contexts changing while open) moves the highlight.
    Effect::new(move |_| {
        let rows = shown.get();
        if open.get_untracked() {
            active.set(filter.with_untracked(|f| dropdown::highlight(&rows, current(), f)));
        }
    });

    let show = move |typed: String| {
        let rows = store.contexts.with_untracked(|cs| dropdown::shown(cs.iter().map(|c| c.name.as_str()), &typed));
        active.set(dropdown::highlight(&rows, current(), &typed));
        filter.set(typed);
        open.set(true);
        // Once the menu shows.
        set_timeout(
            move || {
                if let Some(i) = input.get_untracked() {
                    let _ = i.focus();
                    let end = i.value().encode_utf16().count() as u32;
                    let _ = i.set_selection_range(end, end);
                }
            },
            Duration::ZERO,
        );
    };
    let close = move |refocus: bool| {
        open.set(false);
        filter.set(String::new());
        if refocus && let Some(b) = button.get_untracked() {
            let _ = b.focus();
        }
    };
    // Picking the context already shown does nothing, as with a native menu.
    // A trace of the current context stops first; then unsaved edits ask.
    let choose = move |ctx: String| {
        close(true);
        if !logic::is_switch(store.context.get_untracked().as_deref(), &ctx) {
            return;
        }
        crate::trace::before_switch(store, ctx.clone(), move || guard(store, move || spawn_local(store.connect(ctx))));
    };
    let name_at = move |pos: usize| {
        let i = shown.with_untracked(|rows| rows.get(pos).copied())?;
        store.contexts.with_untracked(|cs| cs.get(i).map(|c| c.name.clone()))
    };

    // Keeps the highlighted row in view as the arrows move it.
    Effect::new(move |_| {
        let (Some(i), Some(list)) = (active.get(), list.get()) else { return };
        if !open.get() {
            return;
        }
        let Some(row) = list.children().item(i as u32).and_then(|r| r.dyn_into::<web_sys::HtmlElement>().ok()) else { return };
        let (top, bottom) = (row.offset_top(), row.offset_top() + row.offset_height());
        if let Some(to) = dropdown::scroll_into_view(top, bottom, list.scroll_top(), list.client_height()) {
            list.set_scroll_top(to);
        }
    });

    // A click anywhere else closes it.
    let outside = window_event_listener(leptos::ev::mousedown, move |ev| {
        if !open.get_untracked() {
            return;
        }
        let inside = ev.target().and_then(|t| t.dyn_into::<web_sys::Node>().ok()).is_some_and(|t| root.get_untracked().is_some_and(|r| r.contains(Some(&t))));
        if !inside {
            close(false);
        }
    });
    on_cleanup(move || outside.remove());

    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        let modified = ev.ctrl_key() || ev.meta_key() || ev.alt_key();
        let len = shown.with_untracked(Vec::len);
        match dropdown::key_action(&ev.key(), modified, open.get_untracked(), active.get_untracked(), len) {
            KeyAction::Ignore => {}
            KeyAction::Open(typed) => {
                ev.prevent_default();
                show(typed);
            }
            KeyAction::Escape => {
                // Not the detail panel's or a dialog's Esc.
                ev.prevent_default();
                ev.stop_propagation();
                close(true);
            }
            // Back on the button first, so Tab moves on from there.
            KeyAction::Tab => close(true),
            KeyAction::Pick(pos) => {
                ev.prevent_default();
                ev.stop_propagation();
                match pos.and_then(name_at) {
                    Some(name) => choose(name),
                    None => close(true),
                }
            }
            KeyAction::Highlight(pos) => {
                ev.prevent_default();
                active.set(Some(pos));
            }
        }
    };

    let shown_context = move || store.current_context();
    view! {
        <span class="context-picker" node_ref=root>
            <button
                class="context-button"
                node_ref=button
                class:prod=move || shown_context().is_some_and(|c| c.prod_like)
                aria-haspopup="listbox"
                aria-expanded=move || open.get().to_string()
                // Stays enabled while connecting, so a context that doesn't
                // answer can be left without waiting for it to time out.
                on:click=move |_| if open.get_untracked() { close(true) } else { show(String::new()) }
                on:keydown=on_key
            >
                {move || match shown_context() {
                    Some(c) => view! { <Entry context=c /> }.into_any(),
                    None => {
                        let label = logic::empty_label(store.contexts.with(Vec::is_empty));
                        view! { <span class="context-name muted">{label}</span> }.into_any()
                    }
                }}
                <svg class="context-caret" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4"
                    stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6.5 9.5 12 15l5.5-5.5" /></svg>
            </button>
            <div class="context-menu" hidden=move || !open.get()>
                <input
                    class="context-filter"
                    type="text"
                    node_ref=input
                    placeholder="Filter contexts…"
                    autocomplete="off"
                    spellcheck="false"
                    role="combobox"
                    aria-label="Filter contexts"
                    aria-expanded=move || open.get().to_string()
                    aria-autocomplete="list"
                    aria-controls="context-list"
                    aria-activedescendant=move || logic::active_descendant(open.get(), active.get())
                    prop:value=move || filter.get()
                    on:input=move |ev| filter.set(event_target_value(&ev))
                    on:keydown=on_key
                />
                <ul class="context-list" id="context-list" role="listbox" aria-label="Contexts" node_ref=list>
                    {move || {
                        let rows = shown.get();
                        if rows.is_empty() {
                            return view! { <li class="context-empty muted">{dropdown::NO_MATCHES}</li> }.into_any();
                        }
                        let contexts = store.contexts.get();
                        rows.into_iter().enumerate().filter_map(|(pos, i)| contexts.get(i).cloned().map(|c| (pos, c))).map(|(pos, c)| {
                            let name = StoredValue::new(c.name.clone());
                            let selected = move || store.context.with(|ctx| name.with_value(|n| ctx.as_ref() == Some(n)));
                            view! {
                                <li
                                    id=logic::option_id(pos)
                                    role="option"
                                    class="context-option"
                                    class:active=move || active.get() == Some(pos)
                                    class:selected=selected
                                    aria-selected=move || selected().to_string()
                                    on:mousemove=move |_| if active.get_untracked() != Some(pos) { active.set(Some(pos)) }
                                    // Not mousedown: that would also close it as an outside click.
                                    on:click=move |_| choose(name.get_value())
                                >
                                    <Entry context=c />
                                </li>
                            }
                        }).collect_view().into_any()
                    }}
                </ul>
            </div>
        </span>
    }
}

/// A context's logo, name and (production-looking) sign.
#[component]
fn Entry(context: ContextInfo) -> impl IntoView {
    view! {
        <ProviderLogo provider=context.provider />
        <span class="context-name" title=context.name.clone()>{context.name.clone()}</span>
        {context.prod_like.then(|| view! { <ProdIcon /> })}
    }
}
