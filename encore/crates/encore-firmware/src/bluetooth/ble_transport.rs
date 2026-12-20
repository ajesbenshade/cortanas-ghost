//! Standalone, blocking LE transport for hci0. The caller owns the thread and
//! the ATT protocol; the client handler must observe `stop` while it runs.

use anyhow::{bail, Context, Result};
use std::io;
use std::mem::size_of;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const AF_BLUETOOTH: i32 = 31;
const BTPROTO_L2CAP: i32 = 0;
const BTPROTO_HCI: i32 = 1;
const HCI_CHANNEL_RAW: u16 = 0;
const HCI_CHANNEL_CONTROL: u16 = 3;
const SOL_HCI: i32 = 0;
const HCI_FILTER: i32 = 2;
const HCI_DEV_NONE: u16 = 0xffff;
const HCI_INDEX: u16 = 0;
const SET_LE: u16 = 0x000d;
const LE_SET_ADV_PARAMETERS: u16 = 0x2006;
const LE_SET_ADV_DATA: u16 = 0x2008;
const LE_SET_SCAN_RESPONSE: u16 = 0x2009;
const LE_SET_ADV_ENABLE: u16 = 0x200a;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
const STOP_POLL_MS: i32 = 200;
const ADV_REFRESH_INTERVAL: Duration = Duration::from_secs(10);
const HCI_STATUS_COMMAND_DISALLOWED: u8 = 0x0c;

/// Service UUID advertised on air, in ATT/HCI little-endian byte order:
/// c047a4a0-0001-4c7a-9b1e-5e6d7c8f9a01.
pub const SERVICE_UUID_LE: [u8; 16] = [
    0x01, 0x9a, 0x8f, 0x7c, 0x6d, 0x5e, 0x1e, 0x9b, 0x7a, 0x4c, 0x01, 0x00, 0xa0, 0xa4, 0x47, 0xc0,
];

#[repr(C)]
struct SockaddrHci {
    family: u16,
    dev: u16,
    channel: u16,
}

#[repr(C)]
struct SockaddrL2 {
    family: u16,
    psm: u16,
    address: [u8; 6],
    cid: u16,
    address_type: u8,
}

#[repr(C)]
struct HciFilter {
    type_mask: u32,
    event_mask: [u32; 2],
    opcode: u16,
}

fn socket(protocol: i32, kind: i32) -> Result<OwnedFd> {
    let fd = unsafe {
        libc::socket(
            AF_BLUETOOTH,
            kind | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            protocol,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error()).context("Bluetooth socket");
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn bind<T>(fd: RawFd, address: &T) -> Result<()> {
    let rc = unsafe {
        libc::bind(
            fd,
            address as *const T as *const libc::sockaddr,
            size_of::<T>() as libc::socklen_t,
        )
    };
    if rc < 0 {
        return Err(io::Error::last_os_error()).context("Bluetooth bind");
    }
    Ok(())
}

// Nonblocking sockets and a fixed deadline ensure unrelated events cannot
// extend a command timeout indefinitely.
fn wait(fd: RawFd, events: i16, deadline: Instant, stop: Option<&AtomicBool>) -> Result<()> {
    loop {
        if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "BLE transport stopped").into());
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(
                io::Error::new(io::ErrorKind::TimedOut, "Bluetooth operation timed out").into(),
            );
        }
        let timeout = left.as_millis().max(1).min(STOP_POLL_MS as u128) as i32;
        let mut pollfd = libc::pollfd {
            fd,
            events,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pollfd, 1, timeout) };
        if rc < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err).context("Bluetooth poll");
        }
        if pollfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            bail!("Bluetooth socket poll error: {:#x}", pollfd.revents);
        }
        if pollfd.revents & events != 0 {
            return Ok(());
        }
    }
}

