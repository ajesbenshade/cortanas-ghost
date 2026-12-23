# Physical and Release Verification Matrix

This matrix is the human checklist that sits next to the automated, read-only
probes in `scripts/qa_verify.py`. Run the script first, then work the tables
that still need a phone, a room, or a physical Invoke.

Hard guardrails for every check in this document:

- Do not push to `main` from a QA session.
- Do not change production speakers, `nasa`, or DNS as part of verification.
- Cortana White (`192.168.1.84`) and Cortana Black (`192.168.1.19`) stay
  strictly ungrouped. `[group] enabled = false` on both speakers. Do not tap
  **Join group** in the companion or dashboard Groups page.
- Automated checks against live speakers and `nasa` are GET / TCP / DNS / UDP
  only.

Automated preflight (from a machine that can reach the LAN or WireGuard):

```bash
python3 scripts/qa_verify.py \
  --white 192.168.1.84 \
  --black 192.168.1.19 \
  --bridge 192.168.1.120 \
  --wireguard cortana.esbenshade.online:51821
```

A non-zero exit means at least one Fail row. `--json` prints the same results
as JSON. CI runs `scripts/test_qa_verify.py` with mocked HTTP/TLS so the tool
itself is checked on every pull request.

Triage owners used below:

| Owner | Scope |
|---|---|
| iOS companion | `ios/CortanaCompanion/` (`SpeakerTrust`, BLE, widget, Siri) |
| Encore firmware | `encore/` HTTPS, dashboard, Bluetooth, group config |
| Voice bridge | `cortana/bridge/` on `nasa` (`192.168.1.120`) |
| Household network | LAN addressing, WireGuard `cortana.esbenshade.online:51821` |

---

## 1. iOS CortanaCompanion connection and Invoke Local CA TLS trust

Code paths: `SpeakerTrust.swift` downloads `http://<host>/ca.crt`, pins the
Invoke Local CA per host, and opens `https://<host>` / `wss://<host>/ws`.
`CompanionInfo.plist` sets `NSAllowsLocalNetworking`. The speaker certificate
lists the `.local` name, USB address and setup AP, not the LAN IP, so name
matching is skipped only for speaker hosts.

| ID | Precondition | Steps | Pass criteria | Fail triage |
|---|---|---|---|---|
| iOS-1 | Fresh install of CortanaCompanion on a physical iPhone, iOS 16+. Speaker reachable on LAN. | Install the app. Open **Open dashboard by address**. Enter `192.168.1.84`. | App loads `https://192.168.1.84` without a certificate alert. `SpeakerTrust` fetched `http://192.168.1.84/ca.crt` on first use. | iOS companion if the CA fetch or pin fails. Encore firmware if `/ca.crt` is missing or the HTTPS chain is not signed by Invoke Local CA. |
| iOS-2 | Same phone, White already trusted. | Repeat iOS-1 with `192.168.1.19`. | Black is trusted independently. Pins are stored per `host:port` (`speakerCAPins`). White's pin is unchanged. | iOS companion |
| iOS-3 | Phone on home Wi-Fi, companion paired to White with the USB administrator token. | Open Speaker controls. Confirm the paired banner. Switch the phone to cellular (WireGuard or another path that still reaches the speaker). Re-open controls. | Reconnect succeeds over the new path. TLS still verifies against the pinned CA. Dashboard URL prefers Wi-Fi IP, then `vpn_address` (`Network.swift`). | iOS companion for reconnect. Household network if the VPN address is unreachable. |
| iOS-4 | Speaker CA was replaced (firmware log: CA replaced after clock/NTP). | Open controls to White. | A changed CA is accepted only when the new CA signed the previously pinned CA. Any other CA change is rejected. | Encore firmware if the CA rotated without signing the old CA. iOS companion if a valid renewal is rejected. |
| iOS-5 | Phone Safari has never installed the CA profile. | In Safari, open `http://192.168.1.84/ca.crt`. Then open `https://192.168.1.84`. | HTTP download succeeds (`Content-Type: application/x-pem-file`). After the profile is trusted, HTTPS shows the dashboard. Port 80 on the LAN 308-redirects `/` to HTTPS. | Encore firmware |

