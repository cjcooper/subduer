//! A dropdown whose list narrows as you type, used everywhere in place of a
//! native `<select>` (which can't filter). Closed, it's a button showing the
//! choice; open, a text field over the list. Typing filters the list (every
//! word must appear, any case); arrows, Home and End move; Enter or a click
//! picks; Esc, Tab or a click elsewhere closes. Typing a letter on the closed
//! button opens it with that letter already in the field.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

use crate::logic::dropdown::{self as logic, KeyAction};

/// One entry: the value picked and the text shown (and filtered).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Choice {
    pub(crate) value: String,
    pub(crate) label: String,
}

impl Choice {
    pub(crate) fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self { value: value.into(), label: label.into() }
    }
}

/// Choices whose values are what they show.
pub(crate) fn plain<S: Into<String> + Clone>(values: impl IntoIterator<Item = S>) -> Vec<Choice> {
    values.into_iter().map(|v| Choice::new(v.clone(), v)).collect()
}

/// Gives each dropdown's list and rows ids of their own.
static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

/// `on_pick` runs only when the choice changes, as with a native menu; the
/// button shows whichever choice `value` names, so a caller can hold off a
/// change (e.g. until unsaved edits are discarded) by not updating it.
#[component]
pub(crate) fn Dropdown(
    #[prop(into)] choices: Signal<Vec<Choice>>,
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_pick: Callback<String>,
    #[prop(into, optional)] disabled: Signal<bool>,
    /// Its name for screen readers, where no visible label gives one.
    #[prop(into, optional)]
    label: Option<String>,
    /// Classes added to the outer element.
    #[prop(optional)]
    class: &'static str,
    /// The button's text while `value` isn't one of the choices.
    #[prop(optional)]
    placeholder: &'static str,
) -> impl IntoView {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let open = RwSignal::new(false);
    let filter = RwSignal::new(String::new());
    // A position in `shown`, not in `choices`.
    let active = RwSignal::new(None::<usize>);
    let place = RwSignal::new(String::new());
    let root = NodeRef::<html::Span>::new();
    let button = NodeRef::<html::Button>::new();
    let input = NodeRef::<html::Input>::new();
    let list = NodeRef::<html::Ul>::new();

    let shown = Memo::new(move |_| choices.with(|cs| filter.with(|f| logic::shown(cs.iter().map(|c| c.label.as_str()), f))));
    let current = move || choices.with_untracked(|cs| value.with_untracked(|v| cs.iter().position(|c| &c.value == v)));

    // Typing (or the choices changing while open) moves the highlight.
    Effect::new(move |_| {
        let rows = shown.get();
        if open.get_untracked() {
            active.set(filter.with_untracked(|f| logic::highlight(&rows, current(), f)));
        }
    });

    let show = move |typed: String| {
        if disabled.get_untracked() {
            return;
        }
        if let Some(b) = button.get_untracked() {
            let r = b.get_bounding_client_rect();
            let height = window().inner_height().ok().and_then(|h| h.as_f64()).unwrap_or(800.0);
            place.set(logic::popup_style(r.left(), r.top(), r.bottom(), r.width(), height));
        }
        let rows = choices.with_untracked(|cs| logic::shown(cs.iter().map(|c| c.label.as_str()), &typed));
        active.set(logic::highlight(&rows, current(), &typed));
        filter.set(typed);
        open.set(true);
        // Once the field is drawn.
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
    let pick = move |pos: usize| {
        let picked = shown
            .with_untracked(|rows| rows.get(pos).copied())
            .and_then(|i| choices.with_untracked(|cs| cs.get(i).map(|c| c.value.clone())));
        close(true);
        if let Some(v) = picked
            && value.with_untracked(|now| *now != v)
        {
            on_pick.run(v);
        }
    };

    // Keeps the highlighted row in view as the arrows move it.
    Effect::new(move |_| {
        let (Some(i), Some(list)) = (active.get(), list.get()) else { return };
        let Some(row) = list.children().item(i as u32).and_then(|r| r.dyn_into::<web_sys::HtmlElement>().ok()) else { return };
        let (top, bottom) = (row.offset_top(), row.offset_top() + row.offset_height());
        if let Some(to) = logic::scroll_into_view(top, bottom, list.scroll_top(), list.client_height()) {
            list.set_scroll_top(to);
        }
    });

    // A click anywhere else closes it; so does the window resizing, or
    // anything but the list scrolling, as the list stays where it opened.
    let inside = move |target: Option<web_sys::EventTarget>, el: Option<web_sys::Element>| {
        target.and_then(|t| t.dyn_into::<web_sys::Node>().ok()).is_some_and(|t| el.is_some_and(|e| e.contains(Some(&t))))
    };
    let outside = window_event_listener(leptos::ev::mousedown, move |ev| {
        if open.get_untracked() && !inside(ev.target(), root.get_untracked().map(Into::into)) {
            close(false);
        }
    });
    let resize = window_event_listener(leptos::ev::resize, move |_| {
        if open.get_untracked() {
            close(false);
        }
    });
    let on_scroll = Closure::<dyn FnMut(web_sys::Event)>::new(move |ev: web_sys::Event| {
        if open.try_get_untracked() == Some(true) && !inside(ev.target(), list.get_untracked().map(Into::into)) {
            close(false);
        }
    });
    // Scrolls don't bubble: listen as they go down.
    let _ = window().add_event_listener_with_callback_and_bool("scroll", on_scroll.as_ref().unchecked_ref(), true);
    // Kept until cleanup, which runs before stored values are dropped.
    let on_scroll = StoredValue::new_local(on_scroll);
    on_cleanup(move || {
        outside.remove();
        resize.remove();
        on_scroll.with_value(|f| {
            let _ = window().remove_event_listener_with_callback_and_bool("scroll", f.as_ref().unchecked_ref(), true);
        });
    });

    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        let modified = ev.ctrl_key() || ev.meta_key() || ev.alt_key();
        let len = shown.with_untracked(Vec::len);
        match logic::key_action(&ev.key(), modified, open.get_untracked(), active.get_untracked(), len) {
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
                // Not a dialog's Enter.
                ev.prevent_default();
                ev.stop_propagation();
                match pos {
                    Some(pos) => pick(pos),
                    None => close(true),
                }
            }
            KeyAction::Highlight(pos) => {
                ev.prevent_default();
                active.set(Some(pos));
            }
        }
    };

    let list_id = format!("dropdown-{id}");
    let row_id = move |pos: usize| format!("dropdown-{id}-{pos}");
    let text = move || choices.with(|cs| value.with(|v| cs.iter().find(|c| &c.value == v).map(|c| c.label.clone())));
    let input_label = label.clone();
    view! {
        <span class=format!("dropdown {class}") node_ref=root data-value=move || value.get()>
            <button
                type="button"
                class="dropdown-button"
                node_ref=button
                aria-haspopup="listbox"
                aria-expanded=move || open.get().to_string()
                aria-label=label
                prop:disabled=move || disabled.get()
                on:click=move |_| if open.get_untracked() { close(true) } else { show(String::new()) }
                on:keydown=on_key
            >
                {move || match text() {
                    Some(t) => view! { <span class="dropdown-text" title=t.clone()>{t.clone()}</span> }.into_any(),
                    None => view! { <span class="dropdown-text muted">{placeholder}</span> }.into_any(),
                }}
                <svg class="dropdown-caret" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4"
                    stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6.5 9.5 12 15l5.5-5.5" /></svg>
            </button>
            {move || open.get().then(|| {
                let list_id = list_id.clone();
                view! {
                    <div class="dropdown-popup" style=move || place.get()>
                        <input
                            class="dropdown-filter"
                            type="text"
                            node_ref=input
                            placeholder="Filter…"
                            autocomplete="off"
                            spellcheck="false"
                            role="combobox"
                            aria-expanded="true"
                            aria-autocomplete="list"
                            aria-controls=list_id.clone()
                            aria-label=input_label.clone()
                            aria-activedescendant=move || active.get().map(row_id)
                            prop:value=move || filter.get()
                            on:input=move |ev| filter.set(event_target_value(&ev))
                            on:keydown=on_key
                        />
                        <ul class="dropdown-list" role="listbox" id=list_id node_ref=list>
                            {move || {
                                let rows = shown.get();
                                if rows.is_empty() {
                                    return view! { <li class="dropdown-empty muted">{logic::NO_MATCHES}</li> }.into_any();
                                }
                                rows.into_iter().enumerate().map(|(pos, i)| {
                                    let Choice { value: v, label } = choices.with_untracked(|cs| cs[i].clone());
                                    let row_value = v.clone();
                                    let selected = Memo::new(move |_| value.with(|now| *now == v));
                                    view! {
                                        <li
                                            id=row_id(pos)
                                            data-value=row_value
                                            role="option"
                                            class="dropdown-option"
                                            class:active=move || active.get() == Some(pos)
                                            class:selected=selected
                                            aria-selected=move || selected.get().to_string()
                                            on:mousemove=move |_| if active.get_untracked() != Some(pos) { active.set(Some(pos)) }
                                            // Not mousedown: that would also close it as an outside click.
                                            on:click=move |_| pick(pos)
                                        >
                                            {label}
                                        </li>
                                    }
                                }).collect_view().into_any()
                            }}
                        </ul>
                    </div>
                }
            })}
        </span>
    }
}
