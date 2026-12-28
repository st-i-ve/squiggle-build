#!/usr/bin/env python3
"""Draws slint/assets/icon.png and icon.ico from the mark in ui/logo.slint, white on
black. Needs rsvg-convert. Run it again when the mark changes."""
import re
import struct
import subprocess
from pathlib import Path

SLINT = Path(__file__).resolve().parent.parent / "slint"
MARK = re.findall(r'"(M[^"]*Z)"', (SLINT / "ui/logo.slint").read_text())


def png(size):
    # Small ones need a larger mark in the tile, and a thicker line.
    grow = 0.92 if size < 32 else 0.76
    thick = 2.5 if size < 32 else 0
    parts = "".join(f'<path d="{d}" fill="#fff" stroke="#fff" stroke-width="{thick}"/>' for d in MARK)
    svg = (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">'
        # The faint edge keeps the tile apart from a dark taskbar.
        '<rect x="0.75" y="0.75" width="98.5" height="98.5" rx="23.5" fill="#000" stroke="#3f3f46" stroke-width="1.5"/>'
        f'<g transform="translate(50 50) scale({grow}) translate(-50 -50)">{parts}</g></svg>'
    )
    run = ["rsvg-convert", "-w", str(size), "-h", str(size)]
    return subprocess.run(run, input=svg.encode(), capture_output=True, check=True).stdout


SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
images = [png(size) for size in SIZES]
at = 6 + 16 * len(SIZES)
head = struct.pack("<HHH", 0, 1, len(SIZES))
for size, data in zip(SIZES, images):
    head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), at)
    at += len(data)
(SLINT / "assets/icon.ico").write_bytes(head + b"".join(images))
(SLINT / "assets/icon.png").write_bytes(images[-1])
