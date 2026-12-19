//! wpa_supplicant control interface client.
//!
//! Uses `wpa_cli` command-line tool to communicate with wpa_supplicant.
//! The raw Unix datagram socket approach doesn't work on this device
//! (permission issues with /data/wifi owned by wifi:wifi), but wpa_cli
//! handles it correctly.

use anyhow::{bail, Context, Result};
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;
use tracing::{debug, info, warn};

/// Default control interface directory (matches wpa_supplicant.conf.in)
const WPA_CTRL_DIR: &str = "/data/wifi";
const WPA_CTRL_IFACE: &str = "wlan0";
/// Android init.rc creates the socket here instead of WPA_CTRL_DIR
const WPA_CTRL_ANDROID: &str = "/dev/socket/wpa_wlan0";

const WPA_SUPPLICANT_BIN: &str = "/bin/wpa_supplicant";
const WPA_SUPPLICANT_CONF: &str = "/data/wifi/wpa_supplicant.conf";
const WPA_ENTROPY: &str = "/data/wifi/entropy.bin";

/// WiFi network scan result
#[derive(Debug, Clone)]
pub struct ScanResult {
    pub bssid: String,
    pub frequency: u32,
    pub signal: i32,
    pub ssid: String,
}

/// WiFi connection status
#[derive(Debug, Clone, Default)]
pub struct WpaStatus {
    pub wpa_state: String,
    pub ssid: Option<String>,
    pub ip_address: Option<String>,
}