---

## 2. BLE discovery, GATT Wi-Fi provisioning, and Cortana White Bluetooth-drop recovery

Code paths: firmware ATT listener stays at `BT_SECURITY_LOW` because Linux 3.8
(`bt8xxx`) drops dual-mode iPhone connections in under a second at
`BT_SECURITY_MEDIUM` (`ble_transport.rs`). Companion scans service
`C047A4A0-0001-4C7A-9B1E-5E6D7C8F9A01` (`CortanaBLEUUIDs.swift`). Status,
scan, provision and result characteristics are `...0002` through `...0005`.
Provisioning stays gated by `BleGate` (Mic Mute three-second unlock).

| ID | Precondition | Steps | Pass criteria | Fail triage |
|---|---|---|---|---|
| BLE-1 | iPhone Bluetooth on. White advertising BLE provisioning (`bluetooth.ble_provisioning` default true). | Open CortanaCompanion nearby list. Wait for discovery. | White appears with a stable name and RSSI. Connection stays up longer than one second (Linux 3.8 `BT_SECURITY_LOW` path). | Encore firmware Bluetooth if the ATT link drops immediately. iOS companion if the service UUID is not scanned. |
| BLE-2 | Speaker setup locked (`gate_reason` = `locked`). | Hold Mic Mute for three seconds. Watch the companion unlock poll (every two seconds). | Status characteristic reports `provisioning_allowed` true. `gate_reason` becomes `button_window` or another unlocked reason. | Encore firmware BleGate |
| BLE-3 | Unlocked speaker, known SSID. | Scan Wi-Fi from the companion. Join as Travel / Fallback or Primary. | Result characteristic reports success. Speaker later answers `GET /api/system` on the new LAN address. Primary vs fallback matches the mode chosen in `ProvisioningProtocol`. | iOS companion for GATT framing. Encore firmware for join. Household network if the SSID is wrong. |
| BLE-4 | Cortana White previously dropped Classic Bluetooth audio (A2DP). Phone or PC still bonded. | Power-cycle or wait through the boot reconnect window. Watch dashboard Bluetooth state and `GET /api/logs`. | Logs show `Bluetooth: auto-reconnect attempt` and then A2DP streaming or a clean idle/discoverable state. `GET /api/crashes/bluetooth` is null. White recovers without grouping to Black. | Encore firmware Bluetooth |
| BLE-5 | Both speakers powered. | Confirm Black still advertises and streams independently after White's drop/recover cycle. | Black's A2DP session and dashboard stay up. No group election (`[group] enabled = false`). | Encore firmware |

---

## 3. Speaker web dashboard (desktop and mobile)

Code paths: HTTPS `/` serves `encore/web/index.html` (viewport
`width=device-width,initial-scale=1,viewport-fit=cover`). WASM nav routes:
Stage (`home`), Sound, Lights, Groups (`speakers`), Settings (`app.rs`).
Volume, listening profiles Music / Podcast / Cinema / Night, EQ, Enhanced
Bass, and Room tuning live on the Sound page (`pages/audio.rs`). Live
telemetry uses `wss://<host>/ws`.

| ID | Precondition | Steps | Pass criteria | Fail triage |
|---|---|---|---|---|
| WEB-1 | Desktop browser, CA installed or warning accepted for lab use. White at `https://192.168.1.84`. | Open `/`. Confirm Stage loads. Open Sound, Lights, Settings. | Title is Cortana's Ghost. `/api/system` returns `uptime`, `cpu`, `memory`, `load`, `firmware`. No mixed-content calls to port 80 except `/ca.crt`. | Encore firmware |
| WEB-2 | Phone browser, same speaker. | Repeat WEB-1 at a mobile viewport (~390 px). | Viewport meta is present. Stage, Sound, Lights remain usable. Hash routes `#sound` and `#lights` work. | Encore firmware |
| WEB-3 | Dashboard open, nothing else playing. | Move the volume control. Toggle a Lights scene. Apply listening profile Night, then Music. | Volume and lights change on that speaker only. Profile buttons send `SetListeningProfile`. The other speaker's volume and lights do not move. | Encore firmware |
| WEB-4 | Quiet room, White mics unmuted, volume 20–40%, not grouped. | Sound → Room tuning. Start the tones. Wait ~16 seconds. | Nine bands 80–500 Hz report. Cuts only, never boosts. Result stored in `/lsync/encore/room.json`. Black's curve is unchanged. | Encore firmware |
| WEB-5 | Repeat WEB-1 through WEB-3 on Black `https://192.168.1.19`. | Same steps. | Black's dashboard is independent. Groups page shows group mode off. | Encore firmware |

