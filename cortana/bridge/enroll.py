"""Convert a consented, trimmed wake phrase into a local speaker template."""
import re
import sys
import wave
from pathlib import Path

def enroll(source, member, number):
    if not re.fullmatch("[a-zA-Z0-9_-]{1,32}", member) or number not in range(1, 6):
        raise ValueError("Choose a simple member name and recording number 1–5")
    with wave.open(source, "rb") as f:
        if (f.getframerate(), f.getsampwidth(), f.getnchannels()) != (16000,2,1) or not 6144 <= f.getnframes() <= 32768:
            raise ValueError("Use a trimmed 0.4–2 second, mono 16 kHz 16-bit WAV")
        path = Path(f"{member}.{number}.pcm")
        with path.open("xb") as out:
            path.chmod(0o600)
            out.write(f.readframes(f.getnframes()))

if __name__ == "__main__":
    enroll(sys.argv[1],sys.argv[2],int(sys.argv[3]))
