#!/usr/bin/env python3
"""Draws the rf app icon (an original mark: a selection frame with a handle dot) and writes
rf.ico (16/32/48/256 px, PNG-compressed entries), rf-64.rgba (raw 64x64 RGBA, used by the
app for its window icon), rf-256.png (Linux packages) and rf-1024.png (source of the macOS
.icns, made by installer/package-macos.sh). Standard library only. Run: python make_icon.py"""
import struct, sys, zlib
from pathlib import Path

SS = 4  # supersampling per axis


def sd_round_rect(px, py, x0, y0, x1, y1, r):
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    hx, hy = (x1 - x0) / 2 - r, (y1 - y0) / 2 - r
    dx, dy = abs(px - cx) - hx, abs(py - cy) - hy
    ox, oy = max(dx, 0.0), max(dy, 0.0)
    return (ox * ox + oy * oy) ** 0.5 + min(max(dx, dy), 0.0) - r


def lerp(a, b, t):
    return tuple(a[i] + (b[i] - a[i]) * t for i in range(3))


def sample(x, y):
    """Colour (r, g, b, a) in 0..1 at unit-square point (x, y)."""
    if sd_round_rect(x, y, 0.0, 0.0, 1.0, 1.0, 0.22) > 0:
        return (0.0, 0.0, 0.0, 0.0)
    r, g, b = lerp((0.10, 0.13, 0.42), (0.36, 0.25, 0.84), (x + y) / 2)
    col = (r, g, b, 1.0)
    # white selection frame (outline of a rounded rectangle)
    d = sd_round_rect(x, y, 0.22, 0.22, 0.70, 0.70, 0.04)
    if abs(d) <= 0.035:
        col = (0.97, 0.97, 1.0, 1.0)
    # amber handle dot on the frame's lower-right corner, with a dark ring for contrast
    dd = ((x - 0.70) ** 2 + (y - 0.70) ** 2) ** 0.5
    if dd <= 0.15:
        col = (0.12, 0.14, 0.45, 1.0)
    if dd <= 0.115:
        col = (1.0, 0.69, 0.13, 1.0)
    return col


def render(n):
    rows = []
    for j in range(n):
        row = bytearray()
        for i in range(n):
            acc = [0.0, 0.0, 0.0, 0.0]
            for sj in range(SS):
                for si in range(SS):
                    r, g, b, a = sample((i + (si + 0.5) / SS) / n, (j + (sj + 0.5) / SS) / n)
                    acc[0] += r * a; acc[1] += g * a; acc[2] += b * a; acc[3] += a
            cnt = SS * SS
            a = acc[3] / cnt
            if acc[3] > 0:
                rgb = [acc[k] / acc[3] for k in range(3)]  # un-premultiply
            else:
                rgb = [0, 0, 0]
            row += bytes([round(c * 255) for c in rgb] + [round(a * 255)])
        rows.append(bytes(row))
    return rows


def png(n, rows):
    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    raw = b"".join(b"\x00" + r for r in rows)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def ico(images):
    head = struct.pack("<HHH", 0, 1, len(images))
    off = 6 + 16 * len(images)
    entries, blobs = b"", b""
    for n, data in images:
        entries += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(data), off + len(blobs))
        blobs += data
    return head + entries + blobs


def main():
    out = Path(__file__).resolve().parent
    images = [(n, png(n, render(n))) for n in (16, 32, 48, 256)]
    (out / "rf.ico").write_bytes(ico(images))
    (out / "rf-64.rgba").write_bytes(b"".join(render(64)))
    (out / "rf-256.png").write_bytes(images[-1][1])
    (out / "rf-1024.png").write_bytes(png(1024, render(1024)))
    print("wrote", out / "rf.ico", out / "rf-64.rgba", out / "rf-256.png", out / "rf-1024.png")


if __name__ == "__main__":
    sys.exit(main())
