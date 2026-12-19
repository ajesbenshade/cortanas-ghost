"""Local command paths that never need a language model."""
import os
import re
from datetime import datetime
import skills
from speaker_control import commands


def quiet(hour=None):
    start, end = map(int, os.getenv("QUIET_HOURS", "0-0").split("-"))
    h = datetime.now().hour if hour is None else hour
    return start <= h < end if start <= end else h >= start or h < end


async def quick(text, host):
    text = text.strip(" .!?").lower()
    if text in ("what time is it","time","what's the time"):
        return skills._clock(skills.now())
    if text in ("what timers are running","timers","how long is left"):
        return skills.timers.describe()
    if text in ("what alarms do i have","alarms","reminders"):
        return skills.schedule.describe()
    match = re.fullmatch(r"(?:set |start )?(?:a )?(\d+)\s*[- ]?(second|minute|hour)s? timer(?: for (.+))?", text)
    if match:
        number, unit, label = match.groups()
        seconds = int(number)*{"second":1,"minute":60,"hour":3600}[unit]
        if not 1 <= seconds <= 86400:
            return "Choose a duration between one second and one day."
        skills.timers.start(seconds, label or "timer")
        return f"{number} {unit} timer started."
    if text == "cancel timer":
        return "Timer cancelled." if skills.timers.cancel() else "No timer is running."
    volume = re.fullmatch(r"(?:set )?volume (?:to )?(\d{1,3})(?: percent|%)?",text)
    modes = {"music mode":"Music","podcast mode":"Podcast","cinema mode":"Cinema","night mode":"Night"}
    if volume:
        if int(volume[1])>100:
            return "Volume goes up to one hundred."
        action = ("SetMasterVolume",int(volume[1]))
    elif text in modes:
        action = ("SetListeningProfile",modes[text])
    elif text in ("lights off","ring off","lights on","ring on"):
        action = ("SetLed", {"kind":"Off"} if text.endswith("off") else {"kind":"Solid","r":30,"g":135,"b":180})
    else:
        return None
    try:
        await commands(host,[action])
        return "Okay."
    except Exception:
        return "I couldn't reach the paired speaker. Check its connection and access settings."