fn send_packet(
    fd: RawFd,
    packet: &[u8],
    deadline: Instant,
    stop: Option<&AtomicBool>,
) -> Result<()> {
    loop {
        wait(fd, libc::POLLOUT, deadline, stop)?;
        let n = unsafe { libc::send(fd, packet.as_ptr().cast(), packet.len(), 0) };
        if n >= 0 {
            if n as usize != packet.len() {
                bail!("short Bluetooth packet write");
            }
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if matches!(
            err.kind(),
            io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
        ) {
            continue;
        }
        return Err(err).context("Bluetooth packet write");
    }
}

fn receive_packet(
    fd: RawFd,
    buf: &mut [u8],
    deadline: Instant,
    stop: Option<&AtomicBool>,
) -> Result<usize> {
    loop {
        wait(fd, libc::POLLIN, deadline, stop)?;
        let n = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
        if n > 0 {
            return Ok(n as usize);
        }
        if n == 0 {
            bail!("Bluetooth socket closed");
        }
        let err = io::Error::last_os_error();
        if matches!(
            err.kind(),
            io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
        ) {
            continue;
        }
        return Err(err).context("Bluetooth packet read");
    }
}

fn mgmt_response(packet: &[u8]) -> Option<u8> {
    if packet.len() < 9
        || u16::from_le_bytes([packet[2], packet[3]]) != HCI_INDEX
        || u16::from_le_bytes([packet[4], packet[5]]) < 3
        || packet.len() < 6 + u16::from_le_bytes([packet[4], packet[5]]) as usize
    {
        return None;
    }
    let event = u16::from_le_bytes([packet[0], packet[1]]);
    // Both management event formats carry opcode first, then status.
    if (event == 1 || event == 2) && u16::from_le_bytes([packet[6], packet[7]]) == SET_LE {
        Some(packet[8])
    } else {
        None
    }
}

fn enable_le(stop: &AtomicBool) -> Result<()> {
    let fd = socket(BTPROTO_HCI, libc::SOCK_RAW)?;
    bind(
        fd.as_raw_fd(),
        &SockaddrHci {
            family: AF_BLUETOOTH as u16,
            dev: HCI_DEV_NONE,
            channel: HCI_CHANNEL_CONTROL,
        },
    )?;
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    let packet = [0x0d, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01];
    send_packet(fd.as_raw_fd(), &packet, deadline, Some(stop))?;
    let mut buf = [0u8; 1024];
    loop {
        let n = receive_packet(fd.as_raw_fd(), &mut buf, deadline, Some(stop))?;
        if let Some(status) = mgmt_response(&buf[..n]) {
            if status != 0 {
                bail!("management SET_LE failed with status {status:#04x}");
            }
            // SET_LE completes with Command Complete; a successful Command
            // Status only confirms that processing has begun.
            if buf[0] == 1 && buf[1] == 0 {
                return Ok(());
            }
        }
    }
}

fn hci_socket() -> Result<OwnedFd> {
    let fd = socket(BTPROTO_HCI, libc::SOCK_RAW)?;
    bind(
        fd.as_raw_fd(),
        &SockaddrHci {
            family: AF_BLUETOOTH as u16,
            dev: HCI_INDEX,
            channel: HCI_CHANNEL_RAW,
        },
    )?;
    let filter = HciFilter {
        type_mask: 1 << 4, // HCI_EVENT_PKT
        event_mask: [(1 << 14) | (1 << 15), 0],
        opcode: 0,
    };
    let rc = unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            SOL_HCI,
            HCI_FILTER,
            &filter as *const HciFilter as *const libc::c_void,
            size_of::<HciFilter>() as libc::socklen_t,
        )
    };
    if rc < 0 {
        return Err(io::Error::last_os_error()).context("install HCI filter");
    }
    Ok(fd)
}

fn hci_response(packet: &[u8], opcode: u16) -> Option<(u8, bool)> {
    if packet.len() < 3 || packet[0] != 4 || packet.len() < 3 + packet[2] as usize {
        return None;
    }
    match packet[1] {
        0x0e if packet[2] >= 4 && u16::from_le_bytes([packet[4], packet[5]]) == opcode => {
            Some((packet[6], true))
        }
        0x0f if packet[2] >= 4 && u16::from_le_bytes([packet[5], packet[6]]) == opcode => {
            Some((packet[3], false))
        }
        _ => None,
    }
}

