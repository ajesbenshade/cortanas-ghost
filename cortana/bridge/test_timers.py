import asyncio
import json
import time

import pytest
import skills


@pytest.mark.asyncio
async def test_restore_and_cancel(tmp_path):
    path = tmp_path / "timers.json"
    initial = skills.Timers(path)
    initial.start(60, "Tea")
    initial.start(70, "Tea")
    for _, task in initial.running.values():
        task.cancel()
    restored = skills.Timers(path)
    restored.restore()
    restored.restore()
    assert list(restored.running) == ["tea", "tea 2"]
    assert restored.cancel("missing") == []
    assert restored.cancel("tea") == ["tea"]
    assert list(json.loads(path.read_text())) == ["tea 2"]
    restored.cancel()
    assert json.loads(path.read_text()) == {}


@pytest.mark.asyncio
async def test_overdue(tmp_path, monkeypatch):
    monkeypatch.setattr(skills, "alerts", asyncio.Queue())
    path = tmp_path / "timers.json"
    path.write_text(json.dumps({"tea": time.time()-2, "stale": time.time()-1800}))
    timers = skills.Timers(path)
    timers.restore()
    assert "tea" in (await asyncio.wait_for(skills.alerts.get(), 1))["text"]
    assert not timers.running
    assert json.loads(path.read_text()) == {}
