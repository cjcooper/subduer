use super::*;

#[test]
fn sleep_is_the_wall_clock_running_ahead() {
    let s = Duration::from_secs;
    assert!(!slept(s(60), s(60)));
    assert!(!slept(s(60), s(75)), "clock adjustments and late timers aren't sleep");
    assert!(slept(s(60), s(80)));
    assert!(slept(s(5), s(3600)));
    // The wall clock set back.
    assert!(!slept(s(60), s(0)));
}

#[test]
fn windows_are_shown_until_they_say_otherwise() {
    let power = Power::default();
    let shown = power.shown("main");
    assert!(shown.is_shown());
    power.set_shown("main", false);
    assert!(!shown.is_shown());
    assert!(power.shown("main-2").is_shown(), "each window has its own");
    power.set_shown("main", true);
    assert!(shown.is_shown());
    power.forget("main");
    assert!(power.shown("main").is_shown(), "a new window by that name starts shown");
}

#[test]
fn power_changes_are_sent_once() {
    let power = Power::default();
    let battery = PowerState { on_battery: true, low_power: false };
    assert!(power.changed(PowerState::default()));
    assert!(!power.changed(PowerState::default()));
    assert!(power.changed(battery));
    assert!(!power.changed(battery));
}

#[test]
fn linux_batteries_run_the_computer_when_discharging() {
    assert!(battery_discharging("Battery\n", "Discharging\n"));
    assert!(!battery_discharging("Battery\n", "Charging\n"));
    assert!(!battery_discharging("Mains\n", "Discharging\n"));
}

#[test]
fn reading_the_power_source_works_here() {
    // Whatever it is, asking doesn't fail or hang.
    let _ = (on_battery(), low_power());
}
