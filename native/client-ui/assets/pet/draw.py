"""Draws the desk pet: Clawd, the mascot of Claude Code, as non-commercial fan art.

The character belongs to Anthropic (see NOTICE.md). Every picture here is drawn by this script.

Writes `pet.png`, every distinct picture side by side, and `pet.json`, the order and time in
milliseconds of the pictures of each clip. Needs Pillow.

    python draw.py                    write both files
    python draw.py --preview FOLDER   also write a contact sheet and a GIF of every clip

The feet stand on the lowest row.
"""

import json
import math
import sys
from pathlib import Path

from PIL import Image

W, H = 50, 44
COLUMNS = 12
GROUND = H

BODY = (217, 119, 87, 255)
SHADE = (190, 97, 68, 255)
EYE = (28, 24, 23, 255)
STEEL = (148, 156, 170, 255)
STEEL_LIGHT = (196, 203, 214, 255)
STEEL_DARK = (98, 106, 122, 255)
CREAM = (240, 234, 224, 255)
CREAM_DARK = (186, 176, 164, 255)
AMBER = (250, 190, 80, 255)
RED = (238, 92, 92, 255)
MINT = (92, 204, 148, 255)
BLUE = (104, 168, 240, 255)


class Canvas:
    def __init__(self):
        self.im = Image.new("RGBA", (W, H))

    def rect(self, x, y, w, h, color):
        for j in range(max(0, y), min(H, y + h)):
            for i in range(max(0, x), min(W, x + w)):
                self.im.putpixel((i, j), color)

    def rows(self, x, y, text, color):
        for j, line in enumerate(text.split("/")):
            for i, c in enumerate(line):
                if c == "#":
                    self.rect(x + i, y + j, 1, 1, color)


# --- Clawd --------------------------------------------------------------------------------------

LEGS = (13, 18, 29, 34)


def eyes(c, x, y, kind, look):
    """Both eyes around the middle `x`. `look` moves them sideways and down."""
    for side, ex in ((-1, x - 9), (1, x + 6)):
        ex, ey = ex + look[0], y + look[1]
        if kind == "open":
            c.rect(ex, ey, 3, 5, EYE)
        elif kind == "wide":
            c.rect(ex - (side < 0), ey - 1, 4, 7, EYE)
            c.rect(ex + (side > 0), ey, 1, 2, CREAM)
        elif kind == "half":
            c.rect(ex, ey + 2, 3, 3, EYE)
        elif kind == "shut":
            c.rect(ex - 1, ey + 3, 5, 1, EYE)
        elif kind == "happy":
            c.rows(ex - 1, ey + 1, ".###./##.##/#...#", EYE)
        elif kind == "cross":
            c.rows(ex - 1, ey, "#...#/.#.#./..#../.#.#./#...#", EYE)


def figure(squash=0, lift=0, dx=0, look=(0, 0), eye="open", arms=(0, 0), reach=(0, 0), legs=((0, 0),) * 4, leg=6, behind=None, extra=None):
    """One picture. `squash` makes the body lower and wider, or taller below 0. `arms` and `reach` move
    the left and right arm down and outwards, and each of `legs` is how far a foot moves sideways and up."""
    c = Canvas()
    if behind:
        behind(c)
    wide = max(0, squash) // 2
    height = 18 - squash
    bottom = GROUND - leg - lift
    top = bottom - height
    x, w = 11 + dx - wide, 28 + 2 * wide
    for at, (sx, up) in zip(LEGS, legs):
        spread = -wide if at < 25 else wide
        c.rect(at + dx + sx + spread, bottom, 3, max(0, leg - up), BODY)
    for side in (0, 1):
        ay = top + 7 + arms[side]
        long = 5 + reach[side]
        c.rect(x - long if side == 0 else x + w, ay, long, 5, BODY)
    c.rect(x, top, w, height, BODY)
    c.rect(x, bottom - 1, w, 1, SHADE)
    eyes(c, 25 + dx, top + 5, eye, look)
    if extra:
        extra(c)
    return c.im


# --- Things around Clawd ------------------------------------------------------------------------