/// Check if wpa_supplicant process is running.
fn is_process_running() -> bool {
    Command::new("pgrep")
        .arg("wpa_supplicant")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Ensure wpa_supplicant is running. If not, start it in daemon mode.
/// Returns Ok(()) if wpa_supplicant is ready.
pub fn ensure_running() -> Result<()> {
    let ctrl_path = format!("{}/{}", WPA_CTRL_DIR, WPA_CTRL_IFACE);

    // Check if already running by process list (most reliable)
    if is_process_running() {
        // Process exists — wait for socket (cold boot can take 15-20s for wpa_supplicant
        // to create the control socket, especially when WiFi firmware is still loading).
        // Android init.rc puts the socket at /dev/socket/wpa_wlan0 instead of /data/wifi/wlan0.
        for i in 0..60 {
            if std::path::Path::new(&ctrl_path).exists()
                || std::path::Path::new(WPA_CTRL_ANDROID).exists()
            {
                if i > 0 {
                    info!("wpa_supplicant control socket ready after {}ms", i * 250);
                } else {
                    debug!("wpa_supplicant already running");
                }
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        // 15s without socket — interface may not exist yet
        warn!("wpa_supplicant running but control socket not found after 15s");
        return Ok(());
    }

    info!("wpa_supplicant not running, starting it");

    // Ensure config directory exists
    std::fs::create_dir_all(WPA_CTRL_DIR).ok();

    // Ensure config file exists
    if !std::path::Path::new(WPA_SUPPLICANT_CONF).exists() {
        info!("creating {}", WPA_SUPPLICANT_CONF);
        std::fs::write(
            WPA_SUPPLICANT_CONF,
            "ctrl_interface=/data/wifi\nupdate_config=1\ncountry=US\n",
        )
        .context("failed to write wpa_supplicant.conf")?;
    }

    // Start wpa_supplicant in daemon mode
    let status = Command::new(WPA_SUPPLICANT_BIN)
        .args([
            "-B",
            "-Dnl80211",
            "-iwlan0",
            "-c",
            WPA_SUPPLICANT_CONF,
            &format!("-e{}", WPA_ENTROPY),
        ])
        .status()
        .context("failed to start wpa_supplicant")?;

    if !status.success() {
        bail!("wpa_supplicant exited with {}", status);
    }

    // Wait for control socket to appear (up to 5 seconds)
    for i in 0..50 {
        if std::path::Path::new(&ctrl_path).exists()
            || std::path::Path::new(WPA_CTRL_ANDROID).exists()
        {
            info!("wpa_supplicant ready after {}ms", i * 100);
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    bail!("wpa_supplicant started but control socket did not appear within 5s")
}

/// Take exclusive control of wpa_supplicant by ADOPTING the stock init.rc
/// instance rather than starting a competing one.
///
/// The stock Android `init.rc` runs its own `wpa_supplicant` service on wlan0
/// (`class service`, not disabled) that auto-connects from the saved config. If
/// Encore also starts one, two daemons fight over the single radio — the STA
/// connects then instantly drops as they stomp each other's network list. And the
/// service starts at a boot-timing we can't reliably pre-empt (stopping it before
/// init's class_start runs is a no-op; init just launches a fresh one after us).
///
/// So instead: clean the persisted config (no saved networks → the stock instance
/// can't auto-connect behind us; Encore adds the network at runtime and persists
/// creds in config.toml), wait for the single stock instance + its control socket,
/// and `reconfigure` it to the clean config. Encore then drives that one instance.
/// Only if the stock instance never appears do we start our own as a fallback.
///
/// Called once at network startup, before any connect attempt.
pub fn take_ownership() {
    // Clean the persisted config first so the stock instance reads an empty
    // network list (no auto-connect), whether it starts before or after us.
    std::fs::create_dir_all(WPA_CTRL_DIR).ok();
    if let Err(e) = std::fs::write(
        WPA_SUPPLICANT_CONF,
        "ctrl_interface=/data/wifi\nupdate_config=1\ncountry=US\n",
    ) {
        warn!("wpa: failed to write clean config: {}", e);
    }

    // Wait for the stock wpa_supplicant + its control socket (up to 20s at cold
    // boot — it can start several seconds after us).
    let ctrl_path = format!("{}/{}", WPA_CTRL_DIR, WPA_CTRL_IFACE);
    let mut up = false;
    for _ in 0..40 {
        if is_process_running()
            && (std::path::Path::new(&ctrl_path).exists()
                || std::path::Path::new(WPA_CTRL_ANDROID).exists())
        {
            up = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }

    if up {
        info!("wpa: adopting stock wpa_supplicant, clearing any auto-connect");
        // Re-read the clean config — drops any network it already auto-connected to
        // and any that a later wpa_supplicant_setup.sh `reconfigure` would re-add.
        let _ = WpaClient.cli(&["reconfigure"]);
    } else {
        warn!("wpa: stock wpa_supplicant absent after 20s — starting our own (clean config)");
        let _ = ensure_running();
    }
}

/// Client for wpa_supplicant control interface.
/// Uses `wpa_cli` subprocess calls (reliable on this device).
pub struct WpaClient;

impl WpaClient {
    /// Use the already-running supplicant without startup retries.
    pub fn connect_now() -> Result<Self> {
        let client = Self;
        if client.status()?.wpa_state.is_empty() {
            bail!("invalid wpa_supplicant status");
        }
        Ok(client)
    }

    /// Create a new client, waiting for wpa_supplicant to become responsive.
    /// At cold boot, the control socket may take time to appear even after
    /// ensure_running() returns — retry for up to 10 seconds.
    pub fn connect() -> Result<Self> {
        let ctrl_path = format!("{}/{}", WPA_CTRL_DIR, WPA_CTRL_IFACE);
        let mut last_err = String::new();

        for attempt in 0..20 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(500));
            }

            // Check if control socket exists before calling wpa_cli.
            // Android init.rc places it at /dev/socket/wpa_wlan0.
            if !std::path::Path::new(&ctrl_path).exists()
                && !std::path::Path::new(WPA_CTRL_ANDROID).exists()
            {
                last_err = format!(
                    "control socket not found at {} or {}",
                    ctrl_path, WPA_CTRL_ANDROID
                );
                if attempt == 0 {
                    info!("wpa_cli: waiting for control socket...");
                }
                continue;
            }

            let output = match WpaClient.cli(&["status"]) {
                Ok(o) => o,
                Err(e) => {
                    last_err = format!("failed to run wpa_cli: {}", e);
                    continue;
                }
            };

            if output.lines().any(|line| line.starts_with("wpa_state=")) {
                if attempt > 0 {
                    info!("wpa_cli: connected after {}ms", attempt * 500);
                } else {
                    debug!("wpa_cli: connected");
                }
                return Ok(Self);
            }

            last_err = "invalid status response".into();
        }

        bail!("wpa_cli status failed after 10s: {}", last_err);
    }

    /// Run a wpa_cli command and return stdout.
    fn cli(&self, args: &[&str]) -> Result<String> {
        let mut cmd_args = vec!["-i", WPA_CTRL_IFACE, "-p", WPA_CTRL_DIR];
        cmd_args.extend_from_slice(args);

        let mut child = Command::new("wpa_cli")
            .args(&cmd_args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("wpa_cli failed to run")?;
        let mut pipe = child.stdout.take().context("missing wpa_cli output")?;
        let reader = std::thread::spawn(move || {
            let mut output = Vec::new();
            let _ = pipe.read_to_end(&mut output);
            output
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    bail!("wpa_cli command timed out");
                }
            }
        };
        let bytes = reader.join().unwrap_or_default();
        let stdout = String::from_utf8_lossy(&bytes).to_string();
        debug!(
            "wpa_cli {} -> {} bytes",
            args.first().unwrap_or(&""),
            stdout.len()
        );
        if !status.success() {
            bail!("wpa_cli command failed");
        }
        Ok(stdout)
    }

    /// Run a wpa_cli command and check it returns "OK".
    fn cli_ok(&self, args: &[&str]) -> Result<()> {
        let resp = self.cli(args)?;
        if !resp.lines().any(|line| line.trim() == "OK") {
            bail!("wpa_cli {} returned failure", args.first().unwrap_or(&""));
        }
        Ok(())
    }

    /// Query wpa_supplicant status.
    pub fn status(&self) -> Result<WpaStatus> {
        let resp = self.cli(&["status"])?;

        let mut wpa_state = String::new();
        let mut ssid = None;
        let mut ip_address = None;

        for line in resp.lines() {
            if let Some((key, val)) = line.split_once('=') {
                match key {
                    "wpa_state" => wpa_state = val.to_string(),
                    "ssid" => ssid = Some(val.to_string()),
                    "ip_address" => ip_address = Some(val.to_string()),
                    _ => {}
                }
            }
        }

        Ok(WpaStatus {
            wpa_state,
            ssid,
            ip_address,
        })
    }

    /// Trigger a WiFi scan. Returns immediately; use scan_results() after ~3s.
    pub fn scan(&self) -> Result<()> {
        let resp = self.cli(&["scan"])?;
        if !resp.contains("OK") && !resp.contains("FAIL-BUSY") {
            bail!("SCAN failed: {}", resp.trim());
        }
        Ok(())
    }

    /// Get scan results (call after scan + delay).
    pub fn scan_results(&self) -> Result<Vec<ScanResult>> {
        let resp = self.cli(&["scan_results"])?;
        let mut results = Vec::new();

        for line in resp.lines().skip(1) {
            // Format: bssid / frequency / signal level / flags / ssid
            let parts: Vec<&str> = line.splitn(5, '\t').collect();
            if parts.len() >= 5 {
                results.push(ScanResult {
                    bssid: parts[0].to_string(),
                    frequency: parts[1].parse().unwrap_or(0),
                    signal: parts[2].parse().unwrap_or(-100),
                    ssid: parts[4].to_string(),
                });
            }
        }

        Ok(results)
    }

    /// Add a network and connect to it. `freq_list` (if non-empty) restricts the
    /// frequencies the STA may associate on — used to keep the STA off DFS
    /// channels so the single-radio uAP can follow it onto a shared channel
    /// (see [`freq_to_ap_channel`]).
    pub fn connect_network(&self, ssid: &str, psk: &str, freq_list: &[u32]) -> Result<()> {
        // Remove all existing networks
        let list = self.cli(&["list_networks"])?;
        for line in list.lines().skip(1) {
            if let Some(id) = line.split('\t').next() {
                if let Err(e) = self.cli_ok(&["remove_network", id]) {
                    warn!("wpa: remove network {} failed: {}", id, e);
                }
            }
        }

        // Add new network
        let resp = self.cli(&["add_network"])?;
        let net_id = resp.trim();
        info!("wpa: added network id={}", net_id);

        // SET_NETWORK via wpa_cli uses positional args: set_network <id> <field> <value>
        self.cli_ok(&["set_network", net_id, "ssid", &hex_value(ssid)])
            .context("set_network ssid failed")?;

        if psk.is_empty() {
            self.cli_ok(&["set_network", net_id, "key_mgmt", "NONE"])
                .context("set_network key_mgmt NONE failed")?;
        } else {
            self.cli_ok(&["set_network", net_id, "psk", &psk_value(psk)])
                .context("set_network psk failed")?;
        }

        // Restrict association to specific frequencies (e.g. non-DFS channels) so
        // the single-radio uAP can coexist on the STA's channel. wpa_cli joins the
        // trailing args into the value: `set_network <id> freq_list 2412 5180`.
        if !freq_list.is_empty() {
            let freqs = freq_list
                .iter()
                .map(|f| f.to_string())
                .collect::<Vec<_>>()
                .join(" ");
            self.cli_ok(&["set_network", net_id, "freq_list", &freqs])
                .context("set_network freq_list failed")?;
        }

        self.cli_ok(&["enable_network", net_id])
            .context("enable_network failed")?;

        // Deliberately do NOT save_config: the network must NOT be persisted to
        // wpa_supplicant.conf, or a supplicant (re)start would auto-connect from
        // it behind our back and race our explicit management (the dual-instance
        // bug). Encore is the sole driver; creds persist in config.toml and the
        // network is re-added at runtime. take_ownership() keeps the conf clean.

        info!(
            "wpa: network {} configured and enabled (ssid={})",
            net_id, ssid
        );
        Ok(())
    }

    /// Check if connected (wpa_state == COMPLETED).
    pub fn is_connected(&self) -> Result<bool> {
        let status = self.status()?;
        Ok(status.wpa_state == "COMPLETED")
    }

    /// Get the frequency (MHz) of the connected network from wpa_supplicant status.
    /// Returns e.g. 2437 for 2.4GHz ch6, 5180 for 5GHz ch36.
    pub fn connected_frequency(&self) -> Option<u32> {
        let resp = self.cli(&["status"]).ok()?;
        for line in resp.lines() {
            if let Some((key, val)) = line.split_once('=') {
                if key == "freq" {
                    return val.parse().ok();
                }
            }
        }
        None
    }

    /// Force wpa_supplicant to re-evaluate BSS selection (after changing
    /// freq_list) — used to re-home the STA onto a non-DFS channel.
    pub fn reassociate(&self) -> Result<()> {
        self.cli_ok(&["reassociate"])
    }

    /// Set `freq_list` on the active (first-listed) network. `freqs` is a
    /// space-separated frequency list, e.g. "2412 5180".
    pub fn set_active_freq_list(&self, freqs: &str) -> Result<()> {
        let list = self.cli(&["list_networks"])?;
        if let Some(id) = list.lines().nth(1).and_then(|l| l.split('\t').next()) {
            self.cli_ok(&["set_network", id, "freq_list", freqs])?;
        }
        Ok(())
    }

    /// Add a temporary network while retaining the old selection for rollback.
    pub fn begin_temporary_network(&self, ssid: &str, password: &str) -> Result<NetworkSelection> {
        let list = self.cli(&["list_networks"])?;
        let previous = parse_network_list(&list);
        let response = self.cli(&["add_network"])?;
        let id = response
            .trim()
            .parse::<u32>()
            .context("add_network failed")?
            .to_string();
        let selection = NetworkSelection { id, previous };
        let configure = || -> Result<()> {
            self.cli_ok(&["set_network", &selection.id, "ssid", &hex_value(ssid)])?;
            if password.is_empty() {
                self.cli_ok(&["set_network", &selection.id, "key_mgmt", "NONE"])?;
            } else {
                self.cli_ok(&["set_network", &selection.id, "psk", &psk_value(password)])?;
            }
            self.cli_ok(&["select_network", &selection.id])
        };
        if let Err(e) = configure() {
            self.restore_selection(&selection);
            return Err(e);
        }
        Ok(selection)
    }

    pub fn restore_selection(&self, selection: &NetworkSelection) {
        let _ = self.cli_ok(&["remove_network", &selection.id]);
        if let Some((id, _, _)) = selection.previous.iter().find(|(_, _, current)| *current) {
            let _ = self.cli_ok(&["select_network", id]);
        }
        for (id, enabled, current) in &selection.previous {
            if *enabled && !*current {
                let _ = self.cli_ok(&["enable_network", id]);
            }
        }
        if selection.previous.iter().all(|(_, enabled, _)| !enabled) {
            let _ = self.cli_ok(&["disconnect"]);
        }
    }

    pub fn commit_selection(&self, selection: &NetworkSelection) {
        for (id, _, _) in &selection.previous {
            let _ = self.cli_ok(&["remove_network", id]);
        }
    }

    /// Listen for explicit supplicant authentication failure events.
    pub fn monitor_events(&self) -> Option<EventMonitor> {
        let mut child = Command::new("wpa_cli")
            .args(["-i", WPA_CTRL_IFACE, "-p", WPA_CTRL_DIR])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take()?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if is_wrong_password_event(&line) {
                    let _ = tx.send(());
                }
            }
        });
        Some(EventMonitor { child, rx })
    }
}

