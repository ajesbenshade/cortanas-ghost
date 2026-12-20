import json

import pytest
import household
import server
import skills


@pytest.mark.asyncio
async def test_preferences_and_calendar(tmp_path, monkeypatch):
    monkeypatch.setattr(household, "ROOT", tmp_path)
    monkeypatch.delenv("HOUSEHOLD_MEMORY", raising=False)
    assert "off" in household.preference("a", "Remember tea")
    monkeypatch.setenv("HOUSEHOLD_MEMORY", "1")
    household.preference("a", "Remember that I like tea")
    assert "tea" in household.preference("a", "My preferences")
    assert "tea" not in household.preference("b", "My preferences")
    household.preference("a", "Forget my preferences")
    assert "tea" not in household.preference("a", "My preferences")
    monkeypatch.delenv("MORNING_PLAYLIST", raising=False)
    monkeypatch.setattr(skills, "_where", {})
    (tmp_path/"agenda.json").write_text(json.dumps({skills.now().date().isoformat(): ["10 AM meeting"]}))
    assert "10 AM meeting" in await household.respond("a", "Good morning.", "", None)


@pytest.mark.asyncio
async def test_schedule(tmp_path, monkeypatch):
    monkeypatch.setattr(skills, "timers", skills.Timers(tmp_path/"timer.json"))
    monkeypatch.setattr(skills, "schedule", skills.Schedule(tmp_path/"alarm.json"))
    change = server.ScheduleChange
    await server.change_schedule(change(action="timer", seconds=90, label="tea"))
    rows = await server.change_schedule(change(action="alarm", at="07:00", days="weekdays"))
    assert len(rows) == 2
    with pytest.raises(server.HTTPException):
        await server.change_schedule(change(action="cancel", ident="timer:t"))
    for row in rows:
        await server.change_schedule(change(action="cancel", ident=row["id"]))
    assert await server.list_schedule() == []
