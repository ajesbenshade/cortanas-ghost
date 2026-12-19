"""Measure room resonances with a listening-position microphone. Run explicitly."""
import asyncio
import sys
import time
import socket

import numpy as np

from speaker_control import commands
from streamer import RATE, BLOCK, PORT

FREQ = (90, 160, 315, 630, 1250, 2500)


def corrections(recording):
    x = np.asarray(recording).flatten()
    if len(x) < RATE * 3 or not np.isfinite(x).all() or np.max(abs(x)) > .98:
        raise ValueError("Incomplete or clipped measurement")
    def levels(samples):
        spec = np.abs(np.fft.rfft(samples * np.hanning(len(samples)))) / len(samples)
        return np.array([spec[round(f*len(samples)/RATE)] for f in FREQ])
    reference = levels(x[:RATE//2])
    response = levels(x[-2*RATE:-RATE//2])
    if np.any(response < np.maximum(4*reference, 1e-5)):
        raise ValueError("Too much background noise or too little signal")
    db = 20*np.log10(response)
    return np.clip(np.median(db)-db, -4, 0).round(1)


def measure(host):
    import sounddevice as sd
    t = np.arange(RATE*4)/RATE
    tones = sum(np.sin(2*np.pi*f*t) for f in FREQ)
    pcm = np.repeat((tones*np.clip(np.minimum(t,4-t)*12,0,1)*420).astype("<i2"),2).tobytes()
    with socket.create_connection((host, PORT), timeout=3) as stream:
        capture = sd.rec(5*RATE, samplerate=RATE, channels=1)
        time.sleep(.8)
        start = time.monotonic()
        for i in range(0,len(pcm),BLOCK*4):
            stream.sendall(pcm[i:i+BLOCK*4])
            time.sleep(max(0,start+i/(RATE*4)-time.monotonic()))
        sd.wait()
    return corrections(capture)


async def calibrate(host):
    gains = await asyncio.to_thread(measure,host)
    print("Correction (dB)",dict(zip(FREQ,gains.tolist())))
    await commands(host, [("SetEqBand", {"band":i+4,"config":{
        "freq_hz":f,"gain_cb":round(float(g)*10),"q_x10":11,"filter_type":"Peak"}})
        for i,(f,g) in enumerate(zip(FREQ,gains))]+[("SetEqEnabled",True)])


if __name__ == "__main__":
    asyncio.run(calibrate(sys.argv[1]))
