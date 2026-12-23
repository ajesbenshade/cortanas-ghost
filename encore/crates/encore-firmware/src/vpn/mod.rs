//! WireGuard VPN subsystem — userspace tunnel via `boringtun`.
//!
//! Creates a TUN device, establishes a WireGuard tunnel to a remote peer,
//! and routes traffic for the configured AllowedIPs through the tunnel.
//! Uses `boringtun` (Cloudflare's userspace WireGuard) for the Noise
//! protocol crypto, with manual TUN/UDP management.
//!
//! The kernel is 3.8.13 with no WireGuard module, but CONFIG_TUN=y and
//! `/dev/net/tun` is created at boot by mount_partition.sh.

mod roam;

use crate::subsystem::{Subsystem, SubsystemContext};
use anyhow::{bail, Context, Result};
use base64::Engine;
use encore_common::config::VpnConfig;
use encore_common::protocol::SubsystemState;
use std::net::UdpSocket;
use std::os::unix::io::AsRawFd;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tracing::{error, info, warn};

const TUN_DEVICE: &str = "/dev/net/tun";
/// iptables locations to try, in order (the Invoke rootfs has it in /usr/sbin).
const IPTABLES_BINS: [&str; 3] = ["/usr/sbin/iptables", "/sbin/iptables", "iptables"];

/// Run `iptables <args>` with the first iptables binary that can be executed.
fn iptables_output(args: &[&str]) -> Option<std::process::Output> {
    for bin in IPTABLES_BINS {
        if let Ok(out) = std::process::Command::new(bin).args(args).output() {
            return Some(out);
        }
    }
    None
}
const TUN_NAME: &str = "tun0";
const TIMER_TICK_MS: u64 = 250;
const DNS_RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);
const DNS_MAX_WAIT: std::time::Duration = std::time::Duration::from_secs(120);
const HANDSHAKE_STATUS_TTL: Duration = Duration::from_secs(180);

struct HandshakeStatus(Mutex<Option<Instant>>);

impl HandshakeStatus {
    const fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn set(&self, handshake: Option<Instant>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = handshake;
    }

    fn connected_at(&self, now: Instant) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some_and(|last| now.saturating_duration_since(last) < HANDSHAKE_STATUS_TTL)
    }
}

static HANDSHAKE_STATUS: HandshakeStatus = HandshakeStatus::new();

/// Whether this VPN has completed an authenticated handshake in the last
/// 180 seconds and its tunnel attempt is still running.
///
/// This is a recent-handshake indicator, not a guarantee of peer reachability.
pub fn is_connected() -> bool {
    HANDSHAKE_STATUS.connected_at(Instant::now())
}

struct ClearHandshakeStatusOnDrop<'a>(&'a HandshakeStatus);

impl Drop for ClearHandshakeStatusOnDrop<'_> {
    fn drop(&mut self) {
        self.0.set(None);
    }
}

// Boringtun only produces these outputs after authenticating the handshake.
// In particular, a cookie challenge is not a handshake response.
fn completed_handshake(datagram: &[u8], result: &boringtun::noise::TunnResult<'_>) -> bool {
    use boringtun::noise::{Packet, Tunn, TunnResult};

    let response_type = match result {
        TunnResult::WriteToNetwork(data) => data.get(..4),
        _ => None,
    };
    match Tunn::parse_incoming_packet(datagram) {
        Ok(Packet::HandshakeInit(_)) => response_type == Some(&[2, 0, 0, 0]),
        Ok(Packet::HandshakeResponse(_)) => response_type == Some(&[4, 0, 0, 0]),
        _ => false,
    }
}

// Linux TUN ioctls and flags
const TUNSETIFF: libc::c_ulong = 0x400454ca;
const IFF_TUN: u16 = 0x0001;
const IFF_NO_PI: u16 = 0x1000;

pub struct VpnSubsystem {
    config: VpnConfig,
}

