"""Cut the installer's fonts down to the characters its window can show.

The full faces are 12 MB each, too much for a small installer. Run it again when a test says a
character is missing: `uv run --with fonttools native/desktop/scripts/build_setup_fonts.py`.
"""
from pathlib import Path

from fontTools import subset

DESKTOP = Path(__file__).resolve().parents[1]
FULL = DESKTOP.parent / "client-ui/assets/fonts"
OUT = DESKTOP / "assets/setup"

texts = "".join(p.read_text("utf-8") for p in sorted((DESKTOP / "src/installer").glob("*.rs")))
characters = sorted({c for c in texts if c > "~"} | {chr(c) for c in range(0x20, 0x7F)})
OUT.mkdir(parents=True, exist_ok=True)
(OUT / "characters.txt").write_text("".join(characters), "utf-8", newline="")
for weight in (400, 500, 600):
    options = subset.Options(layout_features=["*"], name_IDs=["*"], notdef_outline=True)
    font = subset.load_font(FULL / f"SweiInter-{weight}.ttf", options)
    cutter = subset.Subsetter(options)
    cutter.populate(unicodes=[ord(c) for c in characters])
    cutter.subset(font)
    font.save(OUT / f"SweiInter-{weight}.ttf")
