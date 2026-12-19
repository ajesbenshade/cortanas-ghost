"""Authenticated speaker commands. Trust only the operator-installed speaker CA."""
import asyncio
import json
import os
import ssl
from pathlib import Path

import websockets

ROOT = Path(os.getenv("LOCALAPPDATA", Path.home())) / "invoke-bridge"


async def commands(host, messages):
    if not host or any(c in host for c in "/@?#"):
        raise ValueError("Set a speaker hostname")
    context = ssl.create_default_context(cafile=str(ROOT / "speaker-ca.crt"))
    token = (ROOT / "speaker.token").read_text().strip()
    async with asyncio.timeout(6):
        async with websockets.connect(f"wss://{host}/ws", ssl=context) as socket:
            await socket.send(json.dumps({"type": "encore-admin-auth", "token": token}))
            async for raw in socket:
                status = json.loads(raw)
                if status.get("type") == "Access":
                    if not status["data"]:
                        raise PermissionError("Speaker pairing rejected")
                    for kind, data in messages:
                        await socket.send(json.dumps({"type": kind, "data": data}))
                    await (await socket.ping())
                    return
            raise ConnectionError("Disconnected while pairing")