impl VpnSubsystem {
    async fn run_once(&mut self, ctx: &mut SubsystemContext) -> Result<()> {
        HANDSHAKE_STATUS.set(None);
        let _status_guard = ClearHandshakeStatusOnDrop(&HANDSHAKE_STATUS);

        // ── Validate config ──
        let private_key_b64 = self
            .config
            .private_key
            .as_deref()
            .context("VPN: private_key not configured")?;
        let address = self
            .config
            .address
            .as_deref()
            .context("VPN: address not configured")?
            .to_string();
        let peer_public_b64 = self
            .config
            .peer_public_key
            .as_deref()
            .context("VPN: peer_public_key not configured")?;
        let endpoint_str = self
            .config
            .peer_endpoint
            .as_deref()
            .context("VPN: peer_endpoint not configured")?
            .to_string();
        let allowed_ips = self
            .config
            .peer_allowed_ips
            .as_deref()
            .unwrap_or("")
            .to_string();
        let keepalive = if self.config.persistent_keepalive > 0 {
            Some(self.config.persistent_keepalive)
        } else {
            None
        };

        // ── Decode keys ──
        let private_key_bytes = decode_key(private_key_b64)?;
        let peer_public_bytes = decode_key(peer_public_b64)?;
        let preshared_key = self
            .config
            .peer_preshared_key
            .as_deref()
            .map(decode_key)
            .transpose()?;

        // ── Resolve endpoint first (wait for network/DNS to be ready) ──
        info!("VPN: resolving endpoint {}...", endpoint_str);
        let endpoint = resolve_endpoint(&endpoint_str, ctx).await?;
        info!("VPN: endpoint resolved to {}", endpoint);

        // ── Create tunnel ──
        info!("VPN: creating tunnel");

        let private_key = boringtun::x25519::StaticSecret::from(private_key_bytes);
        let peer_public = boringtun::x25519::PublicKey::from(peer_public_bytes);

        let mut tunn = boringtun::noise::Tunn::new(
            private_key,
            peer_public,
            preshared_key,
            keepalive,
            0,    // tunnel index
            None, // rate limiter
        );

        // ── Create TUN device ──
        // Clean up any stale tun0 from a previous crash
        cleanup_tun();
        let tun_fd = match create_tun().context("failed to create TUN device") {
            Ok(fd) => fd,
            Err(e) => {
                return Err(e);
            }
        };
        info!("VPN: TUN device {} created", TUN_NAME);

        // From here on, always clean up TUN on exit
        let result = self
            .run_tunnel(
                &mut tunn,
                tun_fd,
                &address,
                &allowed_ips,
                endpoint,
                &endpoint_str,
                ctx,
            )
            .await;

        HANDSHAKE_STATUS.set(None);

        // ── Cleanup: always remove TUN interface ──
        cleanup_tun();
        info!("VPN: stopped");

        result
    }

    pub fn new(config: VpnConfig) -> Self {
        Self { config }
    }
}

/// Open /dev/net/tun and create a TUN interface via ioctl.
/// Returns the raw fd (caller must manage lifetime).
fn create_tun() -> Result<std::os::unix::io::OwnedFd> {
    use std::os::unix::io::FromRawFd;

    // Ensure /dev/net/tun exists
    std::fs::create_dir_all("/dev/net").ok();
    if !std::path::Path::new(TUN_DEVICE).exists() {
        std::process::Command::new("mknod")
            .args([TUN_DEVICE, "c", "10", "200"])
            .status()
            .context("mknod /dev/net/tun failed")?;
    }

    let fd = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(TUN_DEVICE)
        .context("failed to open /dev/net/tun")?;

    // Build struct ifreq (40 bytes on ARM32)
    let mut ifr = [0u8; 40];
    let name_bytes = TUN_NAME.as_bytes();
    ifr[..name_bytes.len()].copy_from_slice(name_bytes);
    let flags = (IFF_TUN | IFF_NO_PI).to_le_bytes();
    ifr[16..18].copy_from_slice(&flags);

    let ret = unsafe { libc::ioctl(fd.as_raw_fd(), TUNSETIFF as _, ifr.as_ptr()) };
    if ret < 0 {
        bail!(
            "TUNSETIFF ioctl failed: {}",
            std::io::Error::last_os_error()
        );
    }

    // tokio::io::unix::AsyncFd requires O_NONBLOCK; without it, the second
    // read after the first packet blocks the entire Tokio task forever.
    let fl = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if fl < 0 {
        bail!(
            "fcntl(F_GETFL) on TUN failed: {}",
            std::io::Error::last_os_error()
        );
    }
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, fl | libc::O_NONBLOCK) } < 0 {
        bail!(
            "fcntl(F_SETFL, O_NONBLOCK) on TUN failed: {}",
            std::io::Error::last_os_error()
        );
    }

    // Convert to OwnedFd for proper RAII
    let raw = fd.as_raw_fd();
    std::mem::forget(fd); // prevent double-close
    Ok(unsafe { std::os::unix::io::OwnedFd::from_raw_fd(raw) })
}

