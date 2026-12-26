//! Network audio input: plays raw PCM sent over TCP (port 10710).
//!
//! Lets a computer on the same network play music through the speaker over
//! Wi-Fi, the way it would over Bluetooth. Wire format: a continuous stream of
//! 48 kHz, 2-channel, signed 16-bit little-endian samples, interleaved. No
//! header. One sender at a time; a new connection replaces the old one.
//!
//! The audio goes into its own mixer slot, so the speaker's voice replies duck
//! it automatically (the Wyoming slot is the voice slot) and the microphones
//! keep streaming while music plays.
#![cfg(target_os = "linux")]

use crate::audio::mixer::MixerSlot;
use crate::subsystem::{Subsystem, SubsystemContext};
use anyhow::{Context, Result};
use encore_common::protocol::SubsystemState;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;
use tracing::{info, warn};

pub const DEFAULT_PORT: u16 = 10710;
/// Samples (not frames) buffered before playback starts: 300 ms of stereo 48 kHz.
const PREBUFFER: usize = 48_000 * 2 * 3 / 10;
/// With no data for this long the input goes idle, so the amplifier can sleep.
const IDLE_AFTER: Duration = Duration::from_secs(2);

pub struct NetAudioSubsystem {
    port: u16,
    slot: Arc<MixerSlot>,
    /// Group subsystem: told when this input starts and stops playing, so
    /// network music (Apple Music / AirPlay) elects a leader and is synced to
    /// group peers, the same way Spotify and Bluetooth are.
    group_cmd_tx: Option<mpsc::Sender<crate::group::GroupCmd>>,
}

/// Why a sender session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServeEnd {
    Disconnected,
    Preempted,
    Shutdown,
}

/// In-flight sender. Dropping `preempt` also asks the session to stop.
struct ActiveSession {
    preempt: oneshot::Sender<()>,
    join: JoinHandle<ServeEnd>,
}

impl ActiveSession {
    async fn stop(self) -> ServeEnd {
        let _ = self.preempt.send(());
        match self.join.await {
            Ok(end) => end,
            Err(e) => {
                warn!("NetAudio: session task failed: {}", e);
                ServeEnd::Disconnected
            }
        }
    }
}

impl NetAudioSubsystem {
    pub fn new(slot: Arc<MixerSlot>, port: Option<u16>) -> Self {
        Self {
            port: port.unwrap_or(DEFAULT_PORT),
            slot,
            group_cmd_tx: None,
        }
    }

    pub fn set_group_tx(&mut self, tx: mpsc::Sender<crate::group::GroupCmd>) {
        self.group_cmd_tx = Some(tx);
    }

    fn spawn_session(
        &self,
        stream: tokio::net::TcpStream,
        shutdown: broadcast::Receiver<()>,
    ) -> ActiveSession {
        let (preempt, preempt_rx) = oneshot::channel();
        let slot = self.slot.clone();
        let group_cmd_tx = self.group_cmd_tx.clone();
        let join = tokio::spawn(async move {
            serve_connection(stream, slot, group_cmd_tx, shutdown, preempt_rx).await
        });
        ActiveSession { preempt, join }
    }

    async fn accept_loop(
        &self,
        listener: tokio::net::TcpListener,
        mut ctx: SubsystemContext,
    ) -> Result<()> {
        let mut session: Option<ActiveSession> = None;
        loop {
            tokio::select! {
                _ = ctx.shutdown.recv() => {
                    if let Some(active) = session.take() {
                        let _ = active.stop().await;
                    }
                    break;
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, addr)) => {
                            info!("NetAudio: sender connected from {}", addr);
                            ctx.health.inc_msg();
                            if let Some(active) = session.take() {
                                info!("NetAudio: replacing previous sender");
                                if active.stop().await == ServeEnd::Shutdown {
                                    break;
                                }
                            }
                            session = Some(self.spawn_session(stream, ctx.shutdown.resubscribe()));
                        }
                        Err(e) => warn!("NetAudio: accept error: {}", e),
                    }
                }
                ended = async {
                    (&mut session.as_mut().unwrap().join).await
                }, if session.is_some() => {
                    session = None;
                    match ended {
                        Ok(ServeEnd::Shutdown) => break,
                        Ok(ServeEnd::Disconnected) | Ok(ServeEnd::Preempted) => {
                            info!("NetAudio: sender disconnected");
                        }
                        Err(e) => warn!("NetAudio: session task failed: {}", e),
                    }
                }
            }
        }
        self.slot.set_active(false);
        self.slot.clear();
        Ok(())
    }
}

