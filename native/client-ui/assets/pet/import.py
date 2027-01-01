"""Turns the animated pictures of https://github.com/abderrahimghazali/clawd-pet into `pet.json`.

    python import.py <folder with the clawd-*.svg files>

The pictures are rectangles moved by CSS. Each becomes a list of shapes, and each shape lists the
motions that carry it, from the outside in. `scenes.rs` plays them.
"""

import json
import pathlib
import re
import sys
import xml.etree.ElementTree as ET

# When each picture is shown. A list is played in turn.
ACTS = {
    "idle": ["idle-living"],
    "pastime": [
        "coffee", "reading", "music", "gaming", "yoga", "painting", "meditating", "gardening", "eating",
        "ice-cream", "skateboard", "telescope", "camping", "podcast", "photography", "lifting", "astronaut",
        "drumming", "bowling", "dj", "singing", "umbrella", "crafting",
    ],
    "think": ["working-thinking", "working-planning", "working-rubber-duck", "idea", "working-wizard"],
    "subagents": ["working-subagents", "working-conducting", "working-juggling", "working-meeting", "working-pairing"],
    "read": ["searching", "studying", "detective", "working-reviewing"],
    "edit": ["working-typing", "coding", "working-building", "construction"],
    "run": ["working-tool-calling", "working-testing", "working-pushing", "loading", "working-sweeping"],
    "browse": ["downloading", "flying", "driving", "working-beacon"],
    "reply": ["working-streaming", "working-typing", "mail"],
    "work": ["working-typing", "working-carrying", "working-debugger", "chef", "magic", "working-merging"],
    "ask": ["working-awaiting-approval", "notification", "waving"],
    "done": ["success", "celebrating", "trophy", "dancing", "clapping", "star", "flexing", "rocket", "shipping"],
    "fail": ["error", "crying", "facepalm", "dizzy", "sad", "working-overheated"],
    "tired": ["battery-low"],
    "stopped": ["shrug"],
    "greet": [
        "happy", "love", "waving", "laughing", "cool", "embarrassed", "superhero", "ninja", "king", "pirate", "gift",
        "rainbow", "mindblown", "smile",
    ],
    "yawn": ["yawning"],
    "sleep": ["sleeping"],
    "walk": ["running"],
    "held": ["surprised", "scared"],
    "offline": ["disconnected"],
    "new-year": ["new-year"],
    "valentine": ["valentine"],
    "halloween": ["halloween"],
    "christmas": ["christmas"],
}

NUMBER = re.compile(r"-?(?:\d+\.?\d*|\.\d+)")
EASES = {
    "linear": [],
    "ease": [0.25, 0.1, 0.25, 1],
    "ease-in": [0.42, 0, 1, 1],
    "ease-out": [0, 0, 0.58, 1],
    "ease-in-out": [0.42, 0, 0.58, 1],
}
STILL = {"t": [0, 0], "r": [0], "s": [1, 1], "k": [0]}
# A digit of the small letters that the pictures of sleep are written with.
LETTER_Z = [(0, 0, 3, 1), (1, 1, 1, 1), (0, 2, 3, 1)]


def numbers(text):
    return [float(n) for n in NUMBER.findall(text)]


def rules(css):
    """Pairs of a selector and what stands in its braces."""
    at = 0
    while (start := css.find("{", at)) >= 0:
        depth, end = 1, start + 1
        while depth:
            depth += {"{": 1, "}": -1}.get(css[end], 0)
            end += 1
        yield css[at:start].strip(), css[start + 1 : end - 1]
        at = end


def declarations(text):
    pairs = (part.split(":", 1) for part in text.split(";") if ":" in part)
    return {name.strip(): value.strip() for name, value in pairs}


def transform(text, variables):
    """Steps in the order they are written, such as [("t", [1, 0]), ("r", [20])]."""
    text = re.sub(r"var\((--\w+)\)", lambda m: variables[m[1]], text)
    steps = []
    for name, inside in re.findall(r"(\w+)\(([^)]*)\)", text):
        n = numbers(inside)
        if name == "rotate" and len(n) == 3:
            steps += [("t", n[1:]), ("r", n[:1]), ("t", [-n[1], -n[2]])]
            continue
        steps.append({
            "translate": lambda: ("t", (n + [0])[:2]),
            "translateX": lambda: ("t", [n[0], 0]),
            "translateY": lambda: ("t", [0, n[0]]),
            "rotate": lambda: ("r", n),
            "scale": lambda: ("s", (n * 2)[:2]),
            "scaleX": lambda: ("s", [n[0], 1]),
            "scaleY": lambda: ("s", [1, n[0]]),
            "skewX": lambda: ("k", n),
        }[name]())
    return steps


