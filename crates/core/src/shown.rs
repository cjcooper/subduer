//! Whether the window a stream feeds can be seen. While it can't (minimised,
//! hidden behind other windows, the screen locked), streams keep their
//! connections but hold their updates, and send one catch-up when it can
//! again: nobody watches a hidden table change, and sending to it costs power.

use tokio::sync::watch;

/// A window's shown state, as its streams follow it.
#[derive(Debug, Clone)]
pub struct Shown(Option<watch::Receiver<bool>>);

impl Shown {
    /// Always shown: for a stream with no window (tests, examples).
    pub fn always() -> Self {
        Self(None)
    }

    /// Follows a window's state, set with the sender.
    pub fn new(rx: watch::Receiver<bool>) -> Self {
        Self(Some(rx))
    }

    pub fn is_shown(&self) -> bool {
        self.0.as_ref().is_none_or(|rx| *rx.borrow())
    }

    /// Resolves the next time the window becomes shown. Never, for
    /// [`Shown::always`] or once the window's state is gone.
    pub async fn became_shown(&mut self) {
        if let Some(rx) = &mut self.0 {
            while rx.changed().await.is_ok() {
                if *rx.borrow_and_update() {
                    return;
                }
            }
        }
        std::future::pending().await
    }
}

#[cfg(test)]
#[path = "shown_tests.rs"]
mod tests;
