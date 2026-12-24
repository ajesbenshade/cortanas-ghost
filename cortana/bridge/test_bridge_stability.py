import asyncio
import json

import pytest

import music
import satellite
import streamer


def test_split_hosts_keeps_lan_then_vpn_order():
    assert satellite.split_hosts("192.168.1.84, 10.77.0.2\n192.168.1.19") == [
        "192.168.1.84",
        "10.77.0.2",
        "192.168.1.19",
    ]


def test_speaker_tls_verify_prefers_installed_ca(tmp_path, monkeypatch):
    monkeypatch.setattr(music.Path, "home", lambda: tmp_path)
    assert music.speaker_tls_verify() is False
    ca = tmp_path / "invoke-bridge" / "speaker-ca.crt"
    ca.parent.mkdir()
    ca.write_text("-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n")
    assert music.speaker_tls_verify() == str(ca)


@pytest.mark.asyncio
async def test_recv_rejects_truncated_or_invalid_header():
    reader = asyncio.StreamReader()
    reader.feed_data(b"not-json\n")
    reader.feed_eof()
    with pytest.raises(ConnectionError, match="bad Wyoming header"):
        await satellite.recv(reader)


@pytest.mark.asyncio
async def test_recv_reads_a_well_formed_event():
    reader = asyncio.StreamReader()
    body = json.dumps({"ok": True}).encode()
    header = json.dumps({"type": "info", "data_length": len(body), "payload_length": 0})
    reader.feed_data(header.encode() + b"\n" + body)
    reader.feed_eof()
    kind, data, payload = await satellite.recv(reader)
    assert kind == "info"
    assert data == {"ok": True}
    assert payload == b""


def test_streamer_retries_after_capture_failure(monkeypatch):
    calls = {"n": 0}

    def boom(self):
        calls["n"] += 1
        raise RuntimeError("capture failed")

    real_sleep = streamer.time.sleep
    monkeypatch.setattr(streamer.Streamer, "run", boom)
    monkeypatch.setattr(streamer.time, "sleep", lambda _s: real_sleep(0.01))

    thread = streamer.start_background(lambda: "192.168.1.84")
    for _ in range(50):
        if calls["n"] >= 2:
            break
        real_sleep(0.01)
    assert calls["n"] >= 2
    assert thread.daemon
