use super::*;

#[test]
fn list_positions_and_labels() {
    let ctx = |name: &str| ContextInfo { name: name.into(), cluster: None, namespace: None, prod_like: false, unlocked: false, provider: None };
    let list = vec![ctx("a"), ctx("b")];
    assert_eq!(selected_index(&list, Some("b")), Some(1));
    assert_eq!(selected_index(&list, Some("z")), None);
    assert_eq!(option_id(3), "context-option-3");
    assert_eq!(active_descendant(true, Some(2)).as_deref(), Some("context-option-2"));
    assert_eq!(active_descendant(true, None), None);
    assert_eq!(active_descendant(false, Some(2)), None);
    assert_eq!(empty_label(true), "No contexts");
    assert_eq!(empty_label(false), "Choose a context");
    assert!(is_switch(Some("a"), "b"));
    assert!(is_switch(None, "b"));
    assert!(!is_switch(Some("b"), "b"));
}
