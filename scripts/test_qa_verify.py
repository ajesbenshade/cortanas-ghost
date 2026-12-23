"""Unit tests for the read-only QA verifier. HTTP, TLS, DNS and sockets are mocked."""

from __future__ import annotations

import json
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

import pytest
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import NameOID

sys.path.insert(0, str(Path(__file__).resolve().parent))

import qa_verify  # noqa: E402


def make_ca_pem(common_name: str = qa_verify.INVOKE_CA_NAME) -> bytes:
    key = ec.generate_private_key(ec.SECP256R1())
    subject = issuer = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, common_name)])
    now = datetime.now(timezone.utc)
    cert = (
        x509.CertificateBuilder()
        .subject_name(subject)
        .issuer_name(issuer)
        .public_key(key.public_key())
        .serial_number(x509.random_serial_number())
        .not_valid_before(now - timedelta(days=1))
        .not_valid_after(now + timedelta(days=30))
        .add_extension(x509.BasicConstraints(ca=True, path_length=None), critical=True)
        .sign(key, hashes.SHA256())
    )
    return cert.public_bytes(serialization.Encoding.PEM)


CA_PEM = make_ca_pem()
DASHBOARD_HTML = (
    "<!DOCTYPE html><html><head>"
    '<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">'
    "<title>Cortana's Ghost</title></head><body></body></html>"
)


def speaker_config(**overrides):
    config = {
        "device": {"name": "Cortana White"},
        "group": {
            "enabled": False,
            "group_name": "Home",
            "channel": "stereo",
            "peers": [],
            "party_mode": False,
        },
        "bluetooth": {
            "enabled": True,
            "discoverable": True,
            "mesh_enabled": False,
            "ble_provisioning": True,
        },
        "vpn": {
            "enabled": True,
            "peer_endpoint": "cortana.esbenshade.online:51821",
        },
    }
    for key, value in overrides.items():
        if isinstance(value, dict) and isinstance(config.get(key), dict):
            config[key] = {**config[key], **value}
        else:
            config[key] = value
    return config


class FakeProbe:
    def __init__(self) -> None:
        self.calls: list[tuple] = []
        self.http: dict[str, qa_verify.HttpResponse] = {}
        self.tcp_fail: set[tuple[str, int]] = set()
        self.dns = {"cortana.esbenshade.online": ["203.0.113.10"]}
        self.tls_fail: set[str] = set()
        self.udp_fail = False

    def add_speaker(self, host: str, *, name: str, group_enabled: bool = False, extra=None) -> None:
        cfg = speaker_config(device={"name": name}, group={"enabled": group_enabled})
        if extra:
            cfg.update(extra)
        self.http[f"http://{host}/ca.crt"] = qa_verify.HttpResponse(
            200, {"content-type": "application/x-pem-file"}, CA_PEM, f"http://{host}/ca.crt"
        )
        self.http[f"http://{host}/"] = qa_verify.HttpResponse(
            308, {"location": f"https://{host}/"}, b"", f"http://{host}/"
        )
        self.http[f"https://{host}/"] = qa_verify.HttpResponse(
            200, {"content-type": "text/html"}, DASHBOARD_HTML.encode(), f"https://{host}/"
        )
        self.http[f"https://{host}/api/system"] = self._json(
            f"https://{host}/api/system",
            {"uptime": 12.5, "cpu": {}, "memory": {}, "load": [0.1, 0.1, 0.1], "firmware": "test"},
        )
        self.http[f"https://{host}/api/setup"] = self._json(
            f"https://{host}/api/setup", {"setup_required": False}
        )
        self.http[f"https://{host}/api/config"] = self._json(
            f"https://{host}/api/config", {"config": cfg}
        )
        self.http[f"https://{host}/api/crashes/bluetooth"] = self._json(
            f"https://{host}/api/crashes/bluetooth", None
        )
        self.http[f"https://{host}/api/logs"] = self._json(
            f"https://{host}/api/logs",
            [
                {
                    "timestamp_ms": 1,
                    "level": "INFO",
                    "target": "encore_firmware::bluetooth",
                    "message": "Bluetooth: adapter ready (hci0)",
                }
            ],
        )
        self.http[f"https://{host}/api/music/status"] = self._json(
            f"https://{host}/api/music/status",
            {
                "service": "",
                "playing": False,
                "streaming": False,
                "title": "",
                "artist": "",
                "album": "",
                "cover_url": "",
                "duration_ms": 0,
                "position_ms": 0,
                "volume": 70,
            },
        )

    def add_bridge(self, host: str = "192.168.1.120", port: int = 8765) -> None:
        self.http[f"http://{host}:{port}/health"] = self._json(
            f"http://{host}:{port}/health",
            {"stt": "base.en on cpu", "tts": "en_US-amy-medium", "llm": {"copilot": True}, "ok": True},
        )
        self.http[f"http://{host}:{port}/v1/music/status"] = qa_verify.HttpResponse(
            403,
            {"content-type": "application/json"},
            b'{"detail":"the music player is only available on this PC"}',
            f"http://{host}:{port}/v1/music/status",
        )

    def _json(self, url: str, payload) -> qa_verify.HttpResponse:
        return qa_verify.HttpResponse(
            200, {"content-type": "application/json"}, json.dumps(payload).encode(), url
        )

    def http_get(self, url, *, ca_pem=None, timeout=6.0, allow_redirects=True):
        self.calls.append(("GET", url, bool(ca_pem), allow_redirects))
        if url not in self.http:
            raise qa_verify.ProbeError(f"no mock for {url}")
        return self.http[url]

    def tcp_connect(self, host, port, timeout=3.0):
        self.calls.append(("TCP", host, port))
        if (host, port) in self.tcp_fail:
            raise OSError(f"connection refused {host}:{port}")

    def dns_resolve(self, host):
        self.calls.append(("DNS", host))
        if host not in self.dns:
            raise qa_verify.ProbeError(f"nxdomain {host}")
        return self.dns[host]

    def udp_probe(self, host, port, timeout=3.0):
        self.calls.append(("UDP", host, port))
        if self.udp_fail:
            raise qa_verify.ProbeError("udp failed")
        return "sent"

    def tls_verify(self, host, port, ca_pem, timeout=6.0):
        self.calls.append(("TLS", host, port))
        if host in self.tls_fail:
            raise qa_verify.ProbeError("certificate verify failed")
        assert b"BEGIN CERTIFICATE" in ca_pem
        return "chain verified (mock)"