/// Configure the TUN interface: assign address, bring up, add routes.
fn configure_tun(address: &str, allowed_ips: &str) -> Result<()> {
    // ip addr add <address> dev tun0
    let status = std::process::Command::new("/sbin/ip")
        .args(["addr", "add", address, "dev", TUN_NAME])
        .status()
        .context("ip addr add failed")?;
    if !status.success() {
        bail!("ip addr add {} dev {} failed", address, TUN_NAME);
    }

    // ip link set tun0 up
    let status = std::process::Command::new("/sbin/ip")
        .args(["link", "set", TUN_NAME, "up"])
        .status()
        .context("ip link set up failed")?;
    if !status.success() {
        bail!("ip link set {} up failed", TUN_NAME);
    }

    // Add routes for each CIDR in allowed_ips
    for cidr in allowed_ips.split(',') {
        let cidr = cidr.trim();
        if cidr.is_empty() {
            continue;
        }
        let status = std::process::Command::new("/sbin/ip")
            .args(["route", "add", cidr, "dev", TUN_NAME])
            .status()
            .context(format!("ip route add {} failed", cidr))?;
        if !status.success() {
            warn!(
                "VPN: ip route add {} dev {} failed (may already exist)",
                cidr, TUN_NAME
            );
        }
    }

    // NAT: rewrite source IP of outbound tunnel packets to the VPN address.
    // Without this, packets keep their LAN source IP which the server rejects.
    let vpn_ip = address.split('/').next().unwrap_or(address);
    // The device ships iptables at /usr/sbin/iptables (not /sbin). SNAT is an
    // optimization only: the TUN is addressed with the VPN IP, so packets
    // already carry it as their source. Never fail the tunnel over SNAT.
    let snat_args = [
        "-t",
        "nat",
        "-A",
        "POSTROUTING",
        "-o",
        TUN_NAME,
        "-j",
        "SNAT",
        "--to-source",
        vpn_ip,
    ];
    let mut snat_ok = false;
    for bin in IPTABLES_BINS {
        match std::process::Command::new(bin).args(snat_args).status() {
            Ok(status) => {
                if status.success() {
                    snat_ok = true;
                } else {
                    warn!("VPN: {} SNAT rule failed (NAT may not work)", bin);
                }
                break;
            }
            Err(_) => continue,
        }
    }
    if !snat_ok {
        info!("VPN: SNAT not applied (iptables unavailable or rule rejected); continuing");
    }

    Ok(())
}

/// Remove the TUN interface and NAT rules (best-effort cleanup).
fn cleanup_tun() {
    // Remove only Encore's own SNAT rule(s) on tun0. Flushing the whole
    // POSTROUTING chain would also drop NAT rules owned by other services.
    if let Some(out) = iptables_output(&["-t", "nat", "-S", "POSTROUTING"]) {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            let toks: Vec<&str> = line.split_whitespace().collect();
            let on_tun = toks.windows(2).any(|w| w[0] == "-o" && w[1] == TUN_NAME);
            if toks.first() == Some(&"-A") && on_tun {
                let mut args: Vec<&str> = vec!["-t", "nat", "-D"];
                args.extend_from_slice(&toks[1..]);
                for bin in IPTABLES_BINS {
                    if std::process::Command::new(bin).args(&args).status().is_ok() {
                        break;
                    }
                }
            }
        }
    }
    let _ = std::process::Command::new("/sbin/ip")
        .args(["link", "delete", TUN_NAME])
        .status();
}

