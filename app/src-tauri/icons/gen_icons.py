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
    # white rounded "card" inset, with a notch bar across the top = inbox tray
    inset = size // 4
    bar_top = size // 2
    px = []
    for y in range(size):
        for x in range(size):
            if not rounded(x, y, size, size, r):
                px.append(clear)
                continue
            inside_card = inset <= x < size - inset and inset <= y < size - inset
            if inside_card:
                # tray opening: a slot near the middle
                if bar_top - size // 12 <= y <= bar_top + size // 12 and \
                        inset + size // 10 <= x <= size - inset - size // 10:
                    px.append(bg)
                else:
                    px.append(fg)
            else:
                px.append(bg)
    return px


def tray_icon(size):
    """Monochrome template: black glyph on transparent, macOS tints it."""
    fg = (0, 0, 0, 255)
    clear = (0, 0, 0, 0)
    px = []
    pad = size // 6
    for y in range(size):
        for x in range(size):
            # tray outline: bottom box + a slot line
            in_box = pad <= x < size - pad and size // 2 <= y < size - pad
            slot = (size // 2 - size // 12 <= y <= size // 2 + size // 12 and
                    pad + size // 8 <= x <= size - pad - size // 8)
            border = in_box and (x == pad or x == size - pad - 1 or
                                 y == size - pad - 1 or y == size // 2)
            px.append(fg if (border or slot or
                             (in_box and y >= size - pad - 2)) else clear)
    return px


def tray_active_icon(size):
    """The tray glyph plus a filled dot in the top-right — the unseen indicator."""
    px = tray_icon(size)
    fg = (0, 0, 0, 255)
    cx, cy = size - size // 5, size // 5
    rad = max(2, size // 7)
    for y in range(size):
        for x in range(size):
            dx, dy = x - cx, y - cy
            if dx * dx + dy * dy <= rad * rad:
                px[y * size + x] = fg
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