def healthy_probe() -> FakeProbe:
    probe = FakeProbe()
    probe.add_speaker("192.168.1.84", name="Cortana White")
    probe.add_speaker("192.168.1.19", name="Cortana Black")
    probe.add_bridge()
    return probe


def run(probe: FakeProbe, argv=None) -> tuple[int, qa_verify.Verifier]:
    argv = argv or ["--json"]
    verifier = qa_verify.Verifier(probe=probe)
    args = qa_verify.build_parser().parse_args(argv)
    verifier.run(
        white=None if args.skip_white else args.white,
        black=None if args.skip_black else args.black,
        bridge=None if args.skip_bridge else args.bridge,
        wireguard=None if args.skip_wireguard else args.wireguard,
    )
    code = 1 if verifier.has_blockers() else 0
    return code, verifier


def statuses(verifier: qa_verify.Verifier, name: str) -> list[str]:
    return [row.status for row in verifier.results if row.name == name]


def test_healthy_pair_passes_and_exits_zero():
    code, verifier = run(healthy_probe())
    assert code == 0
    assert not verifier.has_blockers()
    assert all(row.status != qa_verify.FAIL for row in verifier.results)
    table = verifier.render_table()
    assert "Pass" in table
    payload = json.loads(verifier.render_json())
    assert payload["ok"] is True
    assert payload["results"]


def test_group_enabled_true_is_hard_failure():
    probe = healthy_probe()
    probe.add_speaker("192.168.1.84", name="Cortana White", group_enabled=True)
    code, verifier = run(probe)
    assert code == 1
    fails = [row for row in verifier.results if row.name == "Independent speaker guardrail"]
    assert any(row.status == qa_verify.FAIL and "group.enabled is true" in row.detail for row in fails)
    pair = [row for row in verifier.results if row.name == "Two-speaker independence"]
    assert pair and pair[0].status == qa_verify.FAIL


def test_group_peers_listing_the_other_speaker_fails():
    probe = healthy_probe()
    probe.add_speaker(
        "192.168.1.84",
        name="Cortana White",
        extra={"group": {"enabled": False, "peers": ["192.168.1.19"], "party_mode": False}},
    )
    code, verifier = run(probe)
    assert code == 1
    assert any("group.peers" in row.detail and row.status == qa_verify.FAIL for row in verifier.results)


def test_mesh_enabled_fails_guardrail():
    probe = healthy_probe()
    probe.add_speaker(
        "192.168.1.19",
        name="Cortana Black",
        extra={"bluetooth": {"enabled": True, "discoverable": True, "mesh_enabled": True, "ble_provisioning": True}},
    )
    code, verifier = run(probe)
    assert code == 1
    assert any("mesh_enabled" in row.detail and row.status == qa_verify.FAIL for row in verifier.results)


