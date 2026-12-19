//! Blocking Wi-Fi scan helpers. Run `scan` on a background thread.

use anyhow::{bail, Context, Result};
use encore_common::config::{EncoreConfigFile, NetworkConfig};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const CONFIG_PATH: &str = "/lsync/encore/config.toml";
const MAX_NETWORKS: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScanNetwork {
    pub ssid: String,
    pub rssi: i32,
    /// One of `open`, `wpa2`, `wpa3`, `wep`, or `other`.
    pub security: String,
    /// `primary`, `fallback`, or `None` when the SSID is not saved.
    pub saved: Option<&'static str>,
}

/// Normalize tab-separated `wpa_cli scan_results` output without I/O.
///
/// The strongest BSS supplies the RSSI and security flags for each SSID.
/// Results are ordered by descending RSSI and then by SSID.
pub fn normalize(raw: &str, config: &NetworkConfig) -> Vec<ScanNetwork> {
    let mut by_ssid: HashMap<&str, ScanNetwork> = HashMap::new();
    for line in raw.lines() {
        let mut fields = line.splitn(5, '\t');
        let (Some(_bssid), Some(_frequency), Some(signal), Some(flags), Some(ssid)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        if ssid.is_empty()
            || ssid.chars().all(|c| c == '\0')
            || ssid.replace("\\x00", "").is_empty()
        {
            continue;
        }
        let Ok(rssi) = signal.parse::<i32>() else {
            continue;
        };
        let saved = if config.wifi_ssid.as_deref() == Some(ssid) {
            Some("primary")
        } else if config.fallback_networks.iter().any(|n| n.ssid == ssid) {
            Some("fallback")
        } else {
            None
        };
        let network = ScanNetwork {
            ssid: ssid.to_owned(),
            rssi,
            security: security(flags).to_owned(),
            saved,
        };
        match by_ssid.entry(ssid) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(network);
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                if rssi > entry.get().rssi {
                    entry.insert(network);
                }
            }
        }
    }

    let mut networks: Vec<_> = by_ssid.into_values().collect();
    networks.sort_by(|a, b| b.rssi.cmp(&a.rssi).then_with(|| a.ssid.cmp(&b.ssid)));
    networks.truncate(MAX_NETWORKS);
    networks
}

fn security(flags: &str) -> &'static str {
    let flags = flags.to_ascii_uppercase();
    if flags.contains("SAE") || flags.contains("SUITE-B-192") {
        "wpa3"
    } else if flags.contains("OWE") {
        "other"
    } else if flags.contains("WPA2-") || flags.contains("RSN-") {
        "wpa2"
    } else if flags.contains("WEP") {
        "wep"
    } else if flags.contains("WPA") || flags.contains("PRIVACY") {
        "other"
    } else if flags.is_empty()
        || flags
            .split('[')
            .filter(|flag| !flag.is_empty())
            .all(|flag| matches!(flag, "ESS]" | "IBSS]" | "WPS]" | "P2P]"))
    {
        "open"
    } else {
        "other"
    }
}

/// Start a scan and poll for up to six seconds. This function blocks.
pub fn scan() -> Result<Vec<ScanNetwork>> {
    let config = EncoreConfigFile::load(Path::new(CONFIG_PATH))
        .map_err(|_| anyhow::anyhow!("failed to load Wi-Fi configuration"))?;
    crate::network::wpa::ensure_running().context("failed to start wpa_supplicant")?;
    crate::network::wpa::WpaClient
        .scan()
        .context("failed to start Wi-Fi scan")?;

    for _ in 0..12 {
        std::thread::sleep(Duration::from_millis(500));
        let output = Command::new("wpa_cli")
            .args(["-i", "wlan0", "-p", "/data/wifi", "scan_results"])
            .output()
            .context("failed to run wpa_cli scan_results")?;
        if !output.status.success() {
            bail!("wpa_cli scan_results failed");
        }
        let raw = String::from_utf8_lossy(&output.stdout);
        if !raw
            .lines()
            .any(|line| line.starts_with("bssid / frequency"))
        {
            bail!("wpa_cli scan_results failed");
        }
        let networks = normalize(&raw, &config.network);
        if !networks.is_empty() {
            return Ok(networks);
        }
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use encore_common::config::WifiNetwork;

    #[test]
    fn normalizes_strongest_and_saved_without_passwords() {
        let config = NetworkConfig {
            wifi_ssid: Some("home".into()),
            wifi_password: Some("primary-secret".into()),
            fallback_networks: vec![
                WifiNetwork {
                    ssid: "home".into(),
                    password: Some("duplicate-secret".into()),
                },
                WifiNetwork {
                    ssid: "hotspot".into(),
                    password: Some("fallback-secret".into()),
                },
            ],
            ..Default::default()
        };
        let raw = concat!(
            "bssid / frequency / signal level / flags / ssid\n",
            "a\t2412\t-80\t[WEP]\thome\n",
            "b\t5180\t-30\t[WPA2-PSK-CCMP][ESS]\thome\n",
            "c\t2412\t-40\t[ESS]\thotspot\n",
            "d\t2412\t-50\t[ESS]\tother\n",
            "e\t2412\t-10\t[ESS]\t\n",
            "f\t2412\t-10\t[ESS]\t\0\0\n",
            "h\t2412\t-10\t[ESS]\t\\x00\\x00\n",
            "g\t2412\tbad\t[ESS]\tinvalid\n",
            "malformed\n",
        );
        let networks = normalize(raw, &config);
        assert_eq!(
            networks,
            vec![
                ScanNetwork {
                    ssid: "home".into(),
                    rssi: -30,
                    security: "wpa2".into(),
                    saved: Some("primary")
                },
                ScanNetwork {
                    ssid: "hotspot".into(),
                    rssi: -40,
                    security: "open".into(),
                    saved: Some("fallback")
                },
                ScanNetwork {
                    ssid: "other".into(),
                    rssi: -50,
                    security: "open".into(),
                    saved: None
                },
            ]
        );
        let json = serde_json::to_string(&networks).unwrap();
        assert!(!json.contains("secret"));
        assert!(json.contains("\"saved\":null"));
    }

    #[test]
    fn classifies_security_flags() {
        for (flags, expected) in [
            ("[ESS]", "open"),
            ("[WEP][ESS]", "wep"),
            ("[WPA2-PSK-CCMP][ESS]", "wpa2"),
            ("[RSN-EAP-CCMP][ESS]", "wpa2"),
            ("[WPA2-PSK+SAE-CCMP][ESS]", "wpa3"),
            ("[RSN-SAE-CCMP][ESS]", "wpa3"),
            ("[RSN-OWE-CCMP][ESS]", "other"),
            ("[WPA-PSK-TKIP][ESS]", "other"),
            ("[UNKNOWN][ESS]", "other"),
        ] {
            assert_eq!(security(flags), expected, "{flags}");
        }
    }

    #[test]
    fn caps_after_dedup_and_sorts_ties() {
        let mut raw = String::new();
        for n in (0..25).rev() {
            raw.push_str(&format!("b\t2412\t{}\t[ESS]\tnet{n:02}\n", -n));
        }
        raw.push_str("b\t2412\t-100\t[ESS]\tnet00\n");
        raw.push_str("b\t2412\t-1\t[ESS]\ta-tie\n");
        let networks = normalize(&raw, &NetworkConfig::default());
        assert_eq!(networks.len(), 20);
        assert_eq!(networks[0].ssid, "net00");
        assert_eq!(networks[1].ssid, "a-tie");
        assert_eq!(networks[2].ssid, "net01");
        assert_eq!(networks[19].ssid, "net18");
    }
}
