"""Rebuild assets/fonts/*.ttf from the web app's woff2 files.

DirectWrite picks one face per weight, so the web app's unicode-range slices have
to be joined into a single file. Needs `pip install fonttools brotli`; only run it
again when native/web-dist/fonts changes.
"""
import re
from pathlib import Path

from fontTools.ttLib import TTFont, newTable
from fontTools.ttLib.tables._c_m_a_p import CmapSubtable
from fontTools.varLib import instancer

ROOT = Path(__file__).resolve().parents[3]
WEB_FONTS = ROOT / "native/web-dist/fonts"
OUT = ROOT / "native/client-ui/assets/fonts"
FACE = re.compile(
    r"font-family: '(\w+)';.*?font-weight: (\d+)[^;]*;.*?url\(\./(files/[^)]+)\).*?unicode-range: ([^;]+);", re.S
)


def parse_ranges(text):
    points = set()
    for part in text.split(","):
        lo, _, hi = part.strip()[2:].partition("-")
        points.update(range(int(lo, 16), int(hi or lo, 16) + 1))
    return points


def merge(slices):
    fonts = [(TTFont(path), ranges) for path, ranges in slices]
    # The Latin slice carries the kerning and tabular-figure rules, so it is the base.
    base_index = next(i for i, (f, r) in enumerate(fonts) if 0x61 in r and 0x61 in f.getBestCmap())
    base, base_ranges = fonts.pop(base_index)
    cmap = {cp: g for cp, g in base.getBestCmap().items() if cp in base_ranges}
    order = list(base.getGlyphOrder())
    glyf, hmtx = base["glyf"], base["hmtx"]
    for index, (font, ranges) in enumerate(fonts):
        for table in ("fpgm", "prep", "cvt "):
            if (table in font) != (table in base) or (table in font and font[table].compile(font) != base[table].compile(base)):
                raise SystemExit(f"slice {index} has different hinting in {table!r}")
        names = {name: f"s{index}.{name}" for name in font.getGlyphOrder()}
        for name, new_name in names.items():
            glyph = font["glyf"][name]
            if glyph.isComposite():
                for component in glyph.components:
                    component.glyphName = names[component.glyphName]
            glyf.glyphs[new_name] = glyph
            hmtx.metrics[new_name] = font["hmtx"].metrics[name]
            order.append(new_name)
        for cp, name in font.getBestCmap().items():
            if cp in ranges:
                cmap.setdefault(cp, names[name])
    base.setGlyphOrder(order)
    glyf.setGlyphOrder(order)
    table = newTable("cmap")
    table.tableVersion = 0
    table.tables = []
    for encoding, fmt, limit in ((1, 4, 0xFFFF), (10, 12, 0x10FFFF)):
        sub = CmapSubtable.newSubtable(fmt)
        sub.platformID, sub.platEncID, sub.language = 3, encoding, 0
        sub.cmap = {cp: g for cp, g in cmap.items() if cp <= limit}
        table.tables.append(sub)
    base["cmap"] = table
    base["post"].formatType = 3.0
    base["maxp"].numGlyphs = len(order)
    return base


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    slices = {}
    for family, weight, file, ranges in FACE.findall((WEB_FONTS / "fonts.css").read_text("utf-8")):
        slices.setdefault((family, int(weight)), []).append((WEB_FONTS / file, parse_ranges(ranges)))
    for (family, weight), parts in slices.items():
        font = merge(parts)
        font["OS/2"].usWeightClass = weight
        font.flavor = None  # the source is woff2; DirectWrite only loads plain sfnt data
        font.save(OUT / f"{family}-{weight}.ttf")
    mono = TTFont(WEB_FONTS / "files/jetbrains-mono-latin-wght-normal.woff2")
    for weight in (400, 700):
        face = instancer.instantiateVariableFont(mono if weight == 700 else TTFont(mono.reader.file.name), {"wght": weight}, updateFontNames=True)
        face["OS/2"].usWeightClass = weight
        face.flavor = None
        face.save(OUT / f"JetBrainsMono-{weight}.ttf")


main()
