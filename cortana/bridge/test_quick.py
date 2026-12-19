import pytest
import quick
import skills


@pytest.mark.asyncio
async def test_fast_commands(monkeypatch,tmp_path):
    monkeypatch.setattr(skills,"timers",skills.Timers(tmp_path/"t.json"))
    assert "started" in await quick.quick("Set a 2 minute timer for tea.","")
    assert "tea" in await quick.quick("Timers","")
    assert "cancelled" in await quick.quick("Cancel timer","")
    assert await quick.quick("tell me a joke","") is None
    monkeypatch.setenv("QUIET_HOURS","22-7")
    assert quick.quiet(23) and quick.quiet(2) and not quick.quiet(14)
