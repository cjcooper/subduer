//! Filterable dropdowns (dropdown.rs and the Context menu): which entries a
//! typed filter leaves, and what each key does.

/// Whether `text` matches `filter`: every word of the filter appears in it,
/// ignoring case. An empty filter matches everything.
pub(crate) fn matches(text: &str, filter: &str) -> bool {
    let text = text.to_lowercase();
    filter.split_whitespace().all(|word| text.contains(&word.to_lowercase()))
}

/// The positions of the `labels` that `filter` leaves, in order.
pub(crate) fn shown<'a>(labels: impl IntoIterator<Item = &'a str>, filter: &str) -> Vec<usize> {
    labels.into_iter().enumerate().filter(|(_, l)| matches(l, filter)).map(|(i, _)| i).collect()
}

/// The highlighted row (a position in `shown`) once the list or its filter
/// changes: the current choice while nothing is typed, else the first match.
pub(crate) fn highlight(shown: &[usize], current: Option<usize>, filter: &str) -> Option<usize> {
    if shown.is_empty() {
        return None;
    }
    let at_current = filter.trim().is_empty().then(|| current.and_then(|c| shown.iter().position(|&i| i == c))).flatten();
    Some(at_current.unwrap_or(0))
}

/// The index after `from` for `key` in a list of `len` (`None` if the key
/// doesn't move the highlight).
pub(crate) fn step(key: &str, from: Option<usize>, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    match key {
        "ArrowDown" => Some(from.map_or(0, |i| (i + 1).min(last))),
        "ArrowUp" => Some(from.map_or(last, |i| i.saturating_sub(1))),
        "Home" | "PageUp" => Some(0),
        "End" | "PageDown" => Some(last),
        _ => None,
    }
}

/// What a key press does to a dropdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KeyAction {
    /// Nothing; the key goes on as usual (into the filter, when open).
    Ignore,
    /// Opens the closed list with this already typed into its filter (the
    /// key's default is prevented).
    Open(String),
    /// Esc: closes it, and nothing else gets this Esc.
    Escape,
    /// Tab: closes it and moves focus on as usual.
    Tab,
    /// Enter: picks the row at this position in the shown list, or closes
    /// without one.
    Pick(Option<usize>),
    /// Moves the highlight to this position (the key's default is prevented).
    Highlight(usize),
}

/// What `key` does with the list `open` or not, the highlight at `active`
/// and `len` rows shown. `modified`: Ctrl, ⌘ or Alt is held, so a letter is
/// a shortcut rather than typing.
pub(crate) fn key_action(key: &str, modified: bool, open: bool, active: Option<usize>, len: usize) -> KeyAction {
    if !open {
        return match key {
            "ArrowDown" | "ArrowUp" | "Enter" | " " => KeyAction::Open(String::new()),
            _ if !modified && key.chars().count() == 1 => KeyAction::Open(key.to_owned()),
            _ => KeyAction::Ignore,
        };
    }
    match key {
        "Escape" => KeyAction::Escape,
        "Tab" => KeyAction::Tab,
        "Enter" => KeyAction::Pick(active.filter(|&i| i < len)),
        _ => step(key, active, len).map_or(KeyAction::Ignore, KeyAction::Highlight),
    }
}

/// The list's new `scrollTop` so a row from `top` to `bottom` is in view,
/// or `None` if it already is.
pub(crate) fn scroll_into_view(top: i32, bottom: i32, scroll_top: i32, height: i32) -> Option<i32> {
    if top < scroll_top {
        Some(top)
    } else if bottom > scroll_top + height {
        Some(bottom - height)
    } else {
        None
    }
}

/// The text shown when a filter leaves nothing.
pub(crate) const NO_MATCHES: &str = "No matches";

/// The open list's tallest (px).
const MAX_HEIGHT: f64 = 320.0;
/// Room kept between the list and the window's edges (px).
const MARGIN: f64 = 8.0;
/// Between the button and the list (px).
const GAP: f64 = 4.0;

/// Where the open list goes, as a `style`: fixed under the button from
/// `left`, `top` to `bottom` and `width` wide, or over it when the window
/// (`viewport` high) has more room above. Fixed, so a dialog or panel that
/// scrolls doesn't cut it off.
pub(crate) fn popup_style(left: f64, top: f64, bottom: f64, width: f64, viewport: f64) -> String {
    let below = viewport - bottom - GAP - MARGIN;
    let above = top - GAP - MARGIN;
    let common = format!("left:{left:.0}px;min-width:{width:.0}px;max-width:max({width:.0}px,min(420px,calc(100vw - {:.0}px)))", left + MARGIN);
    if below >= MAX_HEIGHT || below >= above {
        format!("{common};top:{:.0}px;max-height:{:.0}px", bottom + GAP, below.clamp(0.0, MAX_HEIGHT))
    } else {
        format!("{common};bottom:{:.0}px;max-height:{:.0}px", viewport - top + GAP, above.clamp(0.0, MAX_HEIGHT))
    }
}

#[cfg(test)]
#[path = "dropdown_tests.rs"]
mod tests;
