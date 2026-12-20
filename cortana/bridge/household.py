"""Explicit local preferences and routines. A voice match isn't proof of identity."""
import asyncio
import json
import os
import re
import sqlite3

import music
import skills
from speaker_control import ROOT, commands


def preference(session, text):
    match = re.fullmatch(r"remember (?:that )?(.{1,300})", text, re.I)
    forget = text.lower() in ("forget my preferences", "forget what you remember about me")
    recall = text.lower() in ("what do you remember about me", "my preferences")
    if not (match or forget or recall):
        return None
    if os.getenv("HOUSEHOLD_MEMORY") != "1":
        return "Local household memory is off."
    ROOT.mkdir(parents=True, exist_ok=True)
    db = sqlite3.connect(ROOT / "preferences.sqlite", timeout=1)
    try:
        with db:
            db.execute("CREATE TABLE IF NOT EXISTS notes (profile TEXT, note TEXT, UNIQUE(profile,note))")
            if forget:
                db.execute("DELETE FROM notes WHERE profile=?", (session,))
                return "I cleared this profile's preferences."
            if match:
                db.execute("INSERT OR IGNORE INTO notes VALUES (?,?)", (session, match[1]))
                return "Saved on this household's voice bridge."
            notes = db.execute("SELECT note FROM notes WHERE profile=? ORDER BY rowid DESC LIMIT 5",
                               (session,)).fetchall()
            return ". ".join(n[0] for n in notes) or "No saved preferences for this profile."
    finally:
        db.close()


def agenda():
    try:
        events = json.loads((ROOT / "agenda.json").read_text(encoding="utf-8"))
        today = events.get(skills.now().date().isoformat(), [])
        if isinstance(today, list):
            return ". ".join(str(event)[:150] for event in today[:5])
    except (OSError, ValueError, AttributeError):
        pass
    return ""


async def respond(session, text, host, http):
    text = text.strip(" .!?")
    try:
        result = preference(session, text)
    except (sqlite3.Error, OSError):
        return "I couldn't access the local preferences."
    if result is not None:
        return result
    if text.lower() in ("what's on my calendar", "my calendar"):
        return agenda() or "There are no entries for today in the local calendar."
    morning = text.lower() in ("good morning", "morning briefing")
    if not morning and text.lower() not in ("good night", "goodnight", "bedtime"):
        return None
    parts = []
    if morning:
        parts.extend(["Good morning.", skills._clock(skills.now()), agenda(),
                      skills.schedule.describe(), await skills.weather(http)])
    else:
        parts.append("Good night.")
    if host:
        try:
            await commands(host, [
                ("SetListeningProfile", "Music" if morning else "Night"),
                ("SetLed", {"kind":"Solid", "r":100, "g":48, "b":10} if morning else {"kind":"Off"}),
            ])
        except Exception:
            parts.append("I couldn't reach the speaker controls.")
    playlist = os.getenv("MORNING_PLAYLIST" if morning else "BEDTIME_PLAYLIST", "").strip()
    if playlist:
        try:
            reply = await asyncio.wait_for(music.try_handle("play " + playlist), 10)
            parts.append(reply or "The music player isn't connected.")
            if not morning and reply and reply.lower().startswith("playing"):
                parts.append(music.set_sleep(30))
        except Exception:
            parts.append("Music is unavailable.")
    return " ".join(part for part in parts if part)
