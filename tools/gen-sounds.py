#!/usr/bin/env python3
"""Regenerate Asprena's original sound effects."""
import math, random, struct, wave
SR = 44100

def write(name, samples):
    with wave.open(f"assets/sounds/{name}.wav", "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(SR)
        w.writeframes(b"".join(struct.pack("<h", max(-32767, min(32767, int(s * 32767)))) for s in samples))

def notification():
    dur = 0.55
    out = []
    for i in range(int(SR * dur)):
        t = i / SR
        a = math.sin(2 * math.pi * 880 * t) * math.exp(-3.2 * t)
        b = math.sin(2 * math.pi * 1320 * t) * math.exp(-4.0 * t) * 0.45
        c = math.sin(2 * math.pi * 1760 * t) * math.exp(-6.0 * t) * 0.12
        out.append((a + b + c) * 0.32 * min(1.0, t / 0.008))
    return out

def click(freq, duration, gain):
    random.seed(7)
    out, prev = [], 0.0
    for i in range(int(SR * duration)):
        t = i / SR
        n = random.uniform(-1, 1)
        prev = prev * 0.5 + n * 0.5
        body = math.sin(2 * math.pi * freq * t) * math.exp(-50 * t)
        out.append((prev * 0.4 + body * 0.35) * math.exp(-42 * t) * min(1.0, t / 0.0015) * gain)
    return out

if __name__ == "__main__":
    write("notification", notification())
    write("keyboard_type", click(180, 0.055, 0.55))
    print("wrote assets/sounds/*.wav")
