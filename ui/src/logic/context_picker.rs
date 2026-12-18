//! The Context menu's list logic (its keys and filter: logic/dropdown.rs).

use subduer_types::ContextInfo;

/// Where the context named `current` is in the list.
pub(crate) fn selected_index(contexts: &[ContextInfo], current: Option<&str>) -> Option<usize> {
    contexts.iter().position(|c| Some(c.name.as_str()) == current)
}

/// The id of option `i`, for `aria-activedescendant`.
pub(crate) fn option_id(i: usize) -> String {
    format!("context-option-{i}")
}

/// The filter field's `aria-activedescendant`: the highlighted option while open.
pub(crate) fn active_descendant(open: bool, active: Option<usize>) -> Option<String> {
    open.then_some(active).flatten().map(option_id)
}

/// The button's text with no context chosen.
pub(crate) fn empty_label(no_contexts: bool) -> &'static str {
    if no_contexts { "No contexts" } else { "Choose a context" }
}

/// Whether picking `ctx` changes anything: the context shown is left alone,
/// as with a native menu.
pub(crate) fn is_switch(current: Option<&str>, ctx: &str) -> bool {
    current != Some(ctx)
}

#[cfg(test)]
#[path = "context_picker_tests.rs"]
mod tests;
