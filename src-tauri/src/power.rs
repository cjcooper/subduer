//! Saving power: which windows can be seen, what the computer runs on, and
//! noticing it woke from sleep.
//!
//! - Each window says when it's hidden or shown (`set_window_shown`); its
//!   table watch and log stream hold their updates meanwhile
//!   ([`subduer_core::shown`]).
//! - The power source and Low Power Mode are checked every [`CHECK_EVERY`]
//!   and when a window asks (`power_state`, on focus); a change goes to every
//!   window as `power-changed`, so the UI refreshes less often on battery.
//! - Sleep is noticed by the wall clock jumping ahead of the monotonic clock,
//!   which stops while asleep (macOS, Linux). Every window then gets
//!   `system-woke`, so it checks its connection and restarts its watch
//!   instead of waiting on connections that died in the meantime.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use subduer_core::shown::Shown;
use subduer_core::types::{PowerState, power_events};
use tauri::{AppHandle, Emitter, Manager, Runtime, State, WebviewWindow};
use tokio::sync::watch;

use crate::AppState;

/// How often the power source and sleep are checked in the background.
const CHECK_EVERY: Duration = Duration::from_secs(60);

/// The wall clock got this far ahead of the monotonic clock: the computer slept.
const SLEPT_AT_LEAST: Duration = Duration::from_secs(20);

pub struct Power {
    /// Each window's shown state, by label; windows not listed are shown.
    shown: Mutex<HashMap<String, watch::Sender<bool>>>,
    /// Both clocks at the last check.
    clocks: Mutex<(Instant, SystemTime)>,
    /// The power state last sent.
    last: Mutex<Option<PowerState>>,
}

impl Default for Power {
    fn default() -> Self {
        Self { shown: Mutex::default(), clocks: Mutex::new((Instant::now(), SystemTime::now())), last: Mutex::default() }
    }
}

impl Power {
    fn sender(&self, label: &str) -> watch::Sender<bool> {
        self.shown.lock().unwrap().entry(label.to_owned()).or_insert_with(|| watch::Sender::new(true)).clone()
    }

    /// Window `label`'s shown state, for a stream that feeds it.
    pub fn shown(&self, label: &str) -> Shown {
        Shown::new(self.sender(label).subscribe())
    }

    pub fn set_shown(&self, label: &str, shown: bool) {
        self.sender(label).send_if_modified(|s| std::mem::replace(s, shown) != shown);
    }

    /// The window closed.
    pub fn forget(&self, label: &str) {
        self.shown.lock().unwrap().remove(label);
    }

    /// Whether the computer slept since the last check.
    fn woke(&self) -> bool {
        let mut clocks = self.clocks.lock().unwrap();
        let now = (Instant::now(), SystemTime::now());
        let slept = slept(now.0 - clocks.0, now.1.duration_since(clocks.1).unwrap_or_default());
        *clocks = now;
        slept
    }

    /// Records `state`; true if it differs from the last one.
    fn changed(&self, state: PowerState) -> bool {
        self.last.lock().unwrap().replace(state) != Some(state)
    }
}

/// Whether the wall clock ran ahead of the monotonic one by enough to mean sleep.
pub(crate) fn slept(monotonic: Duration, wall: Duration) -> bool {
    wall.saturating_sub(monotonic) >= SLEPT_AT_LEAST
}

/// A window was hidden (minimised, covered, the screen locked) or shown again.
#[tauri::command]
pub fn set_window_shown<R: Runtime>(window: WebviewWindow<R>, state: State<'_, AppState>, shown: bool) {
    tracing::debug!(window = %window.label(), shown, "window shown");
    state.power.set_shown(window.label(), shown);
}

/// What the computer runs on now. Asking also checks for sleep, so a window
/// that comes back after the lid opens hears `system-woke` straight away.
#[tauri::command]
pub fn power_state<R: Runtime>(app: AppHandle<R>) -> PowerState {
    check(&app)
}

/// Checks for sleep and power changes every [`CHECK_EVERY`], until the app quits.
pub async fn run<R: Runtime>(app: AppHandle<R>) {
    loop {
        check(&app);
        tokio::time::sleep(CHECK_EVERY).await;
    }
}

fn check<R: Runtime>(app: &AppHandle<R>) -> PowerState {
    let power = &app.state::<AppState>().power;
    if power.woke() {
        tracing::info!("woke from sleep");
        crate::log_err(app.emit(power_events::WOKE, ()), "woke emit failed");
    }
    let state = PowerState { on_battery: on_battery(), low_power: low_power() };
    if power.changed(state) {
        tracing::info!(?state, "power changed");
        crate::log_err(app.emit(power_events::POWER_CHANGED, state), "power emit failed");
    }
    state
}

#[cfg(target_os = "macos")]
fn on_battery() -> bool {
    use std::ffi::{CStr, c_char, c_void};
    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPSCopyPowerSourcesInfo() -> *const c_void;
        fn IOPSGetProvidingPowerSourceType(snapshot: *const c_void) -> *const c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
        fn CFStringGetCString(s: *const c_void, buf: *mut c_char, size: isize, encoding: u32) -> u8;
    }
    const UTF8: u32 = 0x0800_0100;
    // SAFETY: the snapshot is released once read; the type string belongs to it.
    unsafe {
        let snapshot = IOPSCopyPowerSourcesInfo();
        if snapshot.is_null() {
            return false;
        }
        let kind = IOPSGetProvidingPowerSourceType(snapshot);
        let mut buf = [0 as c_char; 64];
        let ok = !kind.is_null() && CFStringGetCString(kind, buf.as_mut_ptr(), buf.len() as isize, UTF8) != 0;
        let battery = ok && CStr::from_ptr(buf.as_ptr()).to_bytes() == b"Battery Power";
        CFRelease(snapshot);
        battery
    }
}

#[cfg(target_os = "linux")]
fn on_battery() -> bool {
    let Ok(dir) = std::fs::read_dir("/sys/class/power_supply") else { return false };
    dir.flatten().any(|supply| {
        let read = |name: &str| std::fs::read_to_string(supply.path().join(name)).unwrap_or_default();
        battery_discharging(&read("type"), &read("status"))
    })
}

/// A `/sys/class/power_supply` entry is a battery running the computer.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn battery_discharging(kind: &str, status: &str) -> bool {
    kind.trim() == "Battery" && status.trim() == "Discharging"
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn on_battery() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn low_power() -> bool {
    objc2_foundation::NSProcessInfo::processInfo().isLowPowerModeEnabled()
}

#[cfg(not(target_os = "macos"))]
fn low_power() -> bool {
    false
}

#[cfg(test)]
#[path = "power_tests.rs"]
mod tests;
