//! How often things refresh: by whether the window is in front, behind
//! other windows or hidden, by the power source, and by Settings › Refresh.

use serde::{Deserialize, Serialize};

/// What the user can see of a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Activity {
    /// Focused and visible.
    Active,
    /// Visible, but another window (or app) has focus.
    Background,
    /// Minimised, fully covered, on another desktop, or the screen is locked.
    Hidden,
}

pub(crate) fn activity_from(hidden: bool, focused: bool) -> Activity {
    match (hidden, focused) {
        (true, _) => Activity::Hidden,
        (false, true) => Activity::Active,
        (false, false) => Activity::Background,
    }
}

/// Seconds between refreshes in front, and behind other windows (`None`: off).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Intervals {
    pub(crate) front: f64,
    pub(crate) back: Option<f64>,
}

const fn iv(front: f64, back: Option<f64>) -> Intervals {
    Intervals { front, back }
}

/// Ages shown as "3m ago".
pub(crate) const CLOCK: Intervals = iv(5.0, Some(30.0));
/// The trace indicator's status.
pub(crate) const TRACE_STATUS: Intervals = iv(15.0, Some(60.0));
/// A capture window's elapsed time.
pub(crate) const CAPTURE_CLOCK: Intervals = iv(0.5, Some(1.0));

/// Settings › Refresh. Hidden windows never refresh; they catch up when shown.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct RefreshPrefs {
    /// Checking the connection, so a dropped VPN is noticed.
    pub(crate) connection: Intervals,
    /// The Cluster page and the other pages built from the overview.
    pub(crate) overview: Intervals,
    /// The selected pod's (or workload's, or object's) Details tab.
    pub(crate) details: Intervals,
    /// On battery or in Low Power Mode, background refreshes are this many
    /// times further apart.
    pub(crate) battery_factor: u32,
}

impl Default for RefreshPrefs {
    fn default() -> Self {
        Self {
            connection: iv(10.0, Some(60.0)),
            overview: iv(30.0, Some(120.0)),
            details: iv(15.0, Some(120.0)),
            battery_factor: 2,
        }
    }
}

/// Choices for refreshing in front, in seconds.
pub(crate) const FRONT_CHOICES: [f64; 7] = [5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0];
/// Choices for refreshing behind other windows; `None` is Off.
pub(crate) const BACK_CHOICES: [Option<f64>; 7] = [Some(10.0), Some(30.0), Some(60.0), Some(120.0), Some(300.0), Some(600.0), None];
/// Choices for slowing background refreshes on battery.
pub(crate) const BATTERY_CHOICES: [u32; 3] = [1, 2, 4];

impl RefreshPrefs {
    /// Values that aren't among the choices (an older version's, or a
    /// hand-edited one) go back to their defaults.
    fn checked(self) -> Self {
        let d = Self::default();
        let one = |v: Intervals, d: Intervals| Intervals {
            front: if FRONT_CHOICES.contains(&v.front) { v.front } else { d.front },
            back: if BACK_CHOICES.contains(&v.back) { v.back } else { d.back },
        };
        Self {
            connection: one(self.connection, d.connection),
            overview: one(self.overview, d.overview),
            details: one(self.details, d.details),
            battery_factor: if BATTERY_CHOICES.contains(&self.battery_factor) { self.battery_factor } else { d.battery_factor },
        }
    }
}

/// Settings › Refresh from its saved JSON; defaults if it doesn't parse.
pub(crate) fn prefs_from(saved: Option<&str>) -> RefreshPrefs {
    saved.and_then(|s| serde_json::from_str::<RefreshPrefs>(s).ok()).unwrap_or_default().checked()
}

/// The saved form read by [`prefs_from`].
pub(crate) fn prefs_text(prefs: &RefreshPrefs) -> String {
    serde_json::to_string(prefs).unwrap_or_default()
}

/// Milliseconds between runs now; `None` while it shouldn't run at all.
pub(crate) fn every_ms(intervals: Intervals, activity: Activity, saving: bool, battery_factor: u32) -> Option<f64> {
    let secs = match activity {
        Activity::Active => intervals.front,
        Activity::Background => intervals.back? * if saving { f64::from(battery_factor.max(1)) } else { 1.0 },
        Activity::Hidden => return None,
    };
    Some(secs * 1000.0)
}

/// How long to wait for the next run, given the last one; 0 if it's overdue
/// (a window shown again after a while catches up at once).
pub(crate) fn wait_ms(last: f64, now: f64, every: f64) -> f64 {
    (last + every - now).clamp(0.0, every)
}

/// A choice as the menus show it: `10 s`, `2 min`, `Off`.
pub(crate) fn choice_text(secs: Option<f64>) -> String {
    match secs {
        None => "Off".into(),
        Some(s) if s >= 60.0 => format!("{} min", s / 60.0),
        Some(s) => format!("{s} s"),
    }
}

/// A battery choice as the menu shows it.
pub(crate) fn battery_text(factor: u32) -> String {
    match factor {
        1 => "as often".into(),
        n => format!("{n}× less often"),
    }
}

/// A choice's value in a `<select>`, and back.
pub(crate) fn choice_value(secs: Option<f64>) -> String {
    secs.map_or_else(|| "off".into(), |s| s.to_string())
}

pub(crate) fn choice_from(value: &str) -> Option<f64> {
    value.parse().ok()
}

/// After waking from sleep, failed connection checks don't count for this
/// long (ms): the network and VPN take a moment to come back.
pub(crate) const WAKE_GRACE_MS: f64 = 30_000.0;

/// Whether a failed connection check counts toward "Not connected".
pub(crate) fn counts_failure(now: f64, grace_until: f64) -> bool {
    now >= grace_until
}

#[cfg(test)]
#[path = "power_tests.rs"]
mod tests;