def test_ca_common_name_must_be_invoke_local_ca():
    probe = healthy_probe()
    probe.http["http://192.168.1.84/ca.crt"] = qa_verify.HttpResponse(
        200, {}, make_ca_pem("Some Other CA"), "http://192.168.1.84/ca.crt"
    )
    code, verifier = run(probe, ["--skip-black", "--skip-bridge", "--skip-wireguard"])
    assert code == 1
    assert statuses(verifier, "Invoke Local CA fetch") == [qa_verify.FAIL]


def test_tls_failure_is_blocker():
    probe = healthy_probe()
    probe.tls_fail.add("192.168.1.84")
    code, verifier = run(probe, ["--skip-black", "--skip-bridge", "--skip-wireguard"])
    assert code == 1
    assert statuses(verifier, "TLS verification") == [qa_verify.FAIL]


def test_bluetooth_crash_fails():
    probe = healthy_probe()
    probe.http["https://192.168.1.84/api/crashes/bluetooth"] = probe._json(
        "https://192.168.1.84/api/crashes/bluetooth",
        {
            "subsystem": "bluetooth",
            "message": "hci0 disappeared",
            "backtrace": "",
            "timestamp_secs": 1,
            "restart_count": 2,
        },
    )
    code, verifier = run(probe, ["--skip-black", "--skip-bridge", "--skip-wireguard"])
    assert code == 1
    assert statuses(verifier, "Bluetooth crash") == [qa_verify.FAIL]


def test_bluetooth_drop_log_fails():
    probe = healthy_probe()
    probe.http["https://192.168.1.84/api/logs"] = probe._json(
        "https://192.168.1.84/api/logs",
        [
            {
                "timestamp_ms": 2,
                "level": "WARN",
                "target": "encore_firmware::bluetooth",
                "message": "Bluetooth: hci0 not found (No such device), continuing anyway",
            }
        ],
    )
    code, verifier = run(probe, ["--skip-black", "--skip-bridge", "--skip-wireguard"])
    assert code == 1
    assert statuses(verifier, "Bluetooth drop indicator") == [qa_verify.FAIL]


def test_bridge_health_not_ok_fails():
    probe = healthy_probe()
    probe.http["http://192.168.1.120:8765/health"] = probe._json(
        "http://192.168.1.120:8765/health",
        {"stt": "base.en on cpu", "tts": "voice", "llm": {"copilot": False}, "ok": False},
    )
    code, verifier = run(probe, ["--skip-white", "--skip-black", "--skip-wireguard"])
    assert code == 1
    assert any(
        row.name == "Voice bridge /health"
        and row.status == qa_verify.FAIL
        and "ok is false" in row.detail
        for row in verifier.results
    )


def test_music_status_local_only_403_is_warn_not_fail():
    code, verifier = run(healthy_probe(), ["--skip-white", "--skip-black", "--skip-wireguard"])
    assert code == 0
    music = [row for row in verifier.results if row.name == "Apple Music bridge status"]
    assert music and music[0].status == qa_verify.WARN


def test_cli_json_and_defaults(capsys):
    probe = healthy_probe()
    code = qa_verify.main(["--json"], probe=probe)
    captured = capsys.readouterr()
    payload = json.loads(captured.out)
    assert code == 0
    assert payload["ok"] is True
    urls = [call[1] for call in probe.calls if call[0] == "GET"]
    assert "http://192.168.1.84/ca.crt" in urls
    assert "http://192.168.1.19/ca.crt" in urls
    assert "https://192.168.1.84/api/config" in urls
    assert "http://192.168.1.120:8765/health" in urls
    assert ("DNS", "cortana.esbenshade.online") in probe.calls
    assert ("UDP", "cortana.esbenshade.online", 51821) in probe.calls


def test_script_source_is_read_only():
    source = Path(qa_verify.__file__).read_text()
    for verb in ('method="POST"', "method='POST'", 'method="PUT"', 'method="DELETE"', 'method="PATCH"'):
        assert verb not in source
    assert 'method="GET"' in source
    assert "/api/config" in source
    assert "/ca.crt" in source
    assert "/v1/music/status" in source
    assert "/health" in source
    assert "group.enabled" in source or 'group.get("enabled"' in source


def test_warn_does_not_fail_exit():
    probe = healthy_probe()
    probe.tcp_fail.add(("192.168.1.120", 7000))
    probe.tcp_fail.add(("192.168.1.120", 5000))
    code, verifier = run(probe)
    assert code == 0
    airplay = [row for row in verifier.results if row.name == "AirPlay receiver"]
    assert airplay and airplay[0].status == qa_verify.WARN
