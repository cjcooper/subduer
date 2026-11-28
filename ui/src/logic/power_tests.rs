use super::*;

#[test]
fn activity_follows_focus_and_visibility() {
    assert_eq!(activity_from(false, true), Activity::Active);
    assert_eq!(activity_from(false, false), Activity::Background);
    assert_eq!(activity_from(true, true), Activity::Hidden);
    assert_eq!(activity_from(true, false), Activity::Hidden);
}

#[test]
fn intervals_depend_on_the_window_and_the_battery() {
    let p = RefreshPrefs::default();
    assert_eq!(every_ms(p.connection, Activity::Active, false, 2), Some(10_000.0));
    // In front, the battery doesn't slow it.
    assert_eq!(every_ms(p.connection, Activity::Active, true, 2), Some(10_000.0));
    assert_eq!(every_ms(p.connection, Activity::Background, false, 2), Some(60_000.0));
    assert_eq!(every_ms(p.connection, Activity::Background, true, 2), Some(120_000.0));
    assert_eq!(every_ms(p.connection, Activity::Background, true, 1), Some(60_000.0));
    assert_eq!(every_ms(p.connection, Activity::Hidden, false, 2), None);
    let off = Intervals { front: 30.0, back: None };
    assert_eq!(every_ms(off, Activity::Background, false, 2), None);
    assert_eq!(every_ms(CAPTURE_CLOCK, Activity::Active, false, 2), Some(500.0));
}

#[test]
fn overdue_runs_go_at_once() {
    assert_eq!(wait_ms(1_000.0, 1_000.0, 10_000.0), 10_000.0);
    assert_eq!(wait_ms(1_000.0, 4_000.0, 10_000.0), 7_000.0);
    assert_eq!(wait_ms(1_000.0, 90_000.0, 10_000.0), 0.0);
    // A clock set back doesn't wait longer than one interval.
    assert_eq!(wait_ms(90_000.0, 1_000.0, 10_000.0), 10_000.0);
}

#[test]
fn saved_prefs_round_trip_and_fall_back() {
    let mut p = RefreshPrefs::default();
    p.overview = Intervals { front: 60.0, back: None };
    p.battery_factor = 4;
    assert_eq!(prefs_from(Some(&prefs_text(&p))), p);
    assert_eq!(prefs_from(None), RefreshPrefs::default());
    assert_eq!(prefs_from(Some("not json")), RefreshPrefs::default());
    // Missing fields and values that aren't choices take their defaults.
    let partial = prefs_from(Some(r#"{"details":{"front":7,"back":600},"battery_factor":3}"#));
    assert_eq!(partial.details, Intervals { front: 15.0, back: Some(600.0) });
    assert_eq!(partial.battery_factor, 2);
    assert_eq!(partial.connection, RefreshPrefs::default().connection);
}

#[test]
fn defaults_are_among_the_choices() {
    let d = RefreshPrefs::default();
    for v in [d.connection, d.overview, d.details] {
        assert!(FRONT_CHOICES.contains(&v.front) && BACK_CHOICES.contains(&v.back));
    }
    assert!(BATTERY_CHOICES.contains(&d.battery_factor));
}

#[test]
fn choices_read_well() {
    assert_eq!(choice_text(Some(10.0)), "10 s");
    assert_eq!(choice_text(Some(120.0)), "2 min");
    assert_eq!(choice_text(None), "Off");
    assert_eq!(battery_text(1), "as often");
    assert_eq!(battery_text(4), "4× less often");
    for c in BACK_CHOICES {
        assert_eq!(choice_from(&choice_value(c)), c);
    }
}

#[test]
fn failures_count_after_the_wake_grace() {
    assert!(!counts_failure(1_000.0, 31_000.0));
    assert!(counts_failure(31_000.0, 31_000.0));
    assert!(counts_failure(5.0, 0.0));
}
