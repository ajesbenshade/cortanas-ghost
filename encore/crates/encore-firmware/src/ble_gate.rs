use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
struct Windows {
    button: Option<Instant>,
    dashboard: Option<Instant>,
}

/// Shared, time-limited authorization for BLE provisioning.
#[derive(Default)]
pub struct BleGate {
    windows: Mutex<Windows>,
}

impl BleGate {
    fn windows(&self) -> MutexGuard<'_, Windows> {
        self.windows.lock().unwrap_or_else(|poisoned| {
            let mut windows = poisoned.into_inner();
            *windows = Windows::default();
            self.windows.clear_poison();
            windows
        })
    }

    pub fn open_button(&self) {
        self.windows().button = Some(Instant::now() + WINDOW);
    }

    pub fn set_dashboard(&self, open: bool) {
        self.windows().dashboard = open.then(|| Instant::now() + WINDOW);
    }

    /// Cancel both explicit windows; network recovery conditions still apply.
    pub fn close(&self) {
        *self.windows() = Windows::default();
    }

    pub fn reason(&self, wifi_connected: bool, setup_ap: bool) -> &'static str {
        if !wifi_connected {
            return "wifi_disconnected";
        }
        if setup_ap {
            return "setup_ap";
        }
        let windows = self.windows();
        let now = Instant::now();
        if windows.button.is_some_and(|deadline| now < deadline) {
            "button_window"
        } else if windows.dashboard.is_some_and(|deadline| now < deadline) {
            "dashboard_window"
        } else {
            "locked"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_conditions_and_explicit_windows() {
        let gate = BleGate::default();
        assert_eq!(gate.reason(true, false), "locked");
        assert_eq!(gate.reason(false, true), "wifi_disconnected");
        assert_eq!(gate.reason(true, true), "setup_ap");

        gate.set_dashboard(true);
        assert_eq!(gate.reason(true, false), "dashboard_window");
        gate.open_button();
        assert_eq!(gate.reason(true, false), "button_window");
        gate.set_dashboard(false);
        assert_eq!(gate.reason(true, false), "button_window");
        gate.close();
        assert_eq!(gate.reason(true, false), "locked");
        assert_eq!(gate.reason(false, false), "wifi_disconnected");
    }

    #[test]
    fn windows_expire_independently_and_can_be_refreshed() {
        let gate = BleGate::default();
        let before = Instant::now();
        gate.open_button();
        gate.set_dashboard(true);
        let after = Instant::now();
        {
            let mut windows = gate.windows();
            let now = Instant::now();
            assert!((before + WINDOW..=after + WINDOW).contains(&windows.button.unwrap()));
            assert!((before + WINDOW..=after + WINDOW).contains(&windows.dashboard.unwrap()));
            windows.button = Some(now);
        }
        assert_eq!(gate.reason(true, false), "dashboard_window");
        gate.windows().dashboard = Some(Instant::now());
        assert_eq!(gate.reason(true, false), "locked");
        gate.open_button();
        assert_eq!(gate.reason(true, false), "button_window");
        gate.set_dashboard(true);
        gate.close();
        gate.set_dashboard(true);
        assert_eq!(gate.reason(true, false), "dashboard_window");
    }

    #[test]
    fn poisoned_mutex_discards_windows() {
        let gate = BleGate::default();
        gate.open_button();
        std::thread::scope(|scope| {
            let _ = scope
                .spawn(|| {
                    let _guard = gate.windows.lock().unwrap();
                    panic!("poison test");
                })
                .join();
        });
        assert_eq!(gate.reason(true, false), "locked");
        gate.set_dashboard(true);
        assert_eq!(gate.reason(true, false), "dashboard_window");
    }
}