// Drop packets already queued on the raw HCI socket (e.g. late responses to a
// command that timed out) so they cannot be mistaken for this command's reply.
fn drain_stale(fd: RawFd) {
    let mut buf = [0u8; 260];
    loop {
        let n = unsafe {
            libc::recv(
                fd,
                buf.as_mut_ptr().cast(),
                buf.len(),
                libc::MSG_DONTWAIT,
            )
        };
        if n > 0 {
            continue;
        }
        if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return;
    }
}

/// Send an HCI command and return the controller's completion status.
fn hci_command_status(
    fd: RawFd,
    opcode: u16,
    params: &[u8],
    stop: Option<&AtomicBool>,
) -> Result<u8> {
    let len = u8::try_from(params.len()).context("HCI parameters too long")?;
    let mut packet = vec![1, opcode as u8, (opcode >> 8) as u8, len];
    packet.extend_from_slice(params);
    drain_stale(fd);
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    send_packet(fd, &packet, deadline, stop)?;
    let mut buf = [0u8; 260];
    loop {
        let n = receive_packet(fd, &mut buf, deadline, stop)?;
        if let Some((status, complete)) = hci_response(&buf[..n], opcode) {
            if status != 0 || complete {
                return Ok(status);
            }
        }
    }
}

fn hci_command(fd: RawFd, opcode: u16, params: &[u8], stop: Option<&AtomicBool>) -> Result<()> {
    let status = hci_command_status(fd, opcode, params, stop)?;
    if status != 0 {
        bail!("HCI command {opcode:#06x} failed with status {status:#04x}");
    }
    Ok(())
}

/// Wait briefly for Linux 3.8's hci_cc_le_set_adv_enable to finish its
/// automatic LE_SET_ADV_DATA overwrite (Flags + TxPower + LocalName, no UUID)
/// before writing our own payload.
fn wait_for_kernel_adv_overwrite(fd: RawFd, stop: Option<&AtomicBool>) {
    let deadline = Instant::now() + Duration::from_millis(100);
    let mut buf = [0u8; 260];
    while let Ok(n) = receive_packet(fd, &mut buf, deadline, stop) {
        if let Some((_, true)) = hci_response(&buf[..n], LE_SET_ADV_DATA) {
            return;
        }
    }
}

/// (Re-)enable LE advertising and write our AD/scan-response payloads *after*
/// LE_SET_ADV_ENABLE(1) so Linux 3.8's automatic LE_SET_ADV_DATA on enable
/// cannot wipe out SERVICE_UUID_LE.
fn enable_advertising(fd: RawFd, device_name: &str, stop: Option<&AtomicBool>) -> Result<()> {
    match hci_command_status(fd, LE_SET_ADV_ENABLE, &[1], stop)? {
        0 => wait_for_kernel_adv_overwrite(fd, stop),
        HCI_STATUS_COMMAND_DISALLOWED => {}
        status => bail!("HCI command {LE_SET_ADV_ENABLE:#06x} failed with status {status:#04x}"),
    }
    hci_command(fd, LE_SET_ADV_DATA, &advertising_data(), stop)?;
    hci_command(fd, LE_SET_SCAN_RESPONSE, &scan_response(device_name), stop)?;
    Ok(())
}

// HCI advertising data parameters contain a length and a 31-byte buffer.
fn advertising_data() -> [u8; 32] {
    let mut data = [0u8; 32];
    // Flags 0x02 = LE General Discoverable. The speaker is dual-mode (Classic
    // BR/EDR audio shares this public address), so BR/EDR Not Supported (0x04)
    // must not be set.
    data[..4].copy_from_slice(&[21, 2, 0x01, 0x02]);
    data[4..6].copy_from_slice(&[17, 0x07]);
    data[6..22].copy_from_slice(&SERVICE_UUID_LE);
    data
}

