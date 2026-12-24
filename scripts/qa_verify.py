#!/usr/bin/env python3
"""Read-only live QA verification for Cortana's Ghost.

Every probe is a GET, a TCP connect, a DNS lookup, or a UDP datagram.
The script never POSTs, never writes speaker or nasa config, and never
changes group membership.

Endpoints and field names match the firmware and bridge in this repo:

  Speaker HTTP :80
    GET /ca.crt                 Invoke Local CA (iOS SpeakerTrust fetch path)
    GET /                       308 redirect to HTTPS on the LAN

  Speaker HTTPS :443
    GET /                       web dashboard (encore/web/index.html)
    GET /api/system             uptime, cpu, memory, load, firmware
    GET /api/setup              setup_required
    GET /api/config             {config: {group, bluetooth, vpn, device, ...}}
    GET /api/logs               [{timestamp_ms, level, target, message}]
    GET /api/crashes/bluetooth  last CrashSummary or null
    GET /api/music/status       MusicStatus
    TCP 10700                   Wyoming satellite
    TCP 10710                   network audio input

  Voice bridge (nasa, default :8765)
    GET /health                 stt, tts, llm, ok
    GET /v1/music/status        local-only; 403 from the LAN is expected
    TCP 5000 / 7000             shairport-sync AirPlay

  WireGuard
    DNS + UDP probe of host:port (default cortana.esbenshade.online:51821)
"""

from __future__ import annotations

import argparse
import json
import socket
import ssl
import sys
import urllib.error
import urllib.request
from dataclasses import asdict, dataclass
from typing import Any, Iterable
from urllib.parse import urlparse

DEFAULT_WHITE = "192.168.1.84"
DEFAULT_BLACK = "192.168.1.19"
DEFAULT_BRIDGE = "192.168.1.120"
DEFAULT_BRIDGE_PORT = 8765
DEFAULT_WIREGUARD = "cortana.esbenshade.online:51821"
INVOKE_CA_NAME = "Invoke Local CA"
HTTP_TIMEOUT = 6.0
TCP_TIMEOUT = 3.0

PASS = "Pass"
WARN = "Warn"
FAIL = "Fail"


@dataclass
class CheckResult:
    name: str
    target: str
    status: str
    detail: str
    blocker: bool = False

    def as_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass
class HttpResponse:
    status: int
    headers: dict[str, str]
    body: bytes
    url: str

    def text(self) -> str:
        return self.body.decode("utf-8", errors="replace")

    def json(self) -> Any:
        return json.loads(self.body.decode("utf-8"))


class ProbeError(Exception):
    pass


class LiveProbe:
    """Real network probes. Tests substitute a fake with the same methods."""

    def http_get(
        self,
        url: str,
        *,
        ca_pem: bytes | None = None,
        timeout: float = HTTP_TIMEOUT,
        allow_redirects: bool = True,
    ) -> HttpResponse:
        context = None
        if urlparse(url).scheme == "https":
            context = ssl.create_default_context()
            # Speaker certificates list the .local name, USB address and setup
            # AP, never the LAN or WireGuard IP. iOS SpeakerTrust skips name
            # matching for the same reason and still verifies the CA chain.
            context.check_hostname = False
            if ca_pem:
                context.load_verify_locations(cadata=_pem_text(ca_pem))
            else:
                context.check_hostname = False
                context.verify_mode = ssl.CERT_NONE
        handlers: list[urllib.request.BaseHandler] = []
        if context is not None:
            handlers.append(urllib.request.HTTPSHandler(context=context))
        if not allow_redirects:
            handlers.append(_NoRedirect())
        opener = urllib.request.build_opener(*handlers)
        request = urllib.request.Request(url, method="GET")
        try:
            with opener.open(request, timeout=timeout) as response:
                headers = {k.lower(): v for k, v in response.headers.items()}
                return HttpResponse(response.status, headers, response.read(), response.geturl())
        except urllib.error.HTTPError as exc:
            headers = {k.lower(): v for k, v in exc.headers.items()} if exc.headers else {}
            body = exc.read() if exc.fp else b""
            return HttpResponse(exc.code, headers, body, url)
        except Exception as exc:  # noqa: BLE001 — probe failures become Fail rows
            raise ProbeError(str(exc)) from exc

    def tcp_connect(self, host: str, port: int, timeout: float = TCP_TIMEOUT) -> None:
        with socket.create_connection((host, port), timeout=timeout):
            return

    def dns_resolve(self, host: str) -> list[str]:
        infos = socket.getaddrinfo(host, None)
        addresses = []
        for info in infos:
            addr = info[4][0]
            if addr not in addresses:
                addresses.append(addr)
        if not addresses:
            raise ProbeError(f"no addresses for {host}")
        return addresses

    def udp_probe(self, host: str, port: int, timeout: float = TCP_TIMEOUT) -> str:
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.settimeout(timeout)
        try:
            sock.sendto(b"\x00", (host, port))
            try:
                sock.recvfrom(64)
                return "reply"
            except socket.timeout:
                # WireGuard silently drops datagrams that are not a handshake.
                return "sent"
        except OSError as exc:
            raise ProbeError(str(exc)) from exc
        finally:
            sock.close()

    def tls_verify(self, host: str, port: int, ca_pem: bytes, timeout: float = HTTP_TIMEOUT) -> str:
        context = ssl.create_default_context()
        context.check_hostname = False
        context.load_verify_locations(cadata=_pem_text(ca_pem))
        with socket.create_connection((host, port), timeout=timeout) as raw:
            with context.wrap_socket(raw, server_hostname=host) as tls:
                cert = tls.getpeercert()
                cipher = tls.cipher()
        subject = _peer_subject(cert)
        cipher_name = cipher[0] if cipher else "unknown"
        return f"chain verified ({cipher_name}{', ' + subject if subject else ''})"


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):  # noqa: ANN001
        return None