pub struct NetworkSelection {
    id: String,
    previous: Vec<(String, bool, bool)>,
}

pub struct EventMonitor {
    child: Child,
    rx: mpsc::Receiver<()>,
}

impl EventMonitor {
    pub fn wrong_password(&self) -> bool {
        self.rx.try_recv().is_ok()
    }
}

impl Drop for EventMonitor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn is_wrong_password_event(line: &str) -> bool {
    line.contains("WRONG_KEY") || line.contains("pre-shared key may be incorrect")
}

fn parse_network_list(list: &str) -> Vec<(String, bool, bool)> {
    list.lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<_> = line.split('\t').collect();
            if fields.len() < 4 || fields[0].parse::<u32>().is_err() {
                return None;
            }
            let current = fields[3].contains("[CURRENT]");
            Some((
                fields[0].to_string(),
                !fields[3].contains("[DISABLED]"),
                current,
            ))
        })
        .collect()
}

fn hex_value(value: &str) -> String {
    value
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn psk_value(password: &str) -> String {
    if password.len() == 64 && password.bytes().all(|c| c.is_ascii_hexdigit()) {
        password.to_string()
    } else {
        format!(
            "\"{}\"",
            password.replace('\\', "\\\\").replace('"', "\\\"")
        )
    }
}

/// 5 GHz DFS channels (US): UNII-2A (52-64, 5260-5320 MHz) and UNII-2C
/// (100-144, 5500-5720 MHz). The single-radio SD8887 uAP cannot beacon on these,
/// so the STA must avoid them whenever the AP needs to coexist.
pub fn is_dfs_freq(freq_mhz: u32) -> bool {
    (5260..=5320).contains(&freq_mhz) || (5500..=5720).contains(&freq_mhz)
}

/// Map a STA frequency to the EXACT AP channel for single-radio AP+STA
/// coexistence. The SD8887 runs the uAP and STA on one shared channel, so the
/// uAP must be on the STA's exact channel — not merely the same band.
/// Returns (hw_mode, channel) for hostapd config.
pub fn freq_to_ap_channel(freq_mhz: u32) -> (&'static str, u8) {
    if freq_mhz >= 5000 {
        ("a", ((freq_mhz - 5000) / 5) as u8)
    } else if freq_mhz == 2484 {
        ("g", 14)
    } else {
        ("g", (freq_mhz.saturating_sub(2407) / 5) as u8)
    }
}

/// Pick the frequencies (any band) the STA may associate on so the single-radio
/// uAP can coexist: the SSID's non-DFS BSSes, sorted/deduped. Empty if the SSID
/// is only reachable on DFS channels (then the AP cannot run co-channel).
pub fn non_dfs_freqs(results: &[ScanResult], ssid: &str) -> Vec<u32> {
    let mut freqs: Vec<u32> = results
        .iter()
        .filter(|r| r.ssid == ssid && !is_dfs_freq(r.frequency))
        .map(|r| r.frequency)
        .collect();
    freqs.sort_unstable();
    freqs.dedup();
    freqs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_selection_tracks_current_and_disabled_networks() {
        let list = "network id / ssid / bssid / flags\n0\thome\tany\t[CURRENT]\n1\tguest\tany\t[DISABLED]\n2\tother\tany\t\n";
        assert_eq!(
            parse_network_list(list),
            vec![
                ("0".into(), true, true),
                ("1".into(), false, false),
                ("2".into(), true, false),
            ]
        );
    }

    #[test]
    fn wpa_values_and_wrong_key_events() {
        assert_eq!(hex_value("a\"\\é"), "61225cc3a9");
        assert_eq!(psk_value("abc\"\\def"), "\"abc\\\"\\\\def\"");
        assert_eq!(psk_value(&"a".repeat(64)), "a".repeat(64));
        assert!(is_wrong_password_event(
            "CTRL-EVENT-SSID-TEMP-DISABLED reason=WRONG_KEY"
        ));
        assert!(!is_wrong_password_event("CTRL-EVENT-DISCONNECTED reason=3"));
    }

    #[test]
    fn dfs_freq_classification() {
        // non-DFS: 2.4 GHz, UNII-1 (36-48), UNII-3 (149-165)
        for f in [2412, 2437, 2472, 5180, 5240, 5745, 5825] {
            assert!(!is_dfs_freq(f), "{f} should be non-DFS");
        }
        // DFS: UNII-2A (52-64), UNII-2C (100-144)
        for f in [5260, 5320, 5500, 5660, 5720] {
            assert!(is_dfs_freq(f), "{f} should be DFS");
        }
    }

    #[test]
    fn ap_channel_matches_sta_exactly() {
        assert_eq!(freq_to_ap_channel(2412), ("g", 1));
        assert_eq!(freq_to_ap_channel(2437), ("g", 6));
        assert_eq!(freq_to_ap_channel(2462), ("g", 11));
        assert_eq!(freq_to_ap_channel(2484), ("g", 14));
        assert_eq!(freq_to_ap_channel(5180), ("a", 36));
        assert_eq!(freq_to_ap_channel(5200), ("a", 40));
        assert_eq!(freq_to_ap_channel(5745), ("a", 149));
    }

    #[test]
    fn non_dfs_selection() {
        let rs = vec![
            ScanResult {
                bssid: "a".into(),
                frequency: 2412,
                signal: -50,
                ssid: "N".into(),
            },
            ScanResult {
                bssid: "b".into(),
                frequency: 5500,
                signal: -57,
                ssid: "N".into(),
            }, // DFS
            ScanResult {
                bssid: "c".into(),
                frequency: 5745,
                signal: -70,
                ssid: "N".into(),
            },
            ScanResult {
                bssid: "d".into(),
                frequency: 2412,
                signal: -40,
                ssid: "Other".into(),
            },
        ];
        assert_eq!(non_dfs_freqs(&rs, "N"), vec![2412, 5745]);
        assert!(non_dfs_freqs(&rs, "DfsOnly").is_empty());
    }
}