fn scan_response(name: &str) -> [u8; 32] {
    let mut data = [0u8; 32];
    let mut len = name.len().min(29);
    while !name.is_char_boundary(len) {
        len -= 1;
    }
    if len != 0 {
        data[0] = (len + 2) as u8;
        data[1] = (len + 1) as u8;
        data[2] = if len == name.len() { 0x09 } else { 0x08 };
        data[3..3 + len].copy_from_slice(&name.as_bytes()[..len]);
    }
    data
}

fn listener() -> Result<OwnedFd> {
    let fd = socket(BTPROTO_L2CAP, libc::SOCK_SEQPACKET)?;
    bind(
        fd.as_raw_fd(),
        &SockaddrL2 {
            family: AF_BLUETOOTH as u16,
            psm: 0,
            address: [0; 6],
            cid: 4u16.to_le(),
            address_type: 1, // BDADDR_LE_PUBLIC
        },
    )?;
    // Linux BT_SECURITY_MEDIUM requires encryption before exchanging credentials.
    let security = [2u8, 0];
    if unsafe { libc::setsockopt(fd.as_raw_fd(), 274, 4, security.as_ptr().cast(), 2) } < 0 {
        return Err(io::Error::last_os_error()).context("require encrypted BLE link");
    }
    if unsafe { libc::listen(fd.as_raw_fd(), 4) } < 0 {
        return Err(io::Error::last_os_error()).context("ATT listen");
    }
    Ok(fd)
}

struct Advertising {
    fd: OwnedFd,
    needs_disable: bool,
}

impl Advertising {
    fn disable(&mut self) -> Result<()> {
        hci_command(self.fd.as_raw_fd(), LE_SET_ADV_ENABLE, &[0], None)?;
        self.needs_disable = false;
        Ok(())
    }
}

impl Drop for Advertising {
    fn drop(&mut self) {
        // Do not honor stop here: disabling is required even on an error or panic.
        if self.needs_disable {
            if let Err(err) = self.disable() {
                eprintln!("BLE: failed to disable advertising: {err:#}");
            }
        }
    }
}

