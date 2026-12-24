//! BLE provisioning service. Call [`start`] after Classic Bluetooth adapter setup,
//! retain the returned handle, and call `stop` during shutdown.

use super::{ble_scan, ble_transport};
use crate::ble_gate::BleGate;
use crate::network::{NetworkCmd, NetworkStateCache, WifiProvisionSuccess};
use encore_common::ble::{AttEvent, AttServer, Characteristic};
use encore_common::config::EncoreConfigFile;
use encore_common::protocol::NetworkState;
use serde::Deserialize;
use serde_json::{json, Value};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as std_mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

const CONFIG_PATH: &str = "/lsync/encore/config.toml";
// At the minimum ATT MTU a message must fit in at most 128 frames.
const MAX_JSON: usize = 2176;
const TICK: Duration = Duration::from_millis(100);
const RESULT_TIMEOUT: Duration = Duration::from_secs(45);

/// A running service. `stop` waits for the transport thread to terminate.
pub struct BleService {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl BleService {
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for BleService {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Start the single-client service on its own blocking thread.
///
/// The cache must be the same one populated by the network subsystem; unknown
/// or poisoned state never authorizes provisioning.
pub fn start(
    device_name: String,
    network_tx: mpsc::Sender<NetworkCmd>,
    network_state: NetworkStateCache,
    gate: Arc<BleGate>,
) -> io::Result<BleService> {
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let thread = thread::Builder::new()
        .name("ble-provision".into())
        .spawn(move || {
            let mut service = Service::new(device_name.clone(), network_tx, network_state, gate);
            if let Err(error) = ble_transport::run(&device_name, thread_stop, |fd, stop| {
                service.client(fd, stop);
            }) {
                tracing::warn!("BLE provisioning transport stopped: {error:#}");
            }
        })?;
    Ok(BleService {
        stop,
        thread: Some(thread),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProvisionRequest {
    v: u8,
    #[serde(default)]
    ssid: String,
    #[serde(default)]
    password: String,
    #[serde(default = "fallback")]
    mode: String,
    #[serde(default = "default_true")]
    connect_now: bool,
}

fn fallback() -> String {
    "fallback".into()
}
fn default_true() -> bool {
    true
}

fn valid_request(req: &ProvisionRequest) -> bool {
    req.v == 1
        && matches!(req.mode.as_str(), "primary" | "fallback")
        && !req.ssid.is_empty()
        && req.ssid.len() <= 32
        && !req.ssid.contains('\0')
        && (req.password.is_empty()
            || ((8..=63).contains(&req.password.len())
                && req.password.bytes().all(|b| (0x20..=0x7e).contains(&b)))
            || (req.password.len() == 64 && req.password.bytes().all(|b| b.is_ascii_hexdigit())))
}

struct Pending {
    reply: std_mpsc::Receiver<Result<WifiProvisionSuccess, &'static str>>,
    ssid: String,
    mode: String,
    connect_now: bool,
}

struct Authorization {
    request: ProvisionRequest,
    deadline: Instant,
    reply: std_mpsc::Receiver<Option<bool>>,
}

struct Service {
    device_name: String,
    network_tx: mpsc::Sender<NetworkCmd>,
    network_state: NetworkStateCache,
    gate: Arc<BleGate>,
    scan: Value,
    scan_rx: Option<std_mpsc::Receiver<anyhow::Result<Vec<ble_scan::ScanNetwork>>>>,
    result: Value,
    pending: Option<Pending>,
    authorization: Option<Authorization>,
    wpa_snapshot: Option<(bool, Instant)>,
    wpa_rx: Option<std_mpsc::Receiver<Option<bool>>>,
    wpa_next: Instant,
    next_id: u8,
}

impl Service {
    fn new(
        device_name: String,
        network_tx: mpsc::Sender<NetworkCmd>,
        network_state: NetworkStateCache,
        gate: Arc<BleGate>,
    ) -> Self {
        Self {
            device_name,
            network_tx,
            network_state,
            gate,
            scan: json!({"v":1,"scanning":false,"networks":[]}),
            scan_rx: None,
            result: json!({"v":1,"status":"idle"}),
            pending: None,
            authorization: None,
            wpa_snapshot: None,
            wpa_rx: None,
            wpa_next: Instant::now(),
            next_id: 0,
        }
    }

    fn status(&self) -> Value {
        let state = self
            .network_state
            .lock()
            .ok()
            .and_then(|state| state.clone());
        let (connected, ssid, ip, reason) = match state {
            Some(
                NetworkState::Connected { ssid, ip, .. }
                | NetworkState::ConnectedWithAp { ssid, ip, .. },
            ) => (true, Some(ssid), Some(ip), self.gate.reason(true, false)),
            Some(NetworkState::ApMode { .. }) => (false, None, None, self.recovery_reason(true)),
            Some(NetworkState::Disconnected) => (false, None, None, self.recovery_reason(false)),
            Some(NetworkState::Connecting { .. }) => (false, None, None, "locked"),
            None => (false, None, None, "locked"),
        };
        let config = EncoreConfigFile::load(Path::new(CONFIG_PATH)).ok();
        json!({
            "v":1, "device_name":bounded_text(&self.device_name), "wifi_connected":connected,
            "wifi_ssid":ssid.as_deref().map(bounded_text), "ip":ip.as_deref().map(bounded_text),
            "vpn_enabled":config.as_ref().is_some_and(|c| c.vpn.enabled),
            "vpn_address":config.and_then(|c| c.vpn.address).as_deref().map(bounded_text),
            "vpn_connected":crate::vpn::is_connected(),
            "provisioning_allowed":reason != "locked",
            "gate_reason":reason,
        })
    }

    fn recovery_reason(&self, ap: bool) -> &'static str {
        let explicit = self.gate.reason(true, false);
        if explicit != "locked" {
            return explicit;
        }
        if self
            .wpa_snapshot
            .is_some_and(|(disconnected, at)| disconnected && at.elapsed() < Duration::from_secs(2))
        {
            self.gate.reason(false, ap)
        } else {
            "locked"
        }
    }

    fn start_scan(&mut self) {
        if self.scan_rx.is_some() {
            return;
        }
        let (tx, rx) = std_mpsc::sync_channel(1);
        if thread::Builder::new()
            .name("ble-wifi-scan".into())
            .spawn(move || {
                let _ = tx.send(ble_scan::scan());
            })
            .is_ok()
        {
            self.scan_rx = Some(rx);
            self.scan["scanning"] = json!(true);
        }
    }

    fn provision(&mut self, payload: &[u8]) {
        if !self.status()["provisioning_allowed"]
            .as_bool()
            .unwrap_or(false)
        {
            self.result = json!({"v":1,"status":"failed","error":"locked"});
            return;
        }
        if self.pending.is_some() || self.authorization.is_some() {
            self.result = json!({"v":1,"status":"failed","error":"busy"});
            return;
        }
        let Ok(request) = serde_json::from_slice::<ProvisionRequest>(payload) else {
            self.result = json!({"v":1,"status":"failed","error":"bad_request"});
            return;
        };
        if !valid_request(&request) {
            self.result =
                json!({"v":1,"status":"failed","error":"bad_request","ssid":request.ssid});
            return;
        }
        let deadline = Instant::now() + RESULT_TIMEOUT;
        if self.gate.reason(true, false) == "locked" {
            if let Some(reply) = wpa_check() {
                self.authorization = Some(Authorization {
                    request,
                    deadline,
                    reply,
                });
            } else {
                self.result = json!({"v":1,"status":"failed","error":"busy"});
            }
            return;
        }
        self.dispatch(request, deadline);
    }

    fn dispatch(&mut self, request: ProvisionRequest, deadline: Instant) {
        let (tx, mut rx) = oneshot::channel();
        let mode = request.mode;
        let ssid = request.ssid.clone();
        let connect_now = request.connect_now;
        let command = NetworkCmd::ProvisionWifi {
            ssid: request.ssid,
            password: request.password,
            primary: mode == "primary",
            connect_now: request.connect_now,
            reply: tx,
            deadline,
        };
        let (result_tx, result_rx) = std_mpsc::sync_channel(1);
        let gate = self.gate.clone();
        if thread::Builder::new()
            .name("ble-wifi-result".into())
            .spawn(move || {
                let result = loop {
                    match rx.try_recv() {
                        Ok(result) => break result,
                        Err(oneshot::error::TryRecvError::Closed) => break Err("timeout"),
                        Err(oneshot::error::TryRecvError::Empty)
                            if Instant::now() >= deadline + Duration::from_secs(10) =>
                        {
                            break Err("timeout")
                        }
                        Err(oneshot::error::TryRecvError::Empty) => thread::sleep(TICK),
                    }
                };
                if result.is_ok() {
                    gate.close();
                }
                let _ = result_tx.send(result);
            })
            .is_err()
        {
            self.result = json!({"v":1,"status":"failed","error":"busy","ssid":ssid});
            return;
        }
        if self.network_tx.try_send(command).is_err() {
            self.result = json!({"v":1,"status":"failed","error":"busy","ssid":ssid});
            return;
        }
        self.result = json!({"v":1,"status":"connecting","ssid":ssid,"ip":null});
        self.pending = Some(Pending {
            reply: result_rx,
            ssid,
            mode,
            connect_now,
        });
    }

    fn poll_workers(&mut self) -> (bool, bool) {
        if let Some(rx) = &self.wpa_rx {
            match rx.try_recv() {
                Ok(state) => {
                    self.wpa_snapshot = state.map(|value| (value, Instant::now()));
                    self.wpa_rx = None;
                }
                Err(std_mpsc::TryRecvError::Disconnected) => {
                    self.wpa_snapshot = None;
                    self.wpa_rx = None;
                }
                Err(std_mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.wpa_rx.is_none() && Instant::now() >= self.wpa_next {
            self.wpa_next = Instant::now() + Duration::from_secs(1);
            self.wpa_rx = wpa_check();
        }
        let mut scan_done = false;
        if let Some(rx) = &self.scan_rx {
            match rx.try_recv() {
                Ok(Ok(mut networks)) => {
                    self.scan = scan_json(&mut networks);
                    scan_done = true;
                    self.scan_rx = None;
                }
                Ok(Err(_)) | Err(std_mpsc::TryRecvError::Disconnected) => {
                    self.scan["scanning"] = json!(false);
                    scan_done = true;
                    self.scan_rx = None;
                }
                Err(std_mpsc::TryRecvError::Empty) => {}
            }
        }
        let mut provision_done = false;
        if let Some(auth) = &self.authorization {
            match auth.reply.try_recv() {
                Ok(disconnected) => {
                    self.wpa_snapshot = disconnected.map(|value| (value, Instant::now()));
                    let auth = self.authorization.take().unwrap();
                    if disconnected == Some(true)
                        && self.status()["provisioning_allowed"].as_bool() == Some(true)
                        && Instant::now() < auth.deadline
                    {
                        self.dispatch(auth.request, auth.deadline);
                    } else {
                        self.result = json!({"v":1,"status":"failed","error":"locked","ssid":auth.request.ssid});
                    }
                    provision_done = true;
                }
                Err(std_mpsc::TryRecvError::Disconnected) => {
                    self.authorization = None;
                    self.wpa_snapshot = None;
                    self.result = json!({"v":1,"status":"failed","error":"locked"});
                    provision_done = true;
                }
                Err(std_mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(pending) = &mut self.pending {
            let result = match pending.reply.try_recv() {
                Ok(result) => Some(result),
                Err(std_mpsc::TryRecvError::Disconnected) => Some(Err("timeout")),
                Err(std_mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.result = match result {
                    Ok(success) if !pending.connect_now || success.ip.is_some() => {
                        let status = if pending.connect_now {
                            "connected"
                        } else {
                            "saved"
                        };
                        json!({"v":1,"status":status,"ssid":success.ssid,"ip":success.ip,
                            "mode":pending.mode,"vpn_connected":crate::vpn::is_connected()})
                    }
                    Ok(_) => json!({"v":1,"status":"failed","error":"timeout","ssid":pending.ssid}),
                    Err(code) => {
                        let code = match code {
                            "bad_request" | "wrong_password" | "not_found" | "timeout" | "busy"
                            | "save_failed" => code,
                            _ => "timeout",
                        };
                        json!({"v":1,"status":"failed","error":code,"ssid":pending.ssid})
                    }
                };
                provision_done = true;
                self.pending = None;
            }
        }
        (scan_done, provision_done)
    }

    fn client(&mut self, fd: OwnedFd, stop: &AtomicBool) {
        let mut att = AttServer::new();
        let mut status = self.status();
        let _ = set_value(&mut att, Characteristic::Status, &status);
        let _ = set_value(&mut att, Characteristic::WifiScan, &self.scan);
        let _ = set_value(&mut att, Characteristic::ProvisionResult, &self.result);
        let mut status_at = Instant::now() + Duration::from_secs(1);
        let mut last_rx = Instant::now();
        let mut packet = [0u8; 517];
        while !stop.load(Ordering::Relaxed) {
            // A half-open ATT client after a Classic/BLE drop would otherwise
            // hold the single listener and wedge provisioning.
            if last_rx.elapsed() >= Duration::from_secs(180) {
                tracing::info!("BLE: ATT client idle timeout");
                break;
            }
            let (scan_done, result_done) = self.poll_workers();
            if scan_done
                && !publish(
                    &fd,
                    &mut att,
                    Characteristic::WifiScan,
                    &mut self.next_id,
                    &self.scan,
                    stop,
                )
            {
                break;
            }
            if result_done
                && !publish(
                    &fd,
                    &mut att,
                    Characteristic::ProvisionResult,
                    &mut self.next_id,
                    &self.result,
                    stop,
                )
            {
                break;
            }
            if Instant::now() >= status_at {
                status_at = Instant::now() + Duration::from_secs(1);
                let next = self.status();
                if next != status {
                    status = next;
                    if !publish(
                        &fd,
                        &mut att,
                        Characteristic::Status,
                        &mut self.next_id,
                        &status,
                        stop,
                    ) {
                        break;
                    }
                }
            }
            let mut pollfd = libc::pollfd {
                fd: fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut pollfd, 1, TICK.as_millis() as i32) };
            if ready < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if pollfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                break;
            }
            if pollfd.revents & libc::POLLIN == 0 {
                continue;
            }
            let len = unsafe {
                libc::recv(
                    fd.as_raw_fd(),
                    packet.as_mut_ptr().cast(),
                    packet.len(),
                    libc::MSG_TRUNC | libc::MSG_DONTWAIT,
                )
            };
            if len <= 0 || len as usize > packet.len() {
                break;
            }
            last_rx = Instant::now();
            if let Some(response) = att.handle_pdu(&packet[..len as usize]) {
                if !send_packet(&fd, &response, stop) {
                    break;
                }
            }
            for event in att.take_events() {
                if let AttEvent::Write {
                    characteristic,
                    payload,
                    ..
                } = event
                {
                    match characteristic {
                        Characteristic::WifiScan => {
                            if serde_json::from_slice::<Value>(&payload)
                                .ok()
                                .and_then(|v| v.get("scan").and_then(Value::as_bool))
                                != Some(true)
                            {
                                continue;
                            }
                            self.start_scan();
                            if !publish(
                                &fd,
                                &mut att,
                                Characteristic::WifiScan,
                                &mut self.next_id,
                                &self.scan,
                                stop,
                            ) {
                                return;
                            }
                        }
                        Characteristic::WifiProvision => {
                            self.provision(&payload);
                            if !publish(
                                &fd,
                                &mut att,
                                Characteristic::ProvisionResult,
                                &mut self.next_id,
                                &self.result,
                                stop,
                            ) {
                                return;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

fn wpa_check() -> Option<std_mpsc::Receiver<Option<bool>>> {
    let (tx, rx) = std_mpsc::sync_channel(1);
    thread::Builder::new()
        .name("ble-wifi-status".into())
        .spawn(move || {
            let value =
                crate::network::wpa::WpaClient
                    .status()
                    .ok()
                    .and_then(|status| match status.wpa_state.as_str() {
                        "DISCONNECTED" | "INACTIVE" | "INTERFACE_DISABLED" => Some(true),
                        "COMPLETED" => Some(false),
                        _ => None,
                    });
            let _ = tx.send(value);
        })
        .ok()?;
    Some(rx)
}

fn bounded_text(text: &str) -> &str {
    let mut end = text.len().min(128);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn scan_json(networks: &mut Vec<ble_scan::ScanNetwork>) -> Value {
    loop {
        let value = json!({"v":1,"scanning":false,"networks":networks});
        if serde_json::to_vec(&value).is_ok_and(|v| v.len() <= MAX_JSON) {
            return value;
        }
        if networks.pop().is_none() {
            return json!({"v":1,"scanning":false,"networks":[]});
        }
    }
}

fn set_value(
    att: &mut AttServer,
    characteristic: Characteristic,
    value: &Value,
) -> Option<Vec<u8>> {
    let bytes = serde_json::to_vec(value).ok()?;
    if bytes.len() > MAX_JSON {
        return None;
    }
    att.set_read_value(characteristic, &bytes).ok()?;
    Some(bytes)
}

fn publish(
    fd: &OwnedFd,
    att: &mut AttServer,
    characteristic: Characteristic,
    next_id: &mut u8,
    value: &Value,
    stop: &AtomicBool,
) -> bool {
    let Some(bytes) = set_value(att, characteristic, value) else {
        return true;
    };
    if att.notifications_enabled(characteristic) {
        let id = *next_id;
        *next_id = next_id.wrapping_add(1);
        let Ok(packets) = att.notify(characteristic, id, &bytes) else {
            return true;
        };
        for packet in packets {
            if !send_packet(fd, &packet, stop) {
                return false;
            }
        }
    }
    true
}

fn send_packet(fd: &OwnedFd, bytes: &[u8], stop: &AtomicBool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
        let sent = unsafe {
            libc::send(
                fd.as_raw_fd(),
                bytes.as_ptr().cast(),
                bytes.len(),
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            )
        };
        if sent >= 0 {
            return sent as usize == bytes.len();
        }
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        if error.kind() != io::ErrorKind::WouldBlock {
            return false;
        }
        let mut pollfd = libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        if unsafe { libc::poll(&mut pollfd, 1, TICK.as_millis() as i32) } < 0
            && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted
        {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn service(state: Option<NetworkState>) -> (Service, mpsc::Receiver<NetworkCmd>, Arc<BleGate>) {
        let (tx, rx) = mpsc::channel(4);
        let gate = Arc::new(BleGate::default());
        (
            Service::new(
                "Encore".into(),
                tx,
                Arc::new(Mutex::new(state)),
                gate.clone(),
            ),
            rx,
            gate,
        )
    }

    #[test]
    fn unknown_state_is_locked_and_requests_are_validated() {
        let (mut service, mut rx, gate) = service(None);
        gate.open_button();
        assert_eq!(service.status()["gate_reason"], "locked");
        service.provision(br#"{"v":1,"ssid":"test"}"#);
        assert_eq!(service.result["error"], "locked");
        assert!(rx.try_recv().is_err());
        *service.network_state.lock().unwrap() = Some(NetworkState::Disconnected);
        service.provision(br#"{"v":1,"ssid":"test","password":"short"}"#);
        assert_eq!(service.result["error"], "bad_request");
        service.provision(br#"{"v":2,"ssid":"test"}"#);
        assert_eq!(service.result["error"], "bad_request");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn accepted_provision_reports_result_without_exposing_password() {
        let (mut service, mut rx, gate) = service(Some(NetworkState::Disconnected));
        gate.open_button();
        service.provision(br#"{"v":1,"ssid":"home","password":"secret123"}"#);
        assert_eq!(service.result["status"], "connecting");
        let NetworkCmd::ProvisionWifi {
            ssid,
            password,
            primary,
            connect_now,
            reply,
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!("unexpected command")
        };
        assert_eq!(
            (ssid.as_str(), password.as_str(), primary, connect_now),
            ("home", "secret123", false, true)
        );
        reply
            .send(Ok(WifiProvisionSuccess {
                ssid,
                ip: Some("192.0.2.1".into()),
            }))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !service.poll_workers().1 {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(service.result["status"], "connected");
        assert_eq!(service.result["mode"], "fallback");
        assert!(!service.result.to_string().contains("secret123"));
        assert_eq!(gate.reason(true, false), "locked");
    }

    #[test]
    fn scan_payload_is_valid_json_and_fits_minimum_mtu() {
        let mut networks = (0..20)
            .map(|i| ble_scan::ScanNetwork {
                ssid: format!("{}-{i}", "x".repeat(200)),
                rssi: -30,
                security: "wpa2".into(),
                saved: None,
            })
            .collect();
        let value = scan_json(&mut networks);
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(bytes.len() <= MAX_JSON);
        assert!(!value["networks"].as_array().unwrap().is_empty());
        assert_eq!(value["scanning"], false);
        assert!(encore_common::ble::encode_message(1, &bytes, 20).is_ok());
    }
}