fn notify_group(group_cmd_tx: &Option<mpsc::Sender<crate::group::GroupCmd>>, playing: bool) {
    if let Some(tx) = group_cmd_tx {
        let cmd = if playing {
            crate::group::GroupCmd::LocalAudioStarted {
                source: "netaudio".into(),
            }
        } else {
            crate::group::GroupCmd::LocalAudioStopped {
                source: "netaudio".into(),
            }
        };
        let _ = tx.try_send(cmd);
    }
}

/// Enable TCP keepalive so a silently dead sender (half-open: the peer vanished
/// with no FIN/RST — e.g. a WireGuard tunnel drop) is detected by the kernel
/// within ~35s. A new connection on port 10710 still takes over immediately;
/// keepalive is only defense-in-depth for the idle case.
#[cfg(target_os = "linux")]
fn set_tcp_keepalive(stream: &tokio::net::TcpStream) {
    use std::os::unix::io::AsRawFd;
    let fd = stream.as_raw_fd();
    let on: libc::c_int = 1;
    let idle: libc::c_int = 20; // begin probing after 20s idle
    let intvl: libc::c_int = 5; // probe every 5s
    let cnt: libc::c_int = 3; // drop after 3 missed probes (~35s total)
    let set = |level: libc::c_int, name: libc::c_int, val: &libc::c_int| unsafe {
        libc::setsockopt(
            fd,
            level,
            name,
            val as *const libc::c_int as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    set(libc::SOL_SOCKET, libc::SO_KEEPALIVE, &on);
    set(libc::IPPROTO_TCP, libc::TCP_KEEPIDLE, &idle);
    set(libc::IPPROTO_TCP, libc::TCP_KEEPINTVL, &intvl);
    set(libc::IPPROTO_TCP, libc::TCP_KEEPCNT, &cnt);
}

#[cfg(not(target_os = "linux"))]
fn set_tcp_keepalive(_stream: &tokio::net::TcpStream) {}

fn stop_playback(
    slot: &MixerSlot,
    group_cmd_tx: &Option<mpsc::Sender<crate::group::GroupCmd>>,
    playing: bool,
) {
    slot.set_active(false);
    slot.clear();
    if playing {
        crate::music::set_streaming(false);
        notify_group(group_cmd_tx, false);
    }
}

/// Serve one sender until it disconnects, is replaced, or the subsystem shuts down.
async fn serve_connection(
    mut stream: tokio::net::TcpStream,
    slot: Arc<MixerSlot>,
    group_cmd_tx: Option<mpsc::Sender<crate::group::GroupCmd>>,
    mut shutdown: broadcast::Receiver<()>,
    mut preempt: oneshot::Receiver<()>,
) -> ServeEnd {
    stream.set_nodelay(true).ok();
    set_tcp_keepalive(&stream);
    slot.clear();
    let mut buf = vec![0u8; 16 * 1024];
    let mut carry: Vec<u8> = Vec::with_capacity(4);
    let mut playing = false;
    loop {
        let read = tokio::select! {
            biased;
            _ = &mut preempt => {
                stop_playback(&slot, &group_cmd_tx, playing);
                return ServeEnd::Preempted;
            }
            _ = shutdown.recv() => {
                stop_playback(&slot, &group_cmd_tx, playing);
                return ServeEnd::Shutdown;
            }
            r = tokio::time::timeout(IDLE_AFTER, stream.read(&mut buf)) => r,
        };
        let n = match read {
            Err(_) => {
                // Sender is quiet (music paused): let the buffer finish, go idle.
                if playing {
                    match drain(&slot, &mut shutdown, &mut preempt).await {
                        ServeEnd::Disconnected => {
                            playing = false;
                            crate::music::set_streaming(false);
                            notify_group(&group_cmd_tx, false);
                            info!("NetAudio: idle");
                        }
                        end => {
                            stop_playback(&slot, &group_cmd_tx, true);
                            return end;
                        }
                    }
                }
                continue;
            }
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => n,
            Ok(Err(e)) => {
                warn!("NetAudio: read error: {}", e);
                break;
            }
        };
        carry.extend_from_slice(&buf[..n]);
        let usable = carry.len() / 4 * 4; // whole stereo frames only
                                          // Music source volume (dashboard slider), applied in 24.8 fixed point.
        let gain =
            crate::music::VOLUME.load(std::sync::atomic::Ordering::Relaxed) as i64 * 256 / 100;
        let samples: Vec<i32> = carry[..usable]
            .chunks_exact(2)
            .map(|c| ((((i16::from_le_bytes([c[0], c[1]]) as i64) << 16) * gain) >> 8) as i32)
            .collect();
        carry.drain(..usable);

        let mut off = 0;
        while off < samples.len() {
            off += slot.push(&samples[off..]);
            if !playing && slot.available() >= PREBUFFER {
                slot.set_active(true);
                playing = true;
                crate::music::set_streaming(true);
                notify_group(&group_cmd_tx, true);
                info!("NetAudio: playing");
            }
            if off < samples.len() {
                // Ring full: the sender is ahead of real time. Wait for room
                // (this is what paces a sender that sends faster than playback).
                if !playing {
                    slot.set_active(true);
                    playing = true;
                    crate::music::set_streaming(true);
                    notify_group(&group_cmd_tx, true);
                }
                tokio::select! {
                    biased;
                    _ = &mut preempt => {
                        stop_playback(&slot, &group_cmd_tx, playing);
                        return ServeEnd::Preempted;
                    }
                    _ = shutdown.recv() => {
                        stop_playback(&slot, &group_cmd_tx, playing);
                        return ServeEnd::Shutdown;
                    }
                    _ = tokio::time::sleep(Duration::from_millis(10)) => {}
                }
            }
        }
    }
    if playing {
        match drain(&slot, &mut shutdown, &mut preempt).await {
            ServeEnd::Disconnected => {
                crate::music::set_streaming(false);
                notify_group(&group_cmd_tx, false);
            }
            end => {
                stop_playback(&slot, &group_cmd_tx, true);
                return end;
            }
        }
    }
    ServeEnd::Disconnected
}

/// Let buffered audio play out (up to 3 s), then mark the input inactive.
/// A new sender or subsystem shutdown aborts the drain immediately.
async fn drain(
    slot: &MixerSlot,
    shutdown: &mut broadcast::Receiver<()>,
    preempt: &mut oneshot::Receiver<()>,
) -> ServeEnd {
    for _ in 0..150 {
        if slot.available() == 0 {
            break;
        }
        tokio::select! {
            biased;
            _ = &mut *preempt => return ServeEnd::Preempted,
            _ = shutdown.recv() => return ServeEnd::Shutdown,
            _ = tokio::time::sleep(Duration::from_millis(20)) => {}
        }
    }
    slot.set_active(false);
    slot.clear();
    ServeEnd::Disconnected
}

#[async_trait::async_trait]
impl Subsystem for NetAudioSubsystem {
    fn name(&self) -> &'static str {
        "netaudio"
    }

    async fn run(&mut self, ctx: SubsystemContext) -> Result<()> {
        ctx.health.set_state(SubsystemState::Running);
        let socket = tokio::net::TcpSocket::new_v4().context("create NetAudio socket")?;
        socket.set_reuseaddr(true).ok();
        socket
            .bind(std::net::SocketAddr::from(([0, 0, 0, 0], self.port)))
            .context("bind NetAudio TCP")?;
        let listener = socket.listen(4).context("listen NetAudio TCP")?;
        info!("NetAudio: listening on port {}", self.port);
        self.accept_loop(listener, ctx).await
    }
}

