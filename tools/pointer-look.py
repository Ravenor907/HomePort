#!/usr/bin/env python3
"""How big the pointer looks in a picture: reads grey pixels (one byte each, rows of the given width) from
standard input and prints the size in pixels (the longer side) and the dot count of the group of near-white
dots at the spot where the pointer is expected. Used by tools/break-test.sh on a screenshot of the phone,
with a dark window on the PC.

Usage: ffmpeg -i shot.png -f rawvideo -pix_fmt gray - | tools/pointer-look.py WIDTH BRIGHT X1 Y1 X2 Y2 MIDDLE

X1 Y1 and X2 Y2: where the pointer was just before and just after the picture was taken. MIDDLE: its usual
size. Only a box around that stretch is looked at (MIDDLE to the left and above, 3 x MIDDLE to the right and
below: an arrow's tip is its top left), so desktop items and notices elsewhere never count, and anything
reaching out of the box is cut to it. A too big pointer still measures more than 3 x MIDDLE.
Prints "0 0" when nothing pointer-like is at the spot."""
import sys

w = int(sys.argv[1])
bright = int(sys.argv[2])  # the pointer's white rim; a dark window behind it stays far below
x1, y1, x2, y2, mid = (int(a) for a in sys.argv[3:8])
d = sys.stdin.buffer.read()
left, right = max(0, min(x1, x2) - mid), min(w - 1, max(x1, x2) + 3 * mid)
top, bottom = max(0, min(y1, y2) - mid), min(len(d) // w - 1, max(y1, y2) + 3 * mid)
pts = [(x, y) for y in range(top, bottom + 1) for x in range(left, right + 1) if d[y * w + x] >= bright]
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


def size(b):
    return max(b[2] - b[0], b[3] - b[1]) + 1


def away(b):  # how far the group is from the stretch the pointer went along
    steps = max(abs(x2 - x1), abs(y2 - y1), 1)
    best = None
    for i in range(steps + 1):
        x, y = x1 + (x2 - x1) * i / steps, y1 + (y2 - y1) * i / steps
        dist = max(b[0] - x, 0, x - b[2]) + max(b[1] - y, 0, y - b[3])
        best = dist if best is None else min(best, dist)
    return best


def cut(b):  # reaches the box's edge, so it may go on outside it
    return b[0] <= left or b[1] <= top or b[2] >= right or b[3] >= bottom


# Specks are not a pointer, nor is a thin line or a letter (a pointer's rim at its usual size is about 4 x
# MIDDLE dots); neither is anything farther from the spot than a pointer's own size.
near = [(away(b), cut(b), -size(b), b) for b in groups.values() if size(b) >= max(6, mid // 3) and b[4] >= 3 * mid // 2]
near = [n for n in near if n[0] <= mid]
if not near:
    print("0 0")
else:
    b = min(near)[3]
    print(size(b), b[4])
