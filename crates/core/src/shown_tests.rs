use std::time::Duration;

use super::*;

async fn resolves(shown: &mut Shown) -> bool {
    tokio::time::timeout(Duration::from_millis(50), shown.became_shown()).await.is_ok()
}

#[tokio::test]
async fn follows_the_window() {
    let (tx, rx) = watch::channel(true);
    let mut shown = Shown::new(rx);
    assert!(shown.is_shown());
    tx.send_replace(false);
    assert!(!shown.is_shown());
    assert!(!resolves(&mut shown).await, "still hidden");
    tx.send_replace(true);
    assert!(resolves(&mut shown).await);
    assert!(shown.is_shown());
    // Once seen, it waits for the next time.
    assert!(!resolves(&mut shown).await);
}

#[tokio::test]
async fn always_shown_never_becomes_shown() {
    let mut shown = Shown::always();
    assert!(shown.is_shown());
    assert!(!resolves(&mut shown).await);
    // A closed window's state doesn't spin.
    let (tx, rx) = watch::channel(false);
    let mut shown = Shown::new(rx);
    drop(tx);
    assert!(!resolves(&mut shown).await);
}
