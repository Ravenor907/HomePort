#!/usr/bin/env python3
"""How big the pointer looks in a picture: reads grey pixels (one byte each, rows of the given width) from
standard input and prints the size in pixels (the longer side) and the dot count of the largest group of
near-white dots. Used by tools/break-test.sh on a screenshot of the phone, with a dark window on the PC.
Usage: ffmpeg -i shot.png -f rawvideo -pix_fmt gray - | tools/pointer-look.py WIDTH"""
import sys

w = int(sys.argv[1])
d = sys.stdin.buffer.read()
bright = int(sys.argv[2]) if len(sys.argv) > 2 else 160  # the pointer's white rim; a dark window behind it stays far below
pts = [(i % w, i // w) for i, b in enumerate(d) if b >= bright]
cell = 6  # dots closer than this belong together (a pointer's outline has gaps)
groups = {}
parent = {}

def find(a):
    while parent[a] != a:
        parent[a] = parent[parent[a]]
        a = parent[a]
    return a

for x, y in pts:
    parent.setdefault((x // cell, y // cell), (x // cell, y // cell))
for c in list(parent):
    for dx in (-1, 0, 1):
        for dy in (-1, 0, 1):
            n = (c[0] + dx, c[1] + dy)
            if n in parent:
                parent[find(n)] = find(c)
for x, y in pts:
    g = find((x // cell, y // cell))
    b = groups.setdefault(g, [x, y, x, y, 0])
    b[0] = min(b[0], x); b[1] = min(b[1], y); b[2] = max(b[2], x); b[3] = max(b[3], y); b[4] += 1
if not groups:
    print("0 0")
else:
    b = max(groups.values(), key=lambda b: max(b[2] - b[0], b[3] - b[1]))
    print(max(b[2] - b[0], b[3] - b[1]) + 1, b[4])