def _pem_text(ca_pem: bytes) -> str:
    text = ca_pem.decode("utf-8")
    if "-----BEGIN CERTIFICATE-----" not in text:
        raise ProbeError("CA download is not a PEM certificate")
    return text


def _peer_subject(cert: dict[str, Any] | None) -> str:
    if not cert:
        return ""
    parts = []
    for rdn in cert.get("subject", ()):
        for key, value in rdn:
            if key in ("commonName", "organizationName"):
                parts.append(value)
    return ", ".join(parts)


def ca_common_name(ca_pem: bytes) -> str:
    """Return the CA subject common name. Uses cryptography when installed."""
    try:
        from cryptography import x509
        from cryptography.hazmat.backends import default_backend
        from cryptography.x509.oid import NameOID
    except ImportError:
        text = ca_pem.decode("utf-8", errors="replace")
        if INVOKE_CA_NAME in text:
            return INVOKE_CA_NAME
        raise ProbeError("install cryptography to read the CA subject") from None

    cert = x509.load_pem_x509_certificate(ca_pem, default_backend())
    attrs = cert.subject.get_attributes_for_oid(NameOID.COMMON_NAME)
    if not attrs:
        raise ProbeError("CA certificate has no common name")
    return attrs[0].value


def parse_host_port(value: str, default_port: int) -> tuple[str, int]:
    value = value.strip()
    if value.startswith("["):
        host, _, rest = value[1:].partition("]")
        port = int(rest[1:]) if rest.startswith(":") and rest[1:] else default_port
        return host, port
    if value.count(":") == 1:
        host, port_s = value.split(":")
        return host, int(port_s)
    return value, default_port


def nested(config: dict[str, Any], *keys: str, default: Any = None) -> Any:
    current: Any = config
    for key in keys:
        if not isinstance(current, dict) or key not in current:
            return default
        current = current[key]
    return current


def truthy(value: Any) -> bool:
    if isinstance(value, bool):
        return value
    if isinstance(value, str):
        return value.strip().lower() in {"1", "true", "yes", "on"}
    return bool(value)