def color(text):
    digits = text.strip().lstrip("#")
    if len(digits) == 3:
        digits = "".join(d * 2 for d in digits)
    assert re.fullmatch("[0-9A-Fa-f]{6}", digits), text
    return int(digits, 16)


def tidy(value):
    value = round(float(value), 4)
    return int(value) if value == int(value) else value


def track(frames, name, base, read):
    """[time, values...] for one property, with both ends filled in."""
    keys = sorted((at, read(frame[name])) for at, frame in frames.items() if name in frame)
    if not keys:
        return None
    if keys[0][0] > 0:
        keys.insert(0, (0, base))
    if keys[-1][0] < 1:
        keys.append((1, base))
    return [[tidy(at), *map(tidy, values)] for at, values in keys]


class Picture:
    def __init__(self, path):
        root = ET.parse(path).getroot()
        for node in root.iter():
            node.tag = node.tag.split("}")[-1]
        self.styles, self.frames, self.motions, self.shapes = {}, {}, [], []
        css = re.sub(r"/\*.*?\*/", "", "".join(style.text for style in root.iter("style")), flags=re.S)
        for selector, inside in rules(css):
            if selector.startswith("@keyframes"):
                frames = self.frames.setdefault(selector.split()[1], {})
                for times, frame in rules(inside):
                    for time in times.split(","):
                        at = {"from": 0.0, "to": 1.0}.get(time.strip())
                        at = float(time.strip().rstrip("%")) / 100 if at is None else at
                        frames.setdefault(at, {}).update(declarations(frame))
            else:
                for name in selector.split(","):
                    self.styles.setdefault(name.strip().removeprefix("."), {}).update(declarations(inside))
        self.walk(root, [], {"fill": "#000"})

    def style(self, node):
        style = {}
        for name in node.get("class", "").split():
            style.update(self.styles.get(name, {}))
        style.update(declarations(node.get("style", "")))
        return style

    def motion(self, **values):
        motion = {name: value for name, value in values.items() if value not in (None, [], 0, "")}
        if motion not in self.motions:
            self.motions.append(motion)
        return self.motions.index(motion)

    def moves(self, node, style, paint):
        """The motions of one element, and its paint if that stays the same."""
        box = [float(node.get(name, 0)) for name in ("x", "y", "width", "height")]
        origin = [tidy(n) for n in numbers(style.get("transform-origin", ""))]
        if style.get("transform-box") == "fill-box":
            assert style["transform-origin"] == "top center"
            origin = [box[0] + box[2] / 2, box[1]]
        opacity = float(style.get("opacity", node.get("opacity", 1)))
        moves = []
        if static := transform(style.get("transform", node.get("transform", "")), {}):
            order = "".join(kind for kind, _ in static)
            moves.append(self.motion(time=1, order=order, move=[[0, *map(tidy, sum((n for _, n in static), []))]]))
        if "animation" not in style:
            return moves, opacity
        # Its functions have spaces of their own.
        words = re.findall(r"[\w.-]+(?:\([^)]*\))?", style["animation"])
        name = next(word for word in words if word in self.frames)
        times = [float(word[:-1]) for word in words if re.fullmatch(r"-?[\d.]+s", word)]
        ease = next((EASES[word] for word in words if word in EASES), EASES["ease"])
        for word in words:
            if word.startswith("cubic-bezier"):
                ease = numbers(word)
            elif word.startswith("steps"):
                ease = numbers(word)[:1]
        delay = float(style["animation-delay"].rstrip("s")) if "animation-delay" in style else (times + [0])[1]
        frames = self.frames[name]
        shared = dict(
            time=times[0], delay=tidy(delay), ease=[tidy(n) for n in ease],
            turn={"alternate": 1, "alternate-reverse": 2, "reverse": 3}.get(
                next((word for word in words if word in ("alternate", "alternate-reverse", "reverse")), ""), 0),
        )
        # Every key has to take the same steps to be mixed with the next.
        read = {at: transform(frame["transform"], style) for at, frame in frames.items() if "transform" in frame}
        order = max(("".join(kind for kind, _ in steps) for steps in read.values()), key=len, default="")
        def fill_in(steps):
            steps, values = list(steps), []
            for kind in order:
                values += steps.pop(0)[1] if steps and steps[0][0] == kind else STILL[kind]
            assert not steps, (order, steps)
            return values
        move = track({at: {"move": steps} for at, steps in read.items()}, "move", fill_in([]), fill_in)
        fade = track(frames, "opacity", [opacity], numbers)
        tint = track(frames, "fill", [color(paint["fill"])] if paint["fill"] != "none" else [0], lambda text: [color(text)])
        if move or fade or tint:
            moves.append(self.motion(**shared, origin=origin if move else None, order=order, move=move, fade=fade, tint=tint))
        for side, full, along in (("width", box[2], 0), ("height", box[3], 1)):
            # Has no effect on a group.
            size = node.tag == "rect" and track(frames, side, [1, 1], lambda text: [numbers(text)[0] / full if i == along else 1 for i in (0, 1)])
            if size:
                moves.append(self.motion(**shared, origin=[tidy(n) for n in box[:2]], order="s", move=size))
        return moves, 1 if fade else opacity

    def walk(self, node, motions, paint):
        if node.tag in ("defs", "style"):
            return
        style = self.style(node)
        paint = {**paint, **{k: v for k, v in node.attrib.items() if k in ("fill", "stroke", "stroke-width", "font-size")}}
        moves, opacity = self.moves(node, style, paint)
        motions = motions + moves
        paint["opacity"] = paint.get("opacity", 1) * opacity
        for at in self.outlines(node, paint):
            outline = at.pop("color")
            if paint["opacity"] > 0:
                shape = {"at": [tidy(n) for n in at["at"]], "color": outline, "motions": motions}
                if paint["opacity"] < 1:
                    shape["opacity"] = tidy(paint["opacity"])
                self.shapes.append(shape)
        for child in node:
            self.walk(child, motions, paint)

    def outlines(self, node, paint):
        """Rectangles as x, y, width and height; other shapes as their corners."""
        if node.tag == "polygon":
            return [{"at": numbers(node.get("points")), "color": color(paint["fill"])}]
        if node.tag == "text":
            assert node.text == "Z"
            cell = float(paint["font-size"]) / 4
            x, y = float(node.get("x")), float(node.get("y")) - cell * 3
            return [{"at": [x + a * cell, y + b * cell, c * cell, d * cell], "color": color(paint["fill"])} for a, b, c, d in LETTER_Z]
        if node.tag != "rect":
            assert node.tag in ("svg", "g"), node.tag
            return []
        x, y, w, h = (float(node.get(name, 0)) for name in ("x", "y", "width", "height"))
        found = [] if paint["fill"] == "none" else [{"at": [x, y, w, h], "color": color(paint["fill"])}]
        if paint.get("stroke", "none") != "none":
            line, half = float(paint["stroke-width"]), float(paint["stroke-width"]) / 2
            found += [
                {"at": at, "color": color(paint["stroke"])}
                for at in (
                    [x - half, y - half, w + line, line], [x - half, y + h - half, w + line, line],
                    [x - half, y + half, line, h - line], [x + w - half, y + half, line, h - line],
                )
            ]
        return found


def main(folder):
    names = sorted({name for act in ACTS.values() for name in act})
    scenes = {}
    for name in names:
        picture = Picture(pathlib.Path(folder) / f"clawd-{name}.svg")
        scenes[name] = {"motions": picture.motions, "shapes": picture.shapes}
    text = json.dumps({"acts": ACTS, "scenes": scenes}, separators=(",", ":"))
    # A scene per line, so that changes can be read.
    text = re.sub(r'("[\w-]+":\{"motions")', r"\n\1", text)
    pathlib.Path(__file__).with_name("pet.json").write_text(text + "\n", encoding="utf-8", newline="\n")
    print(len(names), "scenes,", len(text), "bytes")


if __name__ == "__main__":
    main(sys.argv[1])
