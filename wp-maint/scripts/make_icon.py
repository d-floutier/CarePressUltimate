#!/usr/bin/env python3
"""
Generate WP Maint icon: WordPress blue rounded-rect background
with a stylised 'W' and a small wrench badge.
Output: src-tauri/icons/icon.png  (512×512 RGBA)
"""

import math
import struct
import zlib
from pathlib import Path

try:
    from PIL import Image, ImageDraw, ImageFont
except ImportError:
    raise SystemExit("Run: pip3 install Pillow --break-system-packages")

SIZE = 512
RADIUS = 96  # corner radius for the macOS-icon rounded square


def rounded_rect_mask(size: int, radius: int) -> Image.Image:
    mask = Image.new("L", (size, size), 0)
    d = ImageDraw.Draw(mask)
    d.rounded_rectangle([(0, 0), (size - 1, size - 1)], radius=radius, fill=255)
    return mask


def make_icon(size: int) -> Image.Image:
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)

    # Scale factor relative to 512
    s = size / 512

    # Background gradient-ish: deep WordPress blue
    bg_color = (17, 93, 142)       # #115D8E  — dark WP blue
    hl_color = (31, 120, 180)      # #1F78B4  — lighter highlight

    # Draw background rounded rect
    r = int(RADIUS * s)
    draw.rounded_rectangle([(0, 0), (size - 1, size - 1)], radius=r, fill=bg_color)

    # Subtle radial highlight (top-center white glow)
    overlay = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    od = ImageDraw.Draw(overlay)
    cx, cy = size // 2, int(size * 0.15)
    for rad in range(int(size * 0.6), 0, -4):
        alpha = int(35 * (1 - rad / (size * 0.6)))
        od.ellipse(
            [(cx - rad, cy - rad), (cx + rad, cy + rad)],
            fill=(255, 255, 255, max(0, alpha)),
        )
    img = Image.alpha_composite(img, overlay)
    draw = ImageDraw.Draw(img)

    # ── Draw "W" glyph manually using bezier-like polygon ──────────────────
    # Centered, occupies roughly 55% of the icon width
    pad = int(size * 0.18)
    w_width = size - 2 * pad
    w_height = int(w_width * 0.72)
    top = (size - w_height) // 2 - int(size * 0.04)
    bot = top + w_height
    left = pad
    right = left + w_width
    mid_x = (left + right) // 2
    stroke = max(4, int(size * 0.085))  # thickness of each W stroke

    # W is composed of 5 vertical bars connected by diagonals
    # We draw it as filled polygons:
    # Left outer leg, left inner valley, middle peak, right inner valley, right outer leg
    q1 = left + w_width // 4
    q3 = left + 3 * w_width // 4
    valley_y = top + int(w_height * 0.55)  # valley bottom
    mid_peak_y = top + int(w_height * 0.30)  # center peak top

    # Build W outline as one polygon (white)
    half_s = stroke // 2
    color = (255, 255, 255, 255)

    # Left leg: top-left down to bottom-left
    pts_left = [
        (left, top),
        (left + stroke, top),
        (q1 + half_s, bot),
        (q1 - half_s, bot),
    ]
    draw.polygon(pts_left, fill=color)

    # Right leg (mirror)
    pts_right = [
        (right - stroke, top),
        (right, top),
        (q3 + half_s, bot),
        (q3 - half_s, bot),
    ]
    draw.polygon(pts_right, fill=color)

    # Left-center stroke (from q1 bottom up to center peak)
    pts_lc = [
        (q1 - half_s, bot),
        (q1 + half_s, bot),
        (mid_x + half_s, mid_peak_y),
        (mid_x - half_s, mid_peak_y),
    ]
    draw.polygon(pts_lc, fill=color)

    # Right-center stroke (from center peak down to q3 bottom)
    pts_rc = [
        (mid_x - half_s, mid_peak_y),
        (mid_x + half_s, mid_peak_y),
        (q3 + half_s, bot),
        (q3 - half_s, bot),
    ]
    draw.polygon(pts_rc, fill=color)

    # ── Circle border (WordPress-logo style ring) ──────────────────────────
    ring_r = int(size * 0.44)
    ring_w = max(3, int(size * 0.03))
    cx2 = size // 2
    cy2 = size // 2 - int(size * 0.02)
    draw.ellipse(
        [(cx2 - ring_r, cy2 - ring_r), (cx2 + ring_r, cy2 + ring_r)],
        outline=(255, 255, 255, 180),
        width=ring_w,
    )

    # ── Small wrench badge (bottom-right) ─────────────────────────────────
    bx = int(size * 0.72)
    by = int(size * 0.68)
    br = int(size * 0.145)

    # Badge background circle (orange)
    draw.ellipse(
        [(bx - br, by - br), (bx + br, by + br)],
        fill=(240, 120, 30),
    )
    # Wrench shape: simplified — two circles + rotated rect
    ws = int(br * 0.55)  # wrench scale
    angle = math.radians(45)

    def rot(px, py, cx, cy, a):
        dx, dy = px - cx, py - cy
        return cx + dx * math.cos(a) - dy * math.sin(a), cy + dx * math.sin(a) + dy * math.cos(a)

    ww = max(2, int(br * 0.28))  # wrench handle width
    wl = int(br * 0.9)           # wrench handle length
    # Handle (rotated rectangle)
    handle = [
        (-ww, -wl // 2),
        (ww, -wl // 2),
        (ww, wl // 2),
        (-ww, wl // 2),
    ]
    handle_pts = [rot(bx + p[0], by + p[1], bx, by, angle) for p in handle]
    draw.polygon(handle_pts, fill=(255, 255, 255))
    # Head circles
    for ox, oy in [(-ws, -ws), (ws, ws)]:
        hcx, hcy = rot(bx + ox, by + oy, bx, by, angle)
        hr = max(2, int(br * 0.28))
        draw.ellipse([(hcx - hr, hcy - hr), (hcx + hr, hcy + hr)], fill=(255, 255, 255))
        # Hollow centre
        draw.ellipse(
            [(hcx - hr // 2, hcy - hr // 2), (hcx + hr // 2, hcy + hr // 2)],
            fill=(240, 120, 30),
        )

    # Apply rounded-rect mask for final macOS shape
    mask = rounded_rect_mask(size, r)
    img.putalpha(mask)

    return img


if __name__ == "__main__":
    out_dir = Path(__file__).parent.parent / "src-tauri" / "icons"
    out_dir.mkdir(parents=True, exist_ok=True)

    icon = make_icon(SIZE)
    icon.save(out_dir / "icon.png")
    print(f"Saved {out_dir / 'icon.png'} ({SIZE}x{SIZE})")

    # Also save the other needed sizes
    for w, h, name in [
        (32, 32, "32x32.png"),
        (128, 128, "128x128.png"),
        (256, 256, "128x128@2x.png"),
    ]:
        resized = make_icon(max(w, h)).resize((w, h), Image.LANCZOS)
        resized.save(out_dir / name)
        print(f"Saved {name}")

    print("Done. Run `cargo tauri icon src-tauri/icons/icon.png` to regenerate .icns / .ico")