/// One DNS lookup of the peer endpoint, preferring IPv4.
async fn lookup_endpoint(endpoint_str: &str) -> Option<std::net::SocketAddr> {
    match tokio::net::lookup_host(endpoint_str).await {
        Ok(addrs) => roam::prefer_ipv4(addrs),
        Err(_) => None,
    }
}

/// Local IPv4 addresses, used to notice a Wi-Fi roam even when DNS is unchanged.
fn local_ipv4s() -> Vec<std::net::Ipv4Addr> {
    crate::web::tls::detect_local_ips()
        .into_iter()
        .filter_map(|ip| match ip {
            std::net::IpAddr::V4(v4) if !v4.is_loopback() => Some(v4),
            _ => None,
        })
        .collect()
}

/// Default IPv4 gateway and interface from `/proc/net/route`.
fn default_gateway() -> Option<(std::net::Ipv4Addr, String)> {
    let text = std::fs::read_to_string("/proc/net/route").ok()?;
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 3 || cols[1] != "00000000" {
            continue;
        }
        let gw = u32::from_str_radix(cols[2], 16).ok()?;
        let ip = std::net::Ipv4Addr::from(gw.to_le_bytes());
        return Some((ip, cols[0].to_string()));
    }
    None
}

fn install_endpoint_host_route(endpoint: std::net::SocketAddr, allowed_ips: &str) {
    if !roam::needs_endpoint_host_route(allowed_ips) {
        return;
    }
    let cidr = roam::host_route_cidr(endpoint);
    if let Some((gw, iface)) = default_gateway() {
        let status = std::process::Command::new("/sbin/ip")
            .args([
                "route",
                "replace",
                &cidr,
                "via",
                &gw.to_string(),
                "dev",
                &iface,
            ])
            .status();
        match status {
            Ok(s) if s.success() => {
                info!("VPN: host route {cidr} via {gw} dev {iface}");
            }
            Ok(_) | Err(_) => warn!("VPN: could not install host route for {cidr}"),
        }
    } else {
        warn!("VPN: no default gateway; full-tunnel host route skipped");
    }
}

fn remove_endpoint_host_route(endpoint: std::net::SocketAddr) {
    let cidr = roam::host_route_cidr(endpoint);
    let _ = std::process::Command::new("/sbin/ip")
        .args(["route", "del", &cidr])
        .status();
}

/// Decode a base64 WireGuard key into a 32-byte array.
fn decode_key(b64: &str) -> Result<[u8; 32]> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .context("invalid base64 key")?;
    bytes
        .try_into()
        .map_err(|v: Vec<u8>| anyhow::anyhow!("key must be 32 bytes, got {}", v.len()))
}

/// Resolve endpoint hostname with retries, waiting for network to come up.
/// Returns on shutdown signal if network never becomes available.
async fn resolve_endpoint(
    endpoint_str: &str,
    ctx: &mut SubsystemContext,
) -> Result<std::net::SocketAddr> {
    let deadline = tokio::time::Instant::now() + DNS_MAX_WAIT;
    let mut interval = tokio::time::interval(DNS_RETRY_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = ctx.shutdown.recv() => {
                bail!("shutdown during DNS resolution");
            }
            _ = interval.tick() => {
                match tokio::net::lookup_host(endpoint_str).await {
                    Ok(addrs) => {
                        if let Some(addr) = roam::prefer_ipv4(addrs) {
                            return Ok(addr);
                        }
                        warn!("VPN: DNS returned no addresses for {}", endpoint_str);
                    }
                    Err(e) => {
                        if tokio::time::Instant::now() > deadline {
                            bail!("DNS lookup failed for {} after {}s: {}",
                                endpoint_str, DNS_MAX_WAIT.as_secs(), e);
                        }
                        info!("VPN: waiting for DNS ({})...", e);
                    }
                }
            }
        }
    }
}