def laptop(step):
    def draw(c):
        y = GROUND - 12
        c.rect(14, y, 22, 10, STEEL_DARK)
        c.rect(15, y + 1, 20, 8, STEEL)
        c.rect(15, y + 1, 20, 1, STEEL_LIGHT)
        c.rect(24, y + 4, 2, 2, STEEL_LIGHT)
        c.rect(11, GROUND - 2, 28, 2, STEEL_LIGHT)
        c.rect(11, GROUND - 1, 28, 1, STEEL_DARK)
        # Code floats off the screen.
        for i, (x, color) in enumerate(((3, MINT), (42, BLUE), (6, AMBER), (39, MINT))):
            at = (step + i * 4) % 16
            if at < 10:
                c.rect(x, 20 - at * 2, [4, 6, 3, 5][i], 2, color)

    return draw


def thought(step):
    def draw(c):
        at = step % 12
        for i, (x, y, s) in enumerate(((39, 13, 2), (42, 9, 3))):
            if at > i:
                c.rect(x, y, s, s, CREAM_DARK)
        if at > 2:
            c.rect(33, 0, 16, 8, CREAM_DARK)
            c.rect(34, 1, 14, 6, CREAM)
            for k in range(3):
                if at > 3 + k:
                    c.rect(36 + k * 4, 3, 2, 2, BODY)

    return draw


def bubble(step):
    def draw(c):
        y = step % 2
        c.rect(40, y, 9, 13, AMBER)
        c.rect(40, y + 13, 3, 2, AMBER)
        c.rect(43, y + 2, 3, 6, EYE)
        c.rect(43, y + 9, 3, 2, EYE)

    return draw


HEART = ".#.#./#####/#####/.###./..#.."


def hearts(step):
    def draw(c):
        for i, x in enumerate((3, 42, 1, 44)):
            at = (step - i * 3) % 12
            if at < 7:
                c.rows(x + at % 2, 17 - at * 2, HEART, RED)

    return draw


def stars(step):
    def draw(c):
        for i in range(3):
            a = math.tau * (step / 12 + i / 3)
            c.rows(round(25 + 13 * math.cos(a)) - 2, round(12 + 3 * math.sin(a)) - 2, "..#../.###./#####/.###./..#..", AMBER)

    return draw


