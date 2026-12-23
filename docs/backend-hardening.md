# Backend, speaker services, and dashboard contract

This note is for Aaron and Webmaster before any flash or `nasa` deploy. It
covers the stability work on the voice bridge, speaker dashboard/API, Bluetooth
drop recovery, and the portable WireGuard path.

Cortana White (`192.168.1.84`) and Cortana Black (`192.168.1.19`) stay
independent. `[group] enabled` remains `false` by default, and the Speakers
page now asks before Group Mode is turned on.

## What Mobile should know

- `GET /ca.crt` is still served on HTTP port 80 for every client, including LAN
  addresses. The download is PEM. The `Content-Type` is now
  `application/x-x509-ca-cert` and the filename is `invoke-local-ca.crt`.
- After DHCP or WireGuard comes up, the speaker rewrites the server certificate
  so the current LAN and tunnel addresses are in the SAN list. The CA itself is
  unchanged unless its dates are wrong. A pinned CA stays valid across that
  server-certificate refresh.
- USB (`10.55.55.1`) and setup-AP (`192.168.43.1`) addresses are always listed
  on the server certificate.
- New read-only endpoints (HTTPS):
  - `GET /api/status` — group flag, VPN, Bluetooth snapshot, Music, room
    calibration, voice-bridge client, TLS CA availability.
  - `GET /api/room` — room-calibration status and stored curve.
- iOS `SpeakerTrust` can keep skipping name checks for speaker hosts. Once a
  speaker has been on the LAN, the certificate should also match
  `https://192.168.1.84` and `https://192.168.1.19` by IP SAN.
- Leave `CortanaCompanion` Swift changes to the Mobile PR.

## Rollout notes

Do not flash speakers, reboot them, change DNS/Cloudflare/UniFi, or deploy to
`nasa` from this change alone. Review, then:

1. **Speakers.** Flash or OTA only after `make test`, `make test-bridge`, and `make lint` are green
   on the merged commit. Confirm each speaker still has `[group] enabled = false`.
   After the new firmware is running, re-download `/ca.crt` only if the CA was
   replaced (the log line says so). A server-certificate refresh does not need a
   new CA install.
2. **nasa.** Restart `cortana-bridge`, `cortana-speaker`, `cortana-music`,
   `cortana-display`, and `cortana-airplay` after pulling the unit files.
   `/health` now returns 503 until speech-to-text and the local voice are loaded,
   so the speaker and music units wait for a ready bridge.
3. **WireGuard.** Portable clients should keep using
   `cortana.esbenshade.online:51821` with `PersistentKeepalive = 25`. Full-tunnel
   `AllowedIPs = 0.0.0.0/0` now installs a host route for the peer so encrypted
   packets are not swallowed by `tun0`. After a Wi-Fi roam the speaker rebinds
   the UDP socket even when the peer address did not change.
4. **Bluetooth.** After a drop the speaker clears the A2DP mixer slot, shows
   "Reconnecting to …" on the dashboard, and pages the last bonded source.
   BLE ATT stays at `BT_SECURITY_LOW` (the White fix in `75a9c6b`). A stuck ATT
   client is dropped after 180 seconds so provisioning cannot wedge.

## Dashboard

- Stage volume is Mute / − / slider / +, not a wrap-to-mute chip.
- Bluetooth and Music transport controls use the same inline SVGs as Spotify.
- Settings → Speaker access shows Paired / Not paired, hides the token field
  when paired, and confirms before Forget access.
- Speakers shows a Standalone pill and confirms before enabling Group Mode.
- Settings → Integrations shows live voice-bridge Connected / Offline and the
  connected client address.