#[async_trait::async_trait]
impl Subsystem for VpnSubsystem {
    fn name(&self) -> &'static str {
        "vpn"
    }

    async fn run(&mut self, mut ctx: SubsystemContext) -> Result<()> {
        // Keep trying forever with capped exponential backoff (5s .. 5min).
        // Previously a failure (e.g. DNS not ready within 120s at a new
        // location) bubbled up to the manager, which gave up after 3 restarts
        // and left the VPN down until reboot.
        let mut backoff = std::time::Duration::from_secs(5);
        const MAX_BACKOFF: std::time::Duration = std::time::Duration::from_secs(300);
        loop {
            let started = tokio::time::Instant::now();
            let result = self.run_once(&mut ctx).await;
            match result {
                Ok(()) => return Ok(()), // shutdown requested
                Err(e) => {
                    if started.elapsed() > std::time::Duration::from_secs(600) {
                        backoff = std::time::Duration::from_secs(5);
                    }
                    warn!("VPN: {:#} - retrying in {}s", e, backoff.as_secs());
                    cleanup_tun();
                    tokio::select! {
                        _ = ctx.shutdown.recv() => return Ok(()),
                        _ = tokio::time::sleep(backoff) => {}
                    }
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                }
            }
        }
    }
}

impl VpnSubsystem {
    /// Inner tunnel loop, split out so cleanup_tun() always runs in run().
    async fn run_tunnel(
        &self,
        tunn: &mut boringtun::noise::Tunn,
        tun_fd: std::os::unix::io::OwnedFd,
        address: &str,
        allowed_ips: &str,
        endpoint: std::net::SocketAddr,
        endpoint_str: &str,
        ctx: &mut SubsystemContext,
    ) -> Result<()> {
        // ── Configure TUN ──
        configure_tun(address, allowed_ips)?;
        install_endpoint_host_route(endpoint, allowed_ips);
        info!("VPN: {} configured with address {}", TUN_NAME, address);

        // ── Bind UDP socket ──
        let udp = UdpSocket::bind("0.0.0.0:0").context("UDP bind failed")?;
        udp.set_nonblocking(true)?;
        udp.connect(endpoint)?;
        let mut udp = tokio::net::UdpSocket::from_std(udp)?;
        let mut endpoint = endpoint;
        let mut local_addrs = local_ipv4s();
        let mut send_failed = false;
        let mut reresolve = tokio::time::interval(std::time::Duration::from_secs(15));
        reresolve.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        reresolve.tick().await; // first tick completes immediately
        info!("VPN: UDP socket bound, endpoint {}", endpoint);

        // ── Wrap TUN fd for async I/O ──
        // SAFETY: the sole OwnedFd is moved into AsyncFd. No code replaces
        // or closes the descriptor through its borrowed raw handle.
        let tun_async = unsafe { tokio::io::unix::AsyncFd::register(tun_fd) }?;

        ctx.health.set_state(SubsystemState::Running);

        // ── Send initial handshake ──
        let mut handshake_buf = vec![0u8; 148];
        match tunn.format_handshake_initiation(&mut handshake_buf, false) {
            boringtun::noise::TunnResult::WriteToNetwork(data) => {
                udp.send(data).await.context("failed to send handshake")?;
                info!("VPN: handshake initiation sent");
            }
            _ => {
                warn!("VPN: unexpected handshake initiation result");
            }
        }

        // ── Event loop ──
        let mut udp_buf = vec![0u8; 65536];
        let mut tun_buf = vec![0u8; 65536];
        let mut dst_buf = vec![0u8; 65536];

        let mut timer = tokio::time::interval(std::time::Duration::from_millis(TIMER_TICK_MS));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                // ── Periodic DNS / roam check ──
                _ = reresolve.tick() => {
                    let mut endpoint_changed = false;
                    if let Some(new_ep) = lookup_endpoint(endpoint_str).await {
                        if new_ep != endpoint {
                            info!("VPN: endpoint {} moved {} -> {}", endpoint_str, endpoint, new_ep);
                            remove_endpoint_host_route(endpoint);
                            endpoint = new_ep;
                            install_endpoint_host_route(endpoint, allowed_ips);
                            endpoint_changed = true;
                        }
                    }
                    let now_local = local_ipv4s();
                    let local_changed = roam::local_addrs_changed(&local_addrs, &now_local);
                    if local_changed {
                        info!("VPN: local addresses changed; rebinding UDP");
                        local_addrs = now_local;
                    }
                    // Re-bind after a peer move, a Wi-Fi roam, or a failed send
                    // so the socket picks up the current source address.
                    if roam::should_rebind(endpoint_changed, local_changed, send_failed) {
                    match UdpSocket::bind("0.0.0.0:0").and_then(|s| {
                        s.set_nonblocking(true)?;
                        s.connect(endpoint)?;
                        tokio::net::UdpSocket::from_std(s)
                    }) {
                        Ok(new_udp) => {
                            udp = new_udp;
                            send_failed = false;
                            let mut hb = vec![0u8; 148];
                            if let boringtun::noise::TunnResult::WriteToNetwork(data) =
                                tunn.format_handshake_initiation(&mut hb, false)
                            {
                                let _ = udp.send(data).await;
                            }
                        }
                        Err(e) => warn!("VPN: UDP rebind failed: {}", e),
                    }
                    }
                }

                // ── Shutdown signal ──
                _ = ctx.shutdown.recv() => {
                    info!("VPN: shutdown signal received");
                    remove_endpoint_host_route(endpoint);
                    break;
                }

                // ── Timer: update_timers + send keepalives/handshakes ──
                _ = timer.tick() => {
                    let mut result = tunn.update_timers(&mut dst_buf);
                    loop {
                        match result {
                            boringtun::noise::TunnResult::WriteToNetwork(data) => {
                                if let Err(e) = udp.send(data).await {
                                    warn!("VPN: timer send failed: {}", e);
                                    send_failed = true;
                                }
                                result = tunn.decapsulate(None, &[], &mut dst_buf);
                            }
                            boringtun::noise::TunnResult::Done => break,
                            boringtun::noise::TunnResult::Err(
                                boringtun::noise::errors::WireGuardError::ConnectionExpired,
                            ) => {
                                bail!("tunnel connection expired");
                            }
                            boringtun::noise::TunnResult::Err(e) => {
                                warn!("VPN: timer error: {:?}", e);
                                break;
                            }
                            _ => break,
                        }
                    }
                }

                // ── UDP reader: encrypted packets from peer ──
                result = udp.recv(&mut udp_buf) => {
                    match result {
                        Ok(n) => {
                            ctx.health.inc_msg();
                            let mut result = tunn.decapsulate(None, &udp_buf[..n], &mut dst_buf);
                            if completed_handshake(&udp_buf[..n], &result) {
                                HANDSHAKE_STATUS.set(Some(Instant::now()));
                            }
                            loop {
                                match result {
                                    boringtun::noise::TunnResult::WriteToTunnelV4(data, _)
                                    | boringtun::noise::TunnResult::WriteToTunnelV6(data, _) => {
                                        if let Ok(mut guard) = tun_async.writable().await {
                                            match guard.try_io(|inner| {
                                                let fd = inner.as_raw_fd();
                                                let ret = unsafe {
                                                    libc::write(fd, data.as_ptr() as *const _, data.len())
                                                };
                                                if ret < 0 {
                                                    Err(std::io::Error::last_os_error())
                                                } else {
                                                    Ok(ret as usize)
                                                }
                                            }) {
                                                Ok(Ok(_)) => {}
                                                Ok(Err(e)) => warn!("VPN: TUN write failed: {}", e),
                                                Err(_would_block) => {}
                                            }
                                        }
                                        result = tunn.decapsulate(None, &[], &mut dst_buf);
                                    }
                                    boringtun::noise::TunnResult::WriteToNetwork(data) => {
                                        if let Err(e) = udp.send(data).await {
                                            warn!("VPN: send failed: {}", e);
                                        }
                                        result = tunn.decapsulate(None, &[], &mut dst_buf);
                                    }
                                    boringtun::noise::TunnResult::Done => break,
                                    boringtun::noise::TunnResult::Err(e) => {
                                        warn!("VPN: decapsulate error: {:?}", e);
                                        break;
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            error!("VPN: UDP recv error: {}", e);
                            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        }
                    }
                }

                // ── TUN reader: outgoing IP packets to encrypt ──
                result = tun_async.readable() => {
                    match result {
                        Ok(mut guard) => {
                            for _ in 0..64 {
                                match guard.try_io(|inner| {
                                    let fd = inner.as_raw_fd();
                                    let ret = unsafe {
                                        libc::read(fd, tun_buf.as_mut_ptr() as *mut _, tun_buf.len())
                                    };
                                    if ret < 0 {
                                        Err(std::io::Error::last_os_error())
                                    } else {
                                        Ok(ret as usize)
                                    }
                                }) {
                                    Ok(Ok(n)) if n > 0 => {
                                        ctx.health.inc_msg();
                                        match tunn.encapsulate(&tun_buf[..n], &mut dst_buf) {
                                            boringtun::noise::TunnResult::WriteToNetwork(data) => {
                                                if let Err(e) = udp.send(data).await {
                                                    warn!("VPN: encap send failed: {}", e);
                                                }
                                            }
                                            boringtun::noise::TunnResult::Err(e) => {
                                                warn!("VPN: encapsulate error: {:?}", e);
                                            }
                                            boringtun::noise::TunnResult::Done => {
                                                // Tunnel not ready yet, packet dropped
                                            }
                                            _ => {}
                                        }
                                    }
                                    Ok(Ok(_)) => break, // zero-length read
                                    Ok(Err(e)) => {
                                        if e.kind() != std::io::ErrorKind::WouldBlock {
                                            warn!("VPN: TUN read error: {}", e);
                                        }
                                        break;
                                    }
                                    Err(_would_block) => break, // AsyncFd readiness cleared
                                }
                            }
                        }
                        Err(e) => {
                            error!("VPN: TUN readable error: {}", e);
                            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        }
                    }
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boringtun::noise::{Tunn, TunnResult};
    use boringtun::x25519::{PublicKey, StaticSecret};

    fn network(result: TunnResult<'_>) -> Vec<u8> {
        match result {
            TunnResult::WriteToNetwork(data) => data.to_vec(),
            other => panic!("expected network packet, got {other:?}"),
        }
    }

    #[test]
    fn status_expires_and_clears_on_stop() {
        let status = HandshakeStatus::new();
        let now = Instant::now();
        assert!(!status.connected_at(now));
        {
            let _guard = ClearHandshakeStatusOnDrop(&status);
            status.set(Some(now));
            assert!(status.connected_at(now));
            assert!(status.connected_at(now + HANDSHAKE_STATUS_TTL - Duration::from_nanos(1)));
            assert!(!status.connected_at(now + HANDSHAKE_STATUS_TTL));
            status.set(Some(now + HANDSHAKE_STATUS_TTL));
            assert!(status.connected_at(now + HANDSHAKE_STATUS_TTL));
        }
        assert!(!status.connected_at(now + HANDSHAKE_STATUS_TTL));
    }

    #[test]
    fn only_authenticated_handshakes_update_status() {
        let a_secret = StaticSecret::from([1u8; 32]);
        let b_secret = StaticSecret::from([2u8; 32]);
        let mut a = Tunn::new(
            a_secret.clone(),
            PublicKey::from(&b_secret),
            None,
            None,
            1,
            None,
        );
        let mut b = Tunn::new(b_secret, PublicKey::from(&a_secret), None, None, 2, None);
        let mut buf = [0u8; 2048];

        let init = network(a.format_handshake_initiation(&mut buf, false));
        let mut invalid = init.clone();
        invalid[40] ^= 1;
        let result = b.decapsulate(None, &invalid, &mut buf);
        assert!(!completed_handshake(&invalid, &result));

        let cookie = [3u8, 0, 0, 0];
        let mut cookie = cookie;
        assert!(!completed_handshake(
            &init,
            &TunnResult::WriteToNetwork(&mut cookie)
        ));

        let result = b.decapsulate(None, &init, &mut buf);
        assert!(completed_handshake(&init, &result));
        let response = network(result);

        let result = a.decapsulate(None, &response, &mut buf);
        assert!(completed_handshake(&response, &result));
        let keepalive = network(result);

        let result = b.decapsulate(None, &keepalive, &mut buf);
        assert!(!completed_handshake(&keepalive, &result));
    }
}
