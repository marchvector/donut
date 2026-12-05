#!/usr/bin/env python3
"""Frame raw store screenshots (#56) at the exact store sizes, with a caption band above.

    python3 -I scripts/store-frame.py [--raw DIR] [--out DIR] [--captions FILE]
                                      [--only PLATFORM[/DEVICE]] [--allow-upscale] [--check]

Reads store/screenshots/raw/<platform>/<device>/<appearance>/NN-name.png (written by
scripts/store-screenshots.sh) and writes store/screenshots/final/<platform>/<device>/<appearance>/NN-name.png.

Store sizes (portrait; a landscape shot gets the same size turned):

| platform/device folder        | size        | listing slot                         |
|-------------------------------|-------------|--------------------------------------|
| ios/<name with "iPad">        | 2064 x 2752 | App Store iPad 13"                   |
| ios/<anything else>           | 1320 x 2868 | App Store iPhone 6.9"                |
| android/phone                 | 1080 x 1920 | Play phone                           |
| android/tablet7               | 1200 x 1920 | Play 7" tablet                       |
| android/tablet10              | 1600 x 2560 | Play 10" tablet                      |

Play's limits are checked on every Android output (each side 320-3840 px, the long side at most
twice the short one). A screenshot is only ever scaled down to fit under its caption: one that
would need scaling up is drawn at its own size, centred, with a warning (--allow-upscale scales it
up instead, still with the warning). Output is deterministic: no timestamps or metadata.

Needs Pillow. `-I` ignores the user site-packages, so install it in a venv and run with that venv:
    python3 -m venv store/.venv && store/.venv/bin/pip install Pillow
    store/.venv/bin/python -I scripts/store-frame.py
`--check` needs no Pillow: it lists what would be written and checks the raw sizes.
"""

import argparse
import json
import os
import struct
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

PLAY_MIN, PLAY_MAX = 320, 3840


def target_size(platform, device):
    """(width, height) portrait, and whether Play's limits apply."""
    if platform == "ios":
        return ((2064, 2752) if "ipad" in device.lower() else (1320, 2868)), False
    if platform == "android":
        sizes = {"phone": (1080, 1920), "tablet7": (1200, 1920), "tablet10": (1600, 2560)}
        if device not in sizes:
            raise ValueError(f"android/{device}: not a known profile ({', '.join(sizes)})")
        return sizes[device], True
    raise ValueError(f"{platform}: not ios or android")


def play_ok(w, h):
    return PLAY_MIN <= min(w, h) and max(w, h) <= PLAY_MAX and max(w, h) <= 2 * min(w, h)


def png_size(path):
    """A PNG's (width, height) from its IHDR, without Pillow."""
    with open(path, "rb") as f:
        head = f.read(24)
    if len(head) < 24 or head[:8] != b"\x89PNG\r\n\x1a\n" or head[12:16] != b"IHDR":
        raise ValueError(f"{path}: not a PNG")
    return struct.unpack(">II", head[16:24])


def hex_rgb(s):
    s = s.lstrip("#")
    return tuple(int(s[i:i + 2], 16) for i in (0, 2, 4))


def find_font(path_hint, size):
    from PIL import ImageFont
    candidates = [path_hint] if path_hint else []
    candidates += [
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/SFNSDisplay.ttf",
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
        "/Library/Fonts/Arial Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/dejavu/DejaVuSans-Bold.ttf",
    ]
    for c in candidates:
        if c and os.path.exists(c):
            try:
                return ImageFont.truetype(c, size)
            except OSError:
                continue
    try:
        return ImageFont.load_default(size=size)  # Pillow >= 10.1: a scalable default
    except TypeError:
        return ImageFont.load_default()


def wrap(draw, text, font, max_w):
    words, lines, line = text.split(), [], ""
    for w in words:
        trial = (line + " " + w).strip()
        if draw.textlength(trial, font=font) <= max_w or not line:
            line = trial
        else:
            lines.append(line)
            line = w
    if line:
        lines.append(line)
    return lines


def caption_lines(draw, text, style, band_h, width):
    """The largest font (from a third of the band down) that fits the text in two lines."""
    max_w = width * (1 - 2 * style["margin"])
    size = int(band_h * 0.34)
    while True:
        font = find_font(style.get("font"), size)
        lines = wrap(draw, text, font, max_w)
        widest = max((draw.textlength(l, font=font) for l in lines), default=0)
        if (len(lines) <= 2 and widest <= max_w) or size <= 12:
            return font, lines, size
        size = int(size * 0.92)