---

## 4. foundation-and-speaker-upgrades features

These features are already in this tree: room calibration, listening
profiles, persistent timers, Siri Shortcuts, Lock Screen widget.

| ID | Precondition | Steps | Pass criteria | Fail triage |
|---|---|---|---|---|
| UPG-1 | Companion paired to White over trusted HTTPS. | Speaker controls → Room tuning → Calibrate room → Play tones. | App sends `RoomCalibration` / `start` on `wss://<host>/ws`. Status text and nine gains update from `RoomStatus`. Stop / Undo / Reset work. | iOS companion for the WebSocket command. Encore firmware for measurement. |
| UPG-2 | Same pairing. | Apply Music, Podcast, Cinema, Night from **Sound profile and EQ**. | Each tap sends `SetListeningProfile` with that name (`ListeningProfile` in `protocol.rs`). Dashboard Sound page shows the same profile. | iOS companion / Encore firmware |
| UPG-3 | `nasa` bridge running. Companion schedule screen has the HTTPS bridge host and `BRIDGE_TOKEN`. | Create a timer, fully restart `cortana-bridge.service`, reopen the schedule. | `GET /v1/schedule` still lists the timer. `skills.Timers` restores from disk (`test_timers.py`). Speaker later speaks the alert from `GET /v1/alerts`. | Voice bridge |
| UPG-4 | Companion installed. | Settings → Siri / Shortcuts: run **Open Cortana speaker controls**. | `OpenSpeaker` sets `openSpeaker`. App opens controls for `lastSpeaker` (`Shortcuts.swift`, `CortanaCompanionApp.swift`). | iOS companion |
| UPG-5 | iPhone Lock Screen edit mode. | Add the Speaker controls widget (circular or rectangular). Tap it. | Widget URL `cortanacompanion://controls` opens the last paired speaker, or the address sheet if none is stored (`SpeakerWidget/Widget.swift`). | iOS companion |

---

## 5. nasa voice bridge, Apple Music / AirPlay, and portable WireGuard

Code paths: `cortana/bridge/server.py` serves `GET /health` on port 8765
(`stt`, `tts`, `llm`, `ok`). Wyoming satellite is speaker TCP 10700.
`streamer.py` sends music to speaker TCP 10710. Apple Music player page is
`GET /music` and `GET /v1/music/status` (both `local_only` on nasa).
AirPlay receiver name is **Cortana** (`cortana/airplay/airplay.conf`).
Speaker music card is `GET /api/music/status`. WireGuard endpoint used by
this household is `cortana.esbenshade.online:51821` (`[vpn] peer_endpoint`).

