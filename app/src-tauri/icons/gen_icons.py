#!/usr/bin/env python3
"""Generate the PR Inbox icon set with no third-party deps (pure stdlib PNG writer)."""
import struct
import zlib
import os

OUT = os.path.dirname(os.path.abspath(__file__))


def write_png(path, w, h, pixels):
    """pixels: list of (r,g,b,a) of length w*h."""
    raw = bytearray()
    for y in range(h):
        raw.append(0)  # filter type 0
        for x in range(w):
            raw.extend(pixels[y * w + x])

    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", ihdr)
    png += chunk(b"IDAT", zlib.compress(bytes(raw), 9))
    png += chunk(b"IEND", b"")
    with open(path, "wb") as f:
        f.write(png)


def rounded(x, y, w, h, radius):
    """Is (x,y) inside a rounded rect filling the w*h canvas with given corner radius?"""
    rx = min(x, w - 1 - x)
    ry = min(y, h - 1 - y)
    if rx >= radius or ry >= radius:
        return True
    dx = radius - rx
    dy = radius - ry
    return dx * dx + dy * dy <= radius * radius


def app_icon(size):
    bg = (45, 108, 223, 255)      # blue
    fg = (255, 255, 255, 255)     # white glyph
    clear = (0, 0, 0, 0)
    r = max(2, size // 5)
    px = [bg if rounded(x, y, size, size, r) else clear
          for y in range(size) for x in range(size)]
    _stroke(px, size, RISE, RISE_WIDTH, fg)
    return px


def _seg_dist(p, a, b):
    (x, y), (x0, y0), (x1, y1) = p, a, b
    dx, dy = x1 - x0, y1 - y0
    if dx == 0 and dy == 0:
        return ((x - x0) ** 2 + (y - y0) ** 2) ** 0.5
    t = ((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy)
    t = max(0.0, min(1.0, t))
    qx, qy = x0 + t * dx, y0 + t * dy
    return ((x - qx) ** 2 + (y - qy) ** 2) ** 0.5


def _add_disc(px, size, cx, cy, rad, color):
    for y in range(size):
        for x in range(size):
            if (x + 0.5 - cx) ** 2 + (y + 0.5 - cy) ** 2 <= rad * rad:
                px[y * size + x] = color


def _stroke(px, size, polylines, width_frac, color):
    r = width_frac * size / 2.0
    segs = []
    for pl in polylines:
        pts = [(fx * size, fy * size) for fx, fy in pl]
        segs.extend(zip(pts, pts[1:]))
    for y in range(size):
        for x in range(size):
            p = (x + 0.5, y + 0.5)
            if min(_seg_dist(p, a, b) for a, b in segs) <= r:
                px[y * size + x] = color


# "lineup" = a line that goes up: a rising diagonal with an arrowhead.
RISE = [[(0.16, 0.84), (0.84, 0.16)],
        [(0.58, 0.18), (0.84, 0.16), (0.82, 0.42)]]
RISE_WIDTH = 0.11
RED = (227, 56, 56, 255)


def tray_icon(size):
    """Monochrome template: black glyph on transparent, macOS tints it."""
    clear = (0, 0, 0, 0)
    px = [clear] * (size * size)
    _stroke(px, size, RISE, RISE_WIDTH, (0, 0, 0, 255))
    return px


def tray_active_icon(size):
    """The rise glyph plus a red dot bottom-right — the unseen indicator. The red
    forces this variant out of macOS template mode (templates are monochrome), so
    the arrow is drawn in a neutral gray that reads on light and dark menu bars."""
    clear = (0, 0, 0, 0)
    px = [clear] * (size * size)
    _stroke(px, size, RISE, RISE_WIDTH, (142, 142, 147, 255))
    _add_disc(px, size, size - size * 0.18, size - size * 0.18, size * 0.14, RED)
    return px


for s in (32, 128, 256, 512):
    write_png(os.path.join(OUT, f"{s}x{s}.png"), s, s, app_icon(s))

# Tauri's expected names
os.replace(os.path.join(OUT, "256x256.png"), os.path.join(OUT, "128x128@2x.png"))
os.replace(os.path.join(OUT, "512x512.png"), os.path.join(OUT, "icon.png"))
write_png(os.path.join(OUT, "tray.png"), 32, 32, tray_icon(32))
write_png(os.path.join(OUT, "tray@2x.png"), 64, 64, tray_icon(64))
write_png(os.path.join(OUT, "tray-active.png"), 32, 32, tray_active_icon(32))
write_png(os.path.join(OUT, "tray-active@2x.png"), 64, 64, tray_active_icon(64))
print("icons written:", sorted(f for f in os.listdir(OUT) if f.endswith(".png")))