def zzz(step):
    def draw(c):
        for i in range(2):
            at = (step + i * 6) % 12
            size = "###/.#./###" if at < 4 else "####/..#./.#../####" if at < 8 else "#####/...#./..#../.#.../#####"
            c.rows(36 + at // 2 + at % 2, 24 - at * 2, size, BLUE)

    return draw


# --- The clips ----------------------------------------------------------------------------------


def idle():
    out = []
    for i in range(12):
        look = (-3, 0) if i in (5, 6) else (3, 0) if i in (8, 9) else (0, 0)
        pose = dict(squash=i % 2, look=look, arms=(0, 0))
        if i in (3, 7, 11):
            out += [(figure(**pose, eye="half"), 50), (figure(**pose, eye="shut"), 90), (figure(**pose, eye="half"), 50), (figure(**pose), 370)]
        else:
            out.append((figure(**pose), 560))
    return out


def work():
    out = []
    for i in range(16):
        left = i % 2 == 0
        look = (-1 if i % 8 < 4 else 1, -1 - i // 2 % 2)
        c = figure(
            squash=i // 2 % 2, leg=6, look=look, eye="shut" if i == 13 else "open",
            arms=(5 if left else 2, 2 if left else 5), extra=laptop(i),
        )
        out.append((c, 110))
    return out


def think():
    out = []
    for i in range(12):
        side = 2 if i < 8 else -2
        out.append((
            figure(
                squash=i // 2 % 2, look=(side, -2), eye="shut" if i == 7 else "open", arms=(1, -2 - i // 2 % 2),
                legs=((0, 0), (0, 0), (0, 0), (0, 2 if i % 4 < 2 else 0)), extra=thought(i),
            ),
            230,
        ))
    return out


def alert():
    out = []
    for i in range(16):
        hop = [0, 3, 5, 5, 3, 0, 0, 0][i % 8]
        swing = [-4, -7, -9, -7][i % 4]
        out.append((
            figure(
                squash=2 if i % 8 in (0, 5) else -1 if hop else 0, lift=hop, arms=(swing, -11 - swing), eye="wide" if i < 12 else "open",
                reach=(1, 1), extra=bubble(i // 3),
            ),
            90,
        ))
    return out


def happy():
    out = []
    path = [(0, 2), (0, 4), (4, -2), (8, -2), (10, 0), (10, 0), (8, 0), (4, -1), (0, 4), (0, 1)]
    for turn in range(2):
        for i, (lift, squash) in enumerate(path):
            air = lift > 0
            out.append((
                figure(
                    squash=squash, lift=lift, eye="happy", arms=(-8, -8) if air else (-2, -2), reach=(1, 1) if air else (0, 0),
                    legs=((-1, 1), (0, 2), (0, 2), (1, 1)) if air else ((0, 0),) * 4, extra=hearts(i + turn * 10),
                ),
                75,
            ))
    return out


def error():
    out = []
    for i in range(12):
        sway = [0, 1, 1, 0, -1, -1][i % 6]
        out.append((figure(squash=3, dx=sway, eye="cross", arms=(4, 4), leg=5, legs=((-1, 0), (-1, 0), (1, 0), (1, 0)), extra=stars(i)), 120))
    return out


def sleep():
    return [
        (figure(eye="half"), 500),
        (figure(eye="half", squash=-2, arms=(-9, -9), reach=(1, 1)), 260),
        (figure(eye="shut", squash=-3, arms=(-10, -10), reach=(1, 1)), 620),
        (figure(eye="shut", squash=1, arms=(1, 1)), 260),
        (figure(eye="shut", squash=3, leg=4, arms=(3, 3)), 120),
        (figure(eye="shut", squash=5, leg=2, arms=(4, 4)), 120),
    ]


def doze():
    out = []
    for i in range(12):
        breath = [6, 6, 6, 5, 5, 5][i % 6]
        out.append((figure(eye="shut", squash=breath, leg=0, arms=(11 - breath, 11 - breath), extra=zzz(i)), 300))
    return out


def walk():
    out = []
    swing = [(-2, 0), (-1, 2), (1, 2), (2, 0), (1, 0), (-1, 0)]
    for i in range(6):
        legs = tuple(swing[(i + o) % 6] for o in (0, 3, 0, 3))
        out.append((figure(squash=i % 3 == 0, lift=0, look=(3, 0), arms=(i % 3 - 1, 1 - i % 3), legs=legs), 75))
    return out


def held():
    out = []
    for i in range(8):
        k = [0, 1, 2, 1, 0, -1, -2, -1][i]
        out.append((
            figure(squash=-2, lift=3, eye="wide", arms=(-8 + k, -8 - k), reach=(1, 1), legs=((k, 0), (k // 2, 1), (k // 2, 1), (k, 0))),
            75,
        ))
    return out


CLIPS = dict(idle=idle, work=work, think=think, alert=alert, happy=happy, error=error, sleep=sleep, doze=doze, walk=walk, held=held)


def main():
    clips = {name: make() for name, make in CLIPS.items()}
    frames, known, order = [], {}, {}
    for name, pictures in clips.items():
        order[name] = []
        for im, ms in pictures:
            key = im.tobytes()
            if key not in known:
                known[key] = len(frames)
                frames.append(im)
            order[name].append([known[key], ms])
    sheet = Image.new("RGBA", (COLUMNS * W, math.ceil(len(frames) / COLUMNS) * H))
    for i, im in enumerate(frames):
        sheet.paste(im, (i % COLUMNS * W, i // COLUMNS * H))
    here = Path(__file__).parent
    sheet.save(here / "pet.png", optimize=True)
    lines = ",\n".join(f'    "{name}": {json.dumps(steps)}' for name, steps in order.items())
    (here / "pet.json").write_text(f'{{\n  "width": {W},\n  "height": {H},\n  "clips": {{\n{lines}\n  }}\n}}\n', "utf-8", newline="\n")
    print(len(frames), "pictures,", (here / "pet.png").stat().st_size, "bytes")

    if "--preview" in sys.argv:
        out = Path(sys.argv[sys.argv.index("--preview") + 1])
        out.mkdir(parents=True, exist_ok=True)
        preview(clips, out)


def preview(clips, out):
    zoom, most = 4, 6
    board = Image.new("RGB", (most * W * zoom, len(clips) * H * zoom), "white")
    for row, (name, pictures) in enumerate(clips.items()):
        ground = (255, 255, 255) if row % 2 == 0 else (23, 25, 30)
        big = []
        for im, _ in pictures:
            page = Image.new("RGBA", im.size, ground)
            page.alpha_composite(im)
            big.append(page.convert("RGB").resize((W * zoom, H * zoom), Image.NEAREST))
        for i in range(most):
            board.paste(big[i * len(big) // most], (i * W * zoom, row * H * zoom))
        big[0].save(out / f"{name}.gif", save_all=True, append_images=big[1:], duration=[ms for _, ms in pictures], loop=0)
    board.save(out / "sheet.png")


main()