| ID | Precondition | Steps | Pass criteria | Fail triage |
|---|---|---|---|---|
| NASA-1 | `cortana-bridge.service` active on `192.168.1.120`. | `python3 scripts/qa_verify.py --skip-white --skip-black --skip-wireguard` or `curl http://192.168.1.120:8765/health`. | `/health` JSON has `stt`, `tts`, `llm`, `ok`. `ok` is true when at least one LLM backend answers. | Voice bridge |
| NASA-2 | White on Wi-Fi, satellite service running. | Say the wake word and a short question. | Speaker TCP 10700 accepts the satellite. Reply plays on White only. Ring feedback appears on White. Black does not wake. | Voice bridge if STT/LLM/TTS fails. Encore firmware if Wyoming 10700 is down. |
| NASA-3 | Apple Music signed in on nasa, player page open on the local display. | From nasa: `curl -s http://127.0.0.1:8765/v1/music/status`. From the LAN the same URL returns 403 (`local_only`). Ask White to play a known track. | Local status shows `configured` and `player_open`. White `GET /api/music/status` shows `service` Apple Music and the track title. Audio arrives on TCP 10710. | Voice bridge |
| NASA-4 | AirPlay receiver running (`cortana-airplay.service`). | On an iPhone, pick AirPlay target **Cortana**. Play a song. | Phone lists Cortana. White plays the stream. Dashboard Music card can show `service` AirPlay. nasa TCP 7000 or 5000 accepts connections. | Voice bridge / Household network |
| NASA-5 | Phone off home Wi-Fi, WireGuard profile installed. Speaker `[vpn] enabled = true`. | Resolve `cortana.esbenshade.online`. Open companion controls to the speaker VPN address. Optionally open the schedule HTTPS host. | DNS resolves. UDP 51821 is reachable. Companion TLS still pins Invoke Local CA (LAN/VPN IPs are not in the server certificate). | Household network if DNS/UDP fails. Encore firmware if `vpnConnected` stays false. iOS companion if TLS pin fails on the VPN address. |

Do not edit DNS, speaker `[vpn]` keys, or `nasa` service files during this
matrix. If a VPN field is wrong, record it and hand it to Household network
or Encore firmware.

---

## 6. Independent two-speaker operation

Cortana White is `192.168.1.84`. Cortana Black is `192.168.1.19`. Both must
keep `[group] enabled = false` in `/lsync/encore/config.toml`, which
`GET /api/config` returns under `config.group.enabled`. Defaults in
`GroupConfig` are already `enabled: false`. Group changes need a reboot, so
a mistaken enable is a release blocker.

| ID | Precondition | Steps | Pass criteria | Fail triage |
|---|---|---|---|---|
| GRP-1 | Both speakers online. | `python3 scripts/qa_verify.py --white 192.168.1.84 --black 192.168.1.19`. | Each speaker's **Independent speaker guardrail** row is Pass: `group.enabled` false, `party_mode` false, `peers` empty, `bluetooth.mesh_enabled` false. **Two-speaker independence** is Pass. Exit code 0 unless another blocker exists. | Encore firmware if group mode is on. Do not "fix" grouping during QA; file the finding. |
| GRP-2 | GRP-1 passed. | `curl`/`GET https://192.168.1.84/api/config` and the same for `.19` (after trusting each CA). | `config.group.enabled` is false on both. Device names differ. Neither `group.peers` list contains the other LAN IP. | Encore firmware |
| GRP-3 | Both dashboards open. | Change volume and a Lights scene on White only. Then play a short Bluetooth or Music clip on White. | Black's volume, lights, and playback do not change. No `Bluetooth: suspended by group (follower mode)` log on Black. | Encore firmware |
| GRP-4 | Repeat GRP-3 with Black as the active speaker. | Same observations on White. | White stays idle. No cross-trigger of wake word, volume, or lights. | Encore firmware / Voice bridge if the satellite is pointed at the wrong host |
| GRP-5 | Companion Groups disclosure visible. | Open Speaker controls on each phone pairing. Read **Stereo and groups**. Do not tap Join group. | UI may show the group name field, but live config remains ungrouped. Leaving this screen does not send `SetGroupEnabled`. | iOS companion if the screen writes group state on appear. Encore firmware if config already has grouping enabled. |

---

## Release sign-off

| Gate | Evidence | Owner |
|---|---|---|
| CI `bridge-tests` | `pytest` household/quick/sound/timers plus `test_music.py` | Voice bridge |
| CI `qa-verify-tests` | `scripts/test_qa_verify.py`, including `group.enabled == True` as Fail | Encore firmware |
| Live `qa_verify.py` | Table or `--json` with no Fail rows, both speakers ungrouped | Whoever ran the LAN check |
| Physical matrix | iOS-*, BLE-*, WEB-*, UPG-*, NASA-*, GRP-* checked on hardware | Named owner on each row |

A release does not ship if GRP-1 or GRP-2 fails, if Invoke Local CA TLS fails
on either speaker, or if `nasa` `/health` reports `ok: false`.
