//! Refreshing only as much as someone can see: every window follows whether
//! it's in front, behind other windows or hidden, tells the backend (its
//! streams hold updates while hidden), and pauses endless animations when not
//! in front. Timers started with [`every`] follow that, the power source and
//! Settings › Refresh. What the values mean is in [`crate::logic::power`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use leptos::prelude::*;
use serde::Serialize;
use subduer_types::{PowerState, power_events};

pub(crate) use crate::logic::power::{Activity, Intervals, RefreshPrefs};
use crate::logic::power as logic;
use crate::tauri::{NoArgs, invoke};

const PREFS_KEY: &str = "refresh.intervals";

thread_local! {
    static ACTIVITY: ArcRwSignal<Activity> = ArcRwSignal::new(Activity::Active);
    static POWER: ArcRwSignal<PowerState> = ArcRwSignal::new(PowerState::default());
    static PREFS: ArcRwSignal<RefreshPrefs> = ArcRwSignal::new(load_prefs());
}

/// This window's activity (tracked).
pub(crate) fn activity() -> Activity {
    ACTIVITY.with(|s| s.get())
}

/// What the computer runs on (tracked).
pub(crate) fn power() -> PowerState {
    POWER.with(|s| s.get())
}

/// Settings › Refresh (tracked).
pub(crate) fn prefs() -> RefreshPrefs {
    PREFS.with(|s| s.get())
}

fn load_prefs() -> RefreshPrefs {
    logic::prefs_from(crate::prefs::storage().and_then(|s| s.get_item(PREFS_KEY).ok().flatten()).as_deref())
}

/// Saves Settings › Refresh; other windows pick it up from `storage`.
pub(crate) fn save_prefs(prefs: RefreshPrefs) {
    if let Some(s) = crate::prefs::storage() {
        let _ = s.set_item(PREFS_KEY, &logic::prefs_text(&prefs));
    }
    PREFS.with(|s| s.set(prefs));
}

fn current() -> Activity {
    let doc = document();
    logic::activity_from(doc.hidden(), doc.has_focus().unwrap_or(true))
}

/// Follows this window's activity and the power source, for as long as the
/// page lives. Called once per window, before it mounts.
pub fn follow_window() {
    fn update() {
        let now = current();
        let was = ACTIVITY.with(|s| s.get_untracked());
        if let Some(root) = document().document_element() {
            let _ = if now == Activity::Active { root.remove_attribute("data-inactive") } else { root.set_attribute("data-inactive", "") };
        }
        if (now == Activity::Hidden) != (was == Activity::Hidden) {
            report_shown(now != Activity::Hidden);
        }
        if now != was {
            ACTIVITY.with(|s| s.set(now));
        }
        // Back in view: what's it running on now? (Asking also notices sleep.)
        if was == Activity::Hidden && now != Activity::Hidden || was != Activity::Active && now == Activity::Active {
            refresh_power();
        }
    }
    // Starts as Active, so a window that opens hidden says so.
    update();
    if current() == Activity::Hidden {
        report_shown(false);
    }
    let visibility = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(update);
    let _ = document().add_event_listener_with_callback("visibilitychange", wasm_bindgen::JsCast::unchecked_ref(visibility.as_ref()));
    // These live as long as the window.
    visibility.forget();
    std::mem::forget(window_event_listener_untyped("focus", |_| update()));
    std::mem::forget(window_event_listener_untyped("blur", |_| update()));
    std::mem::forget(window_event_listener_untyped("storage", |_| PREFS.with(|s| s.set(load_prefs()))));
    wasm_bindgen_futures::spawn_local(async {
        crate::tauri::listen::<PowerState>(power_events::POWER_CHANGED, |p| POWER.with(|s| s.set(p))).await;
    });
    refresh_power();
}

fn report_shown(shown: bool) {
    #[derive(Serialize)]
    struct Args {
        shown: bool,
    }
    wasm_bindgen_futures::spawn_local(async move {
        let _ = invoke::<_, ()>("set_window_shown", &Args { shown }).await;
    });
}

fn refresh_power() {
    wasm_bindgen_futures::spawn_local(async {
        if let Ok(p) = invoke::<_, PowerState>("power_state", &NoArgs {}).await {
            POWER.with(|s| s.set(p));
        }
    });
}

struct Timer {
    run: Box<dyn Fn()>,
    /// When it last ran (ms).
    last: Cell<f64>,
    /// Milliseconds between runs now; `None` while paused.
    every: Cell<Option<f64>>,
    pending: RefCell<Option<TimeoutHandle>>,
}

fn arm(timer: &Rc<Timer>) {
    if let Some(handle) = timer.pending.borrow_mut().take() {
        handle.clear();
    }
    let Some(every) = timer.every.get() else { return };
    let wait = logic::wait_ms(timer.last.get(), js_sys::Date::now(), every);
    let next = timer.clone();
    let fire = move || {
        next.last.set(js_sys::Date::now());
        untrack(|| (next.run)());
        arm(&next);
    };
    if let Ok(handle) = set_timeout_with_handle(fire, Duration::from_millis(wait as u64)) {
        *timer.pending.borrow_mut() = Some(handle);
    }
}

/// Runs `run` repeatedly, `intervals` apart (tracked, so it can follow
/// Settings › Refresh), as this window's activity and the power source allow.
/// The first run is one interval from now. Paused while hidden; a run missed
/// meanwhile happens as soon as the window is back.
pub(crate) fn every(intervals: impl Fn() -> Intervals + 'static, run: impl Fn() + 'static) {
    let timer = Rc::new(Timer { run: Box::new(run), last: Cell::new(js_sys::Date::now()), every: Cell::new(None), pending: RefCell::new(None) });
    Effect::new(move |_| {
        let ms = logic::every_ms(intervals(), activity(), power().saving(), prefs().battery_factor);
        timer.every.set(ms);
        arm(&timer);
    });
}
