use super::*;

#[test]
fn every_word_of_the_filter_must_appear() {
    assert!(matches("kube-system", ""));
    assert!(matches("kube-system", "  "));
    assert!(matches("kube-system", "SYS"));
    assert!(matches("acme-prod-eu", "eu prod"), "words in any order");
    assert!(!matches("acme-prod-eu", "prod us"));
    assert!(!matches("default", "kube"));
}

#[test]
fn the_filter_leaves_matching_rows_in_order() {
    let labels = ["default", "kube-system", "kube-public", "apps"];
    assert_eq!(shown(labels, ""), vec![0, 1, 2, 3]);
    assert_eq!(shown(labels, "kube"), vec![1, 2]);
    assert_eq!(shown(labels, "P"), vec![2, 3]);
    assert!(shown(labels, "zzz").is_empty());
}

#[test]
fn the_highlight_follows_the_current_choice_until_something_is_typed() {
    assert_eq!(highlight(&[0, 1, 2], Some(2), ""), Some(2));
    assert_eq!(highlight(&[1, 2], Some(2), ""), Some(1), "a position in the shown rows");
    assert_eq!(highlight(&[0, 1, 2], None, ""), Some(0));
    assert_eq!(highlight(&[0, 1, 2], Some(9), ""), Some(0), "not in the list");
    assert_eq!(highlight(&[1, 2], Some(2), "k"), Some(0), "typing: the first match");
    assert_eq!(highlight(&[], Some(0), "k"), None);
}

#[test]
fn arrows_home_and_end() {
    assert_eq!(step("ArrowDown", None, 3), Some(0));
    assert_eq!(step("ArrowDown", Some(1), 3), Some(2));
    assert_eq!(step("ArrowDown", Some(2), 3), Some(2));
    assert_eq!(step("ArrowUp", None, 3), Some(2));
    assert_eq!(step("ArrowUp", Some(0), 3), Some(0));
    assert_eq!(step("Home", Some(2), 3), Some(0));
    assert_eq!(step("End", Some(0), 3), Some(2));
    assert_eq!(step("PageDown", Some(0), 3), Some(2));
    assert_eq!(step("a", Some(0), 3), None);
    assert_eq!(step("ArrowDown", None, 0), None);
}

#[test]
fn keys_on_a_closed_list_open_it() {
    for key in ["ArrowDown", "ArrowUp", "Enter", " "] {
        assert_eq!(key_action(key, false, false, None, 3), KeyAction::Open(String::new()), "{key}");
    }
    assert_eq!(key_action("k", false, false, None, 3), KeyAction::Open("k".into()), "typing starts the filter");
    assert_eq!(key_action("é", false, false, None, 3), KeyAction::Open("é".into()));
    assert_eq!(key_action("k", true, false, None, 3), KeyAction::Ignore, "a shortcut");
    assert_eq!(key_action("Escape", false, false, None, 3), KeyAction::Ignore);
    assert_eq!(key_action("Tab", false, false, None, 3), KeyAction::Ignore);
    assert_eq!(key_action("Shift", false, false, None, 3), KeyAction::Ignore);
}

#[test]
fn keys_on_an_open_list() {
    assert_eq!(key_action("Escape", false, true, Some(0), 3), KeyAction::Escape);
    assert_eq!(key_action("Tab", false, true, Some(0), 3), KeyAction::Tab);
    assert_eq!(key_action("Enter", false, true, Some(1), 3), KeyAction::Pick(Some(1)));
    assert_eq!(key_action("Enter", false, true, None, 3), KeyAction::Pick(None));
    assert_eq!(key_action("Enter", false, true, Some(9), 3), KeyAction::Pick(None), "past the end");
    assert_eq!(key_action("Enter", false, true, Some(0), 0), KeyAction::Pick(None), "nothing matches");
    assert_eq!(key_action("End", false, true, Some(0), 3), KeyAction::Highlight(2));
    assert_eq!(key_action("ArrowDown", false, true, Some(0), 3), KeyAction::Highlight(1));
    // Letters and Space are typed into the filter.
    assert_eq!(key_action("s", false, true, Some(0), 3), KeyAction::Ignore);
    assert_eq!(key_action(" ", false, true, Some(0), 3), KeyAction::Ignore);
    assert_eq!(key_action("Backspace", false, true, Some(0), 3), KeyAction::Ignore);
}

#[test]
fn highlighted_rows_scroll_into_view() {
    // A 200px list scrolled to 100 shows 100..300.
    assert_eq!(scroll_into_view(50, 80, 100, 200), Some(50), "above: to its top");
    assert_eq!(scroll_into_view(290, 320, 100, 200), Some(120), "below: to its bottom");
    assert_eq!(scroll_into_view(150, 180, 100, 200), None);
}

#[test]
fn the_list_opens_below_unless_there_is_more_room_above() {
    let below = popup_style(10.0, 100.0, 130.0, 200.0, 900.0);
    assert!(below.contains("left:10px;min-width:200px"), "{below}");
    assert!(below.contains("top:134px;max-height:320px"), "{below}");
    // Near the bottom: over the button, as tall as fits.
    let above = popup_style(10.0, 700.0, 730.0, 200.0, 800.0);
    assert!(above.contains("bottom:104px;max-height:320px"), "{above}");
    // Little room either way: whichever side has more.
    let tight = popup_style(10.0, 150.0, 180.0, 200.0, 400.0);
    assert!(tight.contains("top:184px;max-height:208px"), "{tight}");
}