def frame(src, dst, size, caption, look, style, allow_upscale, warn):
    from PIL import Image, ImageDraw

    colors = style[look]
    bg, fg, border = hex_rgb(colors["background"]), hex_rgb(colors["text"]), hex_rgb(colors["border"])
    W, H = size
    canvas = Image.new("RGB", (W, H), bg)
    draw = ImageDraw.Draw(canvas)

    band_h = int(H * style["band"]) if caption else int(H * style["margin"])
    if caption:
        font, lines, fsize = caption_lines(draw, caption, style, band_h, W)
        line_h = int(fsize * 1.2)
        y = (band_h - line_h * len(lines)) // 2 + int(band_h * 0.08)
        for l in lines:
            draw.text((W / 2, y), l, font=font, fill=fg, anchor="ma")
            y += line_h

    shot = Image.open(src).convert("RGB")
    margin = int(min(W, H) * style["margin"])
    avail_w, avail_h = W - 2 * margin, H - band_h - margin
    scale = min(avail_w / shot.width, avail_h / shot.height)
    if scale > 1:
        warn(f"{os.path.relpath(src, ROOT)}: {shot.width}x{shot.height} is smaller than its {avail_w}x{avail_h} slot "
             f"({'scaled up' if allow_upscale else 'drawn at its own size'} x{scale:.2f}; shoot on a bigger device)")
        if not allow_upscale:
            scale = 1
    w, h = max(1, round(shot.width * scale)), max(1, round(shot.height * scale))
    if (w, h) != shot.size:
        shot = shot.resize((w, h), Image.LANCZOS)

    x, y = (W - w) // 2, band_h + (avail_h - h) // 2
    radius = int(min(w, h) * style["corner"])
    mask = Image.new("L", (w, h), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, w - 1, h - 1), radius=radius, fill=255)
    bw = max(2, W // 400)
    draw.rounded_rectangle((x - bw, y - bw, x + w - 1 + bw, y + h - 1 + bw), radius=radius + bw, fill=border)
    canvas.paste(shot, (x, y), mask)

    os.makedirs(os.path.dirname(dst), exist_ok=True)
    canvas.save(dst, "PNG", optimize=False)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--raw", default=os.path.join(ROOT, "store", "screenshots", "raw"))
    ap.add_argument("--out", default=os.path.join(ROOT, "store", "screenshots", "final"))
    ap.add_argument("--captions", default=os.path.join(ROOT, "store", "screenshots", "captions.json"))
    ap.add_argument("--only", help="platform or platform/device, e.g. ios or android/tablet7")
    ap.add_argument("--allow-upscale", action="store_true", help="scale small shots up (still warns)")
    ap.add_argument("--check", action="store_true", help="list what would be written; no Pillow needed")
    a = ap.parse_args()

    with open(a.captions) as f:
        cfg = json.load(f)
    style = {"band": 0.15, "margin": 0.05, "corner": 0.035, "font": None,
             "light": {"background": "#F3EFE6", "text": "#1C1B1F", "border": "#D6D0C4"},
             "dark": {"background": "#141417", "text": "#F3EFE6", "border": "#2E2E34"}}
    style.update(cfg.get("style") or {})
    screens, overrides = cfg.get("screens") or {}, cfg.get("overrides") or {}

    if not a.check:
        try:
            import PIL  # noqa: F401
        except ImportError:
            sys.exit("store-frame.py needs Pillow: python3 -m venv store/.venv && store/.venv/bin/pip install Pillow, "
                     "then store/.venv/bin/python -I scripts/store-frame.py (or --check, which needs none)")

    if not os.path.isdir(a.raw):
        sys.exit(f"no raw shots in {a.raw} (scripts/store-screenshots.sh takes them)")

    warnings, problems, written = [], [], 0
    for platform in sorted(os.listdir(a.raw)):
        pdir = os.path.join(a.raw, platform)
        if not os.path.isdir(pdir):
            continue
        for device in sorted(os.listdir(pdir)):
            ddir = os.path.join(pdir, device)
            if not os.path.isdir(ddir) or (a.only and a.only not in (platform, f"{platform}/{device}")):
                continue
            try:
                (pw, ph), play = target_size(platform, device)
            except ValueError as e:
                problems.append(str(e))
                continue
            for look in sorted(os.listdir(ddir)):
                ldir = os.path.join(ddir, look)
                if not os.path.isdir(ldir):
                    continue
                if look not in ("light", "dark"):
                    problems.append(f"{platform}/{device}/{look}: not light or dark")
                    continue
                for name in sorted(n for n in os.listdir(ldir) if n.endswith(".png")):
                    key = name[:-4]
                    src = os.path.join(ldir, name)
                    dst = os.path.join(a.out, platform, device, look, name)
                    caption = (overrides.get(f"{platform}/{device}") or {}).get(key, screens.get(key))
                    if caption is None:
                        warnings.append(f"{platform}/{device}/{look}/{name}: no caption in {os.path.basename(a.captions)} (framed without one)")
                    try:
                        sw, sh = png_size(src)
                    except ValueError as e:
                        problems.append(str(e))
                        continue
                    size = (ph, pw) if sw > sh else (pw, ph)  # a landscape shot: the size turned
                    if play and not play_ok(*size):
                        problems.append(f"{dst}: {size[0]}x{size[1]} is outside Play's limits")
                        continue
                    rel = os.path.relpath(dst, ROOT)
                    if a.check:
                        print(f"{rel}  {sw}x{sh} -> {size[0]}x{size[1]}  \"{caption or ''}\"")
                        written += 1
                        continue
                    try:
                        frame(src, dst, size, caption, look, style, a.allow_upscale, warnings.append)
                        written += 1
                    except Exception as e:  # one bad shot shouldn't stop the rest
                        problems.append(f"{src}: {e}")

    for w in warnings:
        print("warning: " + w, file=sys.stderr)
    for p in problems:
        print("error: " + p, file=sys.stderr)
    print(f"{'would write' if a.check else 'wrote'} {written} screenshot(s) under {os.path.relpath(a.out, ROOT)}")
    if written == 0 and not problems:
        print(f"no raw shots under {a.raw}", file=sys.stderr)
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()
