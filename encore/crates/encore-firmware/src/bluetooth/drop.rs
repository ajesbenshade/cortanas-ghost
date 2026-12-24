//! Bluetooth drop recovery: debounce duplicate disconnects and decide when
//! the speaker should page the last bonded source again.
//!
//! Classic A2DP and BLE share one radio. A brief ACL flap can emit both an
//! AVDTP teardown and a management disconnect; treating each as a fresh drop
//! used to leave the mixer muted, the dashboard stuck on "connected", or the
//! source never paged. These helpers keep that path deterministic and
//! host-testable.

use std::time::{Duration, Instant};

/// Ignore a second disconnect for the same address inside this window.
pub const DEBOUNCE: Duration = Duration::from_millis(800);
/// How many poll ticks to spend paging a source after an unexpected drop.
pub const RECONNECT_RETRIES: u8 = 6;

/// True when this disconnect is a duplicate of one already handled.
pub fn duplicate_disconnect(last: Option<(Instant, &str)>, now: Instant, addr: &str) -> bool {
    last.is_some_and(|(at, prev)| prev == addr && now.saturating_duration_since(at) < DEBOUNCE)
}

/// After a drop, page the source that just left if it is still bonded.
pub fn should_page_after_drop(
    addr: &str,
    bonded: impl IntoIterator<Item = impl AsRef<str>>,
) -> bool {
    !addr.is_empty() && bonded.into_iter().any(|a| a.as_ref() == addr)
}

/// Dashboard hint while a post-drop reconnect window is open.
pub fn reconnecting_label(retries_left: u8, connected: bool, name: Option<&str>) -> Option<String> {
    if retries_left == 0 || connected {
        None
    } else {
        name.filter(|n| !n.is_empty()).map(str::to_string)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_disconnects_are_debounced() {
        let t0 = Instant::now();
        assert!(!duplicate_disconnect(None, t0, "AA:BB:CC:DD:EE:FF"));
        assert!(duplicate_disconnect(
            Some((t0, "AA:BB:CC:DD:EE:FF")),
            t0 + Duration::from_millis(200),
            "AA:BB:CC:DD:EE:FF"
        ));
        assert!(!duplicate_disconnect(
            Some((t0, "AA:BB:CC:DD:EE:FF")),
            t0 + DEBOUNCE,
            "AA:BB:CC:DD:EE:FF"
        ));
        assert!(!duplicate_disconnect(
            Some((t0, "AA:BB:CC:DD:EE:FF")),
            t0 + Duration::from_millis(100),
            "11:22:33:44:55:66"
        ));
    }

    #[test]
    fn pages_only_a_bonded_source() {
        assert!(should_page_after_drop(
            "AA:BB:CC:DD:EE:FF",
            ["AA:BB:CC:DD:EE:FF"]
        ));
        assert!(!should_page_after_drop(
            "AA:BB:CC:DD:EE:FF",
            ["11:22:33:44:55:66"]
        ));
        assert!(!should_page_after_drop("", ["AA:BB:CC:DD:EE:FF"]));
    }

    #[test]
    fn reconnecting_hint_clears_when_connected_or_exhausted() {
        assert_eq!(
            reconnecting_label(3, false, Some("Phone")).as_deref(),
            Some("Phone")
        );
        assert_eq!(reconnecting_label(3, true, Some("Phone")), None);
        assert_eq!(reconnecting_label(0, false, Some("Phone")), None);
        assert_eq!(reconnecting_label(2, false, Some("")), None);
    }
}