class Verifier:
    def __init__(self, probe: LiveProbe | Any | None = None) -> None:
        self.probe = probe or LiveProbe()
        self.results: list[CheckResult] = []
        self.speaker_state: dict[str, dict[str, Any]] = {}

    def add(
        self,
        name: str,
        target: str,
        status: str,
        detail: str,
        *,
        blocker: bool | None = None,
    ) -> CheckResult:
        if blocker is None:
            blocker = status == FAIL
        result = CheckResult(name, target, status, detail, blocker)
        self.results.append(result)
        return result

    def run(
        self,
        *,
        white: str | None,
        black: str | None,
        bridge: str | None,
        wireguard: str | None,
    ) -> list[CheckResult]:
        speakers: list[tuple[str, str]] = []
        if white:
            speakers.append(("Cortana White", white))
        if black:
            speakers.append(("Cortana Black", black))
        for label, host in speakers:
            self.check_speaker(label, host)
        if white and black:
            self.check_independent_speakers(white, black)
        if bridge:
            self.check_bridge(bridge)
        if wireguard:
            self.check_wireguard(wireguard, speakers)
        return self.results

    def check_speaker(self, label: str, host: str) -> None:
        target = f"{label} {host}"
        ca_pem = self._fetch_ca(target, host)
        if ca_pem:
            self._tls_and_dashboard(target, host, ca_pem)
            self._system_api(target, host, ca_pem)
            self._setup_api(target, host, ca_pem)
            config = self._config_api(target, host, ca_pem)
            self.speaker_state[host] = {"label": label, "config": config, "ca": ca_pem}
            self._group_guardrail(target, host, config)
            self._bluetooth(target, host, ca_pem, config)
            self._music_status(target, host, ca_pem)
            self._speaker_ports(target, host)
        else:
            self.speaker_state[host] = {"label": label, "config": None, "ca": None}

    def _fetch_ca(self, target: str, host: str) -> bytes | None:
        url = f"http://{host}/ca.crt"
        try:
            response = self.probe.http_get(url, allow_redirects=False)
        except ProbeError as exc:
            self.add("Invoke Local CA fetch", target, FAIL, f"GET {url} failed: {exc}")
            return None
        if response.status != 200:
            self.add(
                "Invoke Local CA fetch",
                target,
                FAIL,
                f"GET {url} returned HTTP {response.status}",
            )
            return None
        pem = response.body
        try:
            _pem_text(pem)
            name = ca_common_name(pem)
        except Exception as exc:  # noqa: BLE001
            self.add("Invoke Local CA fetch", target, FAIL, f"CA parse failed: {exc}")
            return None
        if name != INVOKE_CA_NAME:
            self.add(
                "Invoke Local CA fetch",
                target,
                FAIL,
                f"CA common name is {name!r}, expected {INVOKE_CA_NAME!r}",
            )
            return None
        self.add(
            "Invoke Local CA fetch",
            target,
            PASS,
            f"GET {url} returned {INVOKE_CA_NAME} ({len(pem)} bytes)",
        )
        return pem

    def _tls_and_dashboard(self, target: str, host: str, ca_pem: bytes) -> None:
        try:
            detail = self.probe.tls_verify(host, 443, ca_pem)
            self.add("TLS verification", target, PASS, detail)
        except Exception as exc:  # noqa: BLE001
            self.add("TLS verification", target, FAIL, f"HTTPS handshake failed: {exc}")
            return

        try:
            redirect = self.probe.http_get(f"http://{host}/", allow_redirects=False)
            location = redirect.headers.get("location", "")
            if redirect.status in (301, 302, 307, 308) and location.startswith("https://"):
                self.add(
                    "HTTP to HTTPS redirect",
                    target,
                    PASS,
                    f"GET http://{host}/ -> {redirect.status} {location}",
                )
            else:
                self.add(
                    "HTTP to HTTPS redirect",
                    target,
                    WARN,
                    f"GET http://{host}/ returned HTTP {redirect.status} (LAN clients should get 308 to HTTPS)",
                    blocker=False,
                )
        except ProbeError as exc:
            self.add("HTTP to HTTPS redirect", target, WARN, str(exc), blocker=False)

        try:
            page = self.probe.http_get(f"https://{host}/", ca_pem=ca_pem)
        except ProbeError as exc:
            self.add("Web dashboard", target, FAIL, f"GET https://{host}/ failed: {exc}")
            return
        html = page.text()
        if page.status != 200:
            self.add("Web dashboard", target, FAIL, f"GET https://{host}/ returned HTTP {page.status}")
            return
        missing = [
            marker
            for marker in ('name="viewport"', "Cortana's Ghost")
            if marker not in html
        ]
        if missing:
            self.add(
                "Web dashboard",
                target,
                FAIL,
                f"dashboard HTML missing {', '.join(missing)}",
            )
            return
        self.add(
            "Web dashboard",
            target,
            PASS,
            "HTTPS dashboard HTML includes viewport and Cortana's Ghost title",
        )

    def _system_api(self, target: str, host: str, ca_pem: bytes) -> None:
        payload = self._json_get(target, host, ca_pem, "/api/system", "Status API /api/system")
        if payload is None:
            return
        required = ("uptime", "cpu", "memory", "load", "firmware")
        missing = [key for key in required if key not in payload]
        if missing:
            self.add(
                "Status API /api/system",
                target,
                FAIL,
                f"missing fields: {', '.join(missing)}",
            )
            return
        self.add(
            "Status API /api/system",
            target,
            PASS,
            f"firmware {payload.get('firmware')!s}, uptime {payload.get('uptime')!s}",
        )

    def _setup_api(self, target: str, host: str, ca_pem: bytes) -> None:
        payload = self._json_get(target, host, ca_pem, "/api/setup", "Setup API /api/setup")
        if payload is None:
            return
        if "setup_required" not in payload:
            self.add("Setup API /api/setup", target, FAIL, "missing setup_required")
            return
        if payload["setup_required"]:
            self.add(
                "Setup API /api/setup",
                target,
                FAIL,
                "setup_required is true; speaker is still in first-boot setup",
            )
            return
        self.add("Setup API /api/setup", target, PASS, "setup_required is false")

    def _config_api(self, target: str, host: str, ca_pem: bytes) -> dict[str, Any] | None:
        payload = self._json_get(target, host, ca_pem, "/api/config", "Config API /api/config")
        if payload is None:
            return None
        if "error" in payload:
            self.add("Config API /api/config", target, FAIL, str(payload["error"]))
            return None
        config = payload.get("config")
        if not isinstance(config, dict):
            self.add("Config API /api/config", target, FAIL, "response missing config object")
            return None
        device = nested(config, "device", "name", default="")
        self.add(
            "Config API /api/config",
            target,
            PASS,
            f"device.name={device!r}; secrets are redacted by the firmware",
        )
        return config

    def _group_guardrail(self, target: str, host: str, config: dict[str, Any] | None) -> None:
        if config is None:
            self.add(
                "Independent speaker guardrail",
                target,
                FAIL,
                "cannot read [group] because GET /api/config failed",
            )
            return
        group = config.get("group") if isinstance(config.get("group"), dict) else {}
        enabled = truthy(group.get("enabled", False))
        party_mode = truthy(group.get("party_mode", False))
        peers = group.get("peers") or []
        mesh = truthy(nested(config, "bluetooth", "mesh_enabled", default=False))
        problems = []
        if enabled:
            problems.append("group.enabled is true")
        if party_mode:
            problems.append("group.party_mode is true")
        if peers:
            problems.append(f"group.peers is {peers!r}")
        if mesh:
            problems.append("bluetooth.mesh_enabled is true")
        if problems:
            self.add(
                "Independent speaker guardrail",
                target,
                FAIL,
                "; ".join(problems) + " — Cortana White and Cortana Black must stay ungrouped",
            )
            return
        self.add(
            "Independent speaker guardrail",
            target,
            PASS,
            "group.enabled is false, party_mode is false, peers is empty, bluetooth.mesh_enabled is false",
        )

    def _bluetooth(
        self,
        target: str,
        host: str,
        ca_pem: bytes,
        config: dict[str, Any] | None,
    ) -> None:
        if config is None:
            self.add("Bluetooth config", target, FAIL, "GET /api/config failed")
        else:
            enabled = nested(config, "bluetooth", "enabled", default=True)
            ble = nested(config, "bluetooth", "ble_provisioning", default=True)
            discoverable = nested(config, "bluetooth", "discoverable", default=True)
            if not truthy(enabled):
                self.add(
                    "Bluetooth config",
                    target,
                    WARN,
                    "bluetooth.enabled is false",
                    blocker=False,
                )
            else:
                self.add(
                    "Bluetooth config",
                    target,
                    PASS,
                    f"bluetooth.enabled={enabled}, discoverable={discoverable}, ble_provisioning={ble}",
                )

        crash = self._json_get(
            target,
            host,
            ca_pem,
            "/api/crashes/bluetooth",
            "Bluetooth crash",
            allow_null=True,
        )
        if crash is None:
            # Distinguish a failed GET (already recorded) from a JSON null body.
            last = self.results[-1] if self.results else None
            if last and last.name == "Bluetooth crash" and last.status == FAIL:
                pass
            else:
                self.add("Bluetooth crash", target, PASS, "GET /api/crashes/bluetooth returned null")
        elif isinstance(crash, dict) and crash.get("subsystem") == "bluetooth":
            self.add(
                "Bluetooth crash",
                target,
                FAIL,
                f"bluetooth crash: {crash.get('message', '')} (restarts {crash.get('restart_count', '?')})",
            )
        elif crash:
            self.add("Bluetooth crash", target, WARN, f"unexpected crash payload: {crash!r}", blocker=False)

        logs = self._json_get(target, host, ca_pem, "/api/logs", "Bluetooth logs")
        if not isinstance(logs, list):
            return
        disconnects = []
        drops = []
        for entry in logs:
            if not isinstance(entry, dict):
                continue
            message = str(entry.get("message", ""))
            target_name = str(entry.get("target", ""))
            blob = f"{target_name} {message}".lower()
            if "bluetooth: disconnected" in blob or "bluetooth: disconnected (avdtp)" in blob:
                disconnects.append(message)
            if "drop" in blob and "bluetooth" in blob:
                drops.append(message)
            if "hci0 not found" in blob:
                drops.append(message)
        if drops:
            self.add(
                "Bluetooth drop indicator",
                target,
                FAIL,
                f"{len(drops)} drop/hci log line(s); latest: {drops[-1]}",
            )
        elif disconnects:
            self.add(
                "Bluetooth drop indicator",
                target,
                WARN,
                f"{len(disconnects)} Bluetooth disconnect log line(s); latest: {disconnects[-1]}",
                blocker=False,
            )
        else:
            self.add(
                "Bluetooth drop indicator",
                target,
                PASS,
                "GET /api/logs has no Bluetooth drop or hci0-not-found lines",
            )

    def _music_status(self, target: str, host: str, ca_pem: bytes) -> None:
        payload = self._json_get(
            target, host, ca_pem, "/api/music/status", "Speaker music status"
        )
        if payload is None:
            return
        required = ("service", "playing", "streaming", "title", "artist", "volume")
        missing = [key for key in required if key not in payload]
        if missing:
            self.add(
                "Speaker music status",
                target,
                FAIL,
                f"GET /api/music/status missing {', '.join(missing)}",
            )
            return
        self.add(
            "Speaker music status",
            target,
            PASS,
            f"service={payload.get('service')!r} playing={payload.get('playing')} streaming={payload.get('streaming')}",
        )

    def _speaker_ports(self, target: str, host: str) -> None:
        for port, label in ((10700, "Wyoming satellite TCP 10700"), (10710, "Network audio TCP 10710")):
            try:
                self.probe.tcp_connect(host, port)
                self.add(label, target, PASS, f"TCP {host}:{port} accepted a connection")
            except Exception as exc:  # noqa: BLE001
                self.add(label, target, FAIL, f"TCP {host}:{port} failed: {exc}")

    def check_independent_speakers(self, white: str, black: str) -> None:
        target = f"{white} vs {black}"
        white_cfg = (self.speaker_state.get(white) or {}).get("config")
        black_cfg = (self.speaker_state.get(black) or {}).get("config")
        if not isinstance(white_cfg, dict) or not isinstance(black_cfg, dict):
            self.add(
                "Two-speaker independence",
                target,
                FAIL,
                "could not read both speakers' GET /api/config",
            )
            return
        problems = []
        for host, cfg, other in (
            (white, white_cfg, black),
            (black, black_cfg, white),
        ):
            group = cfg.get("group") if isinstance(cfg.get("group"), dict) else {}
            if truthy(group.get("enabled", False)):
                problems.append(f"{host} group.enabled is true")
            peers = [str(p) for p in (group.get("peers") or [])]
            if other in peers or any(other in p for p in peers):
                problems.append(f"{host} group.peers lists {other}")
            if truthy(nested(cfg, "bluetooth", "mesh_enabled", default=False)):
                problems.append(f"{host} bluetooth.mesh_enabled is true")
        white_name = nested(white_cfg, "device", "name", default="")
        black_name = nested(black_cfg, "device", "name", default="")
        if white_name and black_name and white_name == black_name:
            problems.append(f"both speakers report device.name {white_name!r}")
        if problems:
            self.add("Two-speaker independence", target, FAIL, "; ".join(problems))
            return
        self.add(
            "Two-speaker independence",
            target,
            PASS,
            f"ungrouped pair; names {white_name!r} and {black_name!r}",
        )

    def check_bridge(self, bridge: str) -> None:
        host, port = parse_host_port(bridge, DEFAULT_BRIDGE_PORT)
        target = f"nasa {host}:{port}"
        health = None
        last_error = None
        for scheme in ("http", "https"):
            url = f"{scheme}://{host}:{port}/health"
            try:
                response = self.probe.http_get(url, allow_redirects=True)
            except ProbeError as exc:
                last_error = f"{url}: {exc}"
                continue
            if response.status == 200:
                try:
                    health = response.json()
                except json.JSONDecodeError:
                    last_error = f"{url} returned non-JSON"
                    continue
                self.add("Voice bridge /health", target, PASS, f"GET {url} HTTP 200")
                break
            last_error = f"{url} returned HTTP {response.status}"
        if health is None:
            self.add(
                "Voice bridge /health",
                target,
                FAIL,
                last_error or "bridge /health unreachable",
            )
        else:
            missing = [key for key in ("stt", "tts", "llm", "ok") if key not in health]
            if missing:
                self.add(
                    "Voice bridge /health",
                    target,
                    FAIL,
                    f"/health missing {', '.join(missing)}",
                )
            elif not truthy(health.get("ok")):
                self.add(
                    "Voice bridge /health",
                    target,
                    FAIL,
                    f"/health ok is false; llm={health.get('llm')!r}",
                )
            else:
                self.add(
                    "Voice bridge stages",
                    target,
                    PASS,
                    f"stt={health.get('stt')!s}; tts={health.get('tts')!s}; ok=true",
                )

        music_ok = False
        music_detail = "no music status response"
        for scheme in ("http", "https"):
            url = f"{scheme}://{host}:{port}/v1/music/status"
            try:
                response = self.probe.http_get(url)
            except ProbeError as exc:
                music_detail = str(exc)
                continue
            if response.status == 200:
                try:
                    payload = response.json()
                except json.JSONDecodeError:
                    music_detail = f"{url} returned non-JSON"
                    continue
                music_ok = True
                configured = payload.get("configured")
                player_open = payload.get("player_open")
                status = PASS if configured else WARN
                self.add(
                    "Apple Music bridge status",
                    target,
                    status,
                    f"configured={configured} player_open={player_open}",
                    blocker=False if status == WARN else None,
                )
                break
            if response.status == 403:
                music_ok = True
                self.add(
                    "Apple Music bridge status",
                    target,
                    WARN,
                    "GET /v1/music/status is local-only on nasa (HTTP 403 from the LAN is expected)",
                    blocker=False,
                )
                break
            music_detail = f"{url} returned HTTP {response.status}"
        if not music_ok:
            self.add("Apple Music bridge status", target, FAIL, music_detail)

        airplay_open = []
        airplay_errors = []
        for airplay_port in (7000, 5000):
            try:
                self.probe.tcp_connect(host, airplay_port)
                airplay_open.append(airplay_port)
            except Exception as exc:  # noqa: BLE001
                airplay_errors.append(f"{airplay_port}: {exc}")
        if airplay_open:
            self.add(
                "AirPlay receiver",
                target,
                PASS,
                f"TCP connect succeeded on port(s) {airplay_open}",
            )
        else:
            self.add(
                "AirPlay receiver",
                target,
                WARN,
                "shairport-sync ports 7000/5000 did not accept TCP (" + "; ".join(airplay_errors) + ")",
                blocker=False,
            )

    def check_wireguard(self, wireguard: str, speakers: Iterable[tuple[str, str]]) -> None:
        host, port = parse_host_port(wireguard, 51821)
        target = f"{host}:{port}"
        try:
            addresses = self.probe.dns_resolve(host)
            self.add("WireGuard DNS", target, PASS, f"{host} -> {', '.join(addresses)}")
        except Exception as exc:  # noqa: BLE001
            self.add("WireGuard DNS", target, FAIL, f"DNS lookup failed: {exc}")
            return
        try:
            outcome = self.probe.udp_probe(host, port)
            self.add(
                "WireGuard UDP probe",
                target,
                PASS,
                f"UDP datagram sent to {host}:{port} ({outcome}; WireGuard does not answer invalid packets)",
            )
        except Exception as exc:  # noqa: BLE001
            self.add("WireGuard UDP probe", target, FAIL, f"UDP probe failed: {exc}")

        expected = f"{host}:{port}"
        for label, speaker_host in speakers:
            state = self.speaker_state.get(speaker_host) or {}
            config = state.get("config")
            speaker_target = f"{label} {speaker_host}"
            if not isinstance(config, dict):
                self.add(
                    "Speaker WireGuard config",
                    speaker_target,
                    WARN,
                    "GET /api/config unavailable; skipped vpn.peer_endpoint check",
                    blocker=False,
                )
                continue
            enabled = truthy(nested(config, "vpn", "enabled", default=False))
            endpoint = nested(config, "vpn", "peer_endpoint", default="") or ""
            if not enabled:
                self.add(
                    "Speaker WireGuard config",
                    speaker_target,
                    WARN,
                    "vpn.enabled is false",
                    blocker=False,
                )
            elif expected not in str(endpoint) and host not in str(endpoint):
                self.add(
                    "Speaker WireGuard config",
                    speaker_target,
                    WARN,
                    f"vpn.peer_endpoint is {endpoint!r}, expected {expected}",
                    blocker=False,
                )
            else:
                self.add(
                    "Speaker WireGuard config",
                    speaker_target,
                    PASS,
                    f"vpn.enabled is true, peer_endpoint={endpoint!r}",
                )

    def _json_get(
        self,
        target: str,
        host: str,
        ca_pem: bytes,
        path: str,
        check_name: str,
        *,
        allow_null: bool = False,
    ) -> Any:
        url = f"https://{host}{path}"
        try:
            response = self.probe.http_get(url, ca_pem=ca_pem)
        except ProbeError as exc:
            self.add(check_name, target, FAIL, f"GET {url} failed: {exc}")
            return None
        if response.status != 200:
            self.add(check_name, target, FAIL, f"GET {url} returned HTTP {response.status}")
            return None
        try:
            payload = response.json()
        except json.JSONDecodeError:
            self.add(check_name, target, FAIL, f"GET {url} returned non-JSON")
            return None
        if payload is None and allow_null:
            return None
        return payload

    def has_blockers(self) -> bool:
        return any(result.blocker or result.status == FAIL for result in self.results)

    def render_table(self) -> str:
        rows = [("Result", "Check", "Target", "Detail")]
        for result in self.results:
            rows.append((result.status, result.name, result.target, result.detail))
        widths = [max(len(row[i]) for row in rows) for i in range(4)]
        lines = []
        for index, row in enumerate(rows):
            line = "  ".join(cell.ljust(widths[i]) for i, cell in enumerate(row))
            lines.append(line)
            if index == 0:
                lines.append("  ".join("-" * widths[i] for i in range(4)))
        counts = {PASS: 0, WARN: 0, FAIL: 0}
        for result in self.results:
            counts[result.status] = counts.get(result.status, 0) + 1
        lines.append("")
        lines.append(
            f"{counts[PASS]} Pass  {counts[WARN]} Warn  {counts[FAIL]} Fail"
            + ("  (blockers present)" if self.has_blockers() else "")
        )
        return "\n".join(lines)

    def render_json(self) -> str:
        payload = {
            "ok": not self.has_blockers(),
            "results": [result.as_dict() for result in self.results],
        }
        return json.dumps(payload, indent=2)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Read-only QA verification for Cortana's Ghost speakers, bridge, and WireGuard."
    )
    parser.add_argument("--white", default=DEFAULT_WHITE, help="Cortana White address")
    parser.add_argument("--black", default=DEFAULT_BLACK, help="Cortana Black address")
    parser.add_argument("--bridge", default=DEFAULT_BRIDGE, help="nasa voice-bridge host or host:port")
    parser.add_argument(
        "--wireguard",
        default=DEFAULT_WIREGUARD,
        help="WireGuard endpoint host:port",
    )
    parser.add_argument("--skip-white", action="store_true")
    parser.add_argument("--skip-black", action="store_true")
    parser.add_argument("--skip-bridge", action="store_true")
    parser.add_argument("--skip-wireguard", action="store_true")
    parser.add_argument("--json", action="store_true", help="emit JSON instead of a table")
    return parser


def main(argv: list[str] | None = None, probe: Any | None = None) -> int:
    args = build_parser().parse_args(argv)
    verifier = Verifier(probe=probe)
    verifier.run(
        white=None if args.skip_white else args.white,
        black=None if args.skip_black else args.black,
        bridge=None if args.skip_bridge else args.bridge,
        wireguard=None if args.skip_wireguard else args.wireguard,
    )
    if args.json:
        print(verifier.render_json())
    else:
        print(verifier.render_table())
    return 1 if verifier.has_blockers() else 0


if __name__ == "__main__":
    sys.exit(main())