/// Run on a dedicated blocking thread after Classic adapter setup.
///
/// Each accepted, blocking ATT socket is passed to `handle_client` sequentially.
/// The handler must return and observe `stop` for shutdown to be bounded.
/// This transport advertises [`SERVICE_UUID_LE`]; the caller must serve it.
pub fn run<F>(device_name: &str, stop: Arc<AtomicBool>, mut handle_client: F) -> Result<()>
where
    F: FnMut(OwnedFd, &Arc<AtomicBool>),
{
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    let result = (|| -> Result<()> {
        enable_le(&stop).context("enable LE")?;
        let mut advertising = Advertising {
            fd: hci_socket().context("open raw HCI")?,
            needs_disable: true,
        };
        let fd = advertising.fd.as_raw_fd();
        let result = (|| -> Result<()> {
            let listener = listener().context("open ATT listener")?;
            // ADV_IND, public own/peer address, all channels, no filter.
            let params = [0xa0, 0x00, 0xa0, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7, 0];
            hci_command(fd, LE_SET_ADV_PARAMETERS, &params, Some(&stop))?;
            enable_advertising(fd, device_name, Some(&stop))?;
            tracing::info!("BLE: LE advertising enabled");
            let mut last_refresh = Instant::now();
            let mut refresh_failed = false;
            while !stop.load(Ordering::Relaxed) {
                let deadline = Instant::now() + Duration::from_millis(STOP_POLL_MS as u64);
                match wait(listener.as_raw_fd(), libc::POLLIN, deadline, Some(&stop)) {
                    Ok(()) => {}
                    Err(err)
                        if err
                            .downcast_ref::<io::Error>()
                            .is_some_and(|e| e.kind() == io::ErrorKind::TimedOut) =>
                    {
                        // Idle: periodically re-assert advertising so a link-layer
                        // disconnect or Classic BT interaction cannot leave it off.
                        if last_refresh.elapsed() >= ADV_REFRESH_INTERVAL {
                            last_refresh = Instant::now();
                            match enable_advertising(fd, device_name, Some(&stop)) {
                                Ok(()) => refresh_failed = false,
                                Err(error) if stop.load(Ordering::Relaxed) => return Err(error),
                                Err(error) => {
                                    if !refresh_failed {
                                        tracing::warn!(
                                            "BLE: could not refresh LE advertising: {error:#}"
                                        );
                                    }
                                    refresh_failed = true;
                                }
                            }
                        }
                        continue
                    }
                    Err(err) => return Err(err),
                }
                let client = unsafe {
                    libc::accept4(
                        listener.as_raw_fd(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        libc::SOCK_CLOEXEC,
                    )
                };
                if client < 0 {
                    let err = io::Error::last_os_error();
                    if matches!(
                        err.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) {
                        continue;
                    }
                    return Err(err).context("ATT accept");
                }
                let client = unsafe { OwnedFd::from_raw_fd(client) };
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                tracing::info!("BLE: ATT client connected");
                handle_client(client, &stop);
                tracing::info!("BLE: ATT client disconnected");
                if !stop.load(Ordering::Relaxed) {
                    enable_advertising(fd, device_name, Some(&stop))?;
                    last_refresh = Instant::now();
                    tracing::info!("BLE: LE advertising enabled");
                }
            }
            Ok(())
        })();
        let cleanup = advertising.disable().context("disable LE advertising");
        match (result, cleanup) {
            (Err(err), Err(cleanup)) => {
                Err(cleanup.context(format!("transport failed: {err:#}; cleanup failed")))
            }
            (Err(err), Ok(())) => Err(err),
            (Ok(()), cleanup) => cleanup,
        }
    })();
    if stop.load(Ordering::Relaxed)
        && result.as_ref().is_err_and(|e| {
            e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::Interrupted)
        })
    {
        Ok(())
    } else {
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advertising_has_flags_and_little_endian_uuid() {
        let data = advertising_data();
        assert_eq!(&data[..6], &[21, 2, 1, 2, 17, 7]);
        assert_eq!(
            &data[6..22],
            &[
                0x01, 0x9a, 0x8f, 0x7c, 0x6d, 0x5e, 0x1e, 0x9b, 0x7a, 0x4c, 0x01, 0x00, 0xa0, 0xa4,
                0x47, 0xc0,
            ]
        );
        assert!(data[22..].iter().all(|b| *b == 0));
    }

    #[test]
    fn scan_name_is_utf8_safe_and_uses_correct_type() {
        let short = scan_response("Encore");
        assert_eq!(&short[..9], &[8, 7, 9, b'E', b'n', b'c', b'o', b'r', b'e']);
        let name = format!("{}é", "x".repeat(28));
        let long = scan_response(&name);
        assert_eq!(&long[..3], &[30, 29, 8]);
        assert_eq!(&long[3..31], &name.as_bytes()[..28]);
        assert_eq!(scan_response(""), [0; 32]);
        assert_eq!(scan_response(&"x".repeat(29))[2], 9);
    }

    #[test]
    fn parses_only_complete_matching_events() {
        assert_eq!(mgmt_response(&[1, 0, 0, 0, 3, 0, 13, 0, 0]), Some(0));
        assert_eq!(mgmt_response(&[2, 0, 0, 0, 3, 0, 13, 0, 5]), Some(5));
        assert_eq!(mgmt_response(&[1, 0, 1, 0, 3, 0, 13, 0, 0]), None);
        assert_eq!(mgmt_response(&[1, 0, 0, 0, 4, 0, 13, 0, 0]), None);
        assert_eq!(
            hci_response(&[4, 14, 4, 1, 10, 32, 0], 0x200a),
            Some((0, true))
        );
        assert_eq!(
            hci_response(&[4, 15, 4, 12, 1, 10, 32], 0x200a),
            Some((12, false))
        );
        assert_eq!(hci_response(&[4, 14, 4, 1, 10, 32], 0x200a), None);
        assert_eq!(hci_response(&[4, 14, 4, 1, 9, 32, 0], 0x200a), None);
    }
}
