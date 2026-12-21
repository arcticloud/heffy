"""How fonts/<family>/web/<family>.woff2 were made from the families' own
variable fonts (google/fonts, SIL OFL 1.1; the licence is OFL.txt next to
each family): the weight axis cut to 400-700, then subset to Latin, Latin-1,
Latin Extended-A, punctuation, the euro, trade mark and arrows, and Cyrillic
where the family has it (Source Sans 3 only), saved as WOFF2. The pages
inline these files (src/ui/page.rs), so they stay small.

A cut is a Modified Version under the OFL, and Source Sans 3 has the Reserved
Font Name 'Source', so its cut is renamed "Heffy Sans Narrow" (family, full
name, PostScript name, unique ID, typographic family). The copyright,
trademark and licence records of the name table stay as they are. The full
TTF files next to the cuts are the published ones, unchanged.

    python web-subset.py <folder with the google/fonts files> <fonts folder>
    python web-subset.py --rename <fonts folder>   (rename existing cuts only)
Needs fonttools and brotli (pip install fonttools brotli).
"""

import io
import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

FAMILIES = {
    "atkinson-hyperlegible": "AtkinsonHyperlegibleNext[wght].ttf",
    "lexend": "Lexend[wght].ttf",
    "source-sans-3": "SourceSans3[wght].ttf",
}
# Families whose licence reserves a name the cut must not carry: new name, reserved name.
RENAMED = {"source-sans-3": ("Heffy Sans Narrow", "Source")}
# Copyright, trademark, licence and licence URL: kept word for word.
KEEP_IDS = {0, 7, 13, 14}
RANGES = [
    (0x20, 0x7E),
    (0xA0, 0x17F),
    (0x2000, 0x206F),
    (0x20AC, 0x20AC),
    (0x2122, 0x2122),
    (0x2190, 0x2193),
    (0x2212, 0x2212),
    (0x2026, 0x2026),
    (0x400, 0x45F),
    (0x490, 0x491),
]


def rename(font, family, reserved):
    """Give the cut its own family name in every naming record, so no name
    the face is known by contains the reserved one."""
    ps = family.replace(" ", "")
    version = font["name"].getDebugName(5) or ""
    version = version.split(";")[0].replace("Version ", "") or "1.0"
    names = {
        1: family,
        2: "Regular",
        3: f"{version};HEFFY;{ps}-Regular",
        4: family,
        6: f"{ps}-Regular",
        16: family,
        17: "Regular",
        25: ps,
    }
    table = font["name"]
    for rec in list(table.names):
        if rec.nameID in names:
            table.setName(names[rec.nameID], rec.nameID, rec.platformID, rec.platEncID, rec.langID)
    for name_id in (21, 22):
        table.removeNames(nameID=name_id)
    for rec in table.names:
        if rec.nameID not in KEEP_IDS:
            assert reserved not in rec.toUnicode(), (rec.nameID, rec.toUnicode())


def cut(src, out):
    for family, name in FAMILIES.items():
        font = TTFont(src / name, lazy=False)
        cmap = font.getBestCmap()
        font = instancer.instantiateVariableFont(font, {"wght": (400, 700)})
        buf = io.BytesIO()
        font.save(buf)
        buf.seek(0)
        font = TTFont(buf, lazy=False)
        unicodes = [c for lo, hi in RANGES for c in range(lo, hi + 1) if c in cmap]
        opts = subset.Options()
        opts.flavor = "woff2"
        opts.layout_features = ["kern", "liga", "calt", "ccmp", "locl", "mark", "mkmk", "tnum", "zero"]
        opts.name_IDs = ["*"]
        opts.notdef_outline = True
        sub = subset.Subsetter(opts)
        sub.populate(unicodes=unicodes)
        sub.subset(font)
        if family in RENAMED:
            rename(font, *RENAMED[family])
        path = out / family / "web" / (family + ".woff2")
        path.parent.mkdir(parents=True, exist_ok=True)
        font.flavor = "woff2"
        font.save(path)
        print(family, path.stat().st_size, "bytes")


def rename_existing(out):
    for family, (new, reserved) in RENAMED.items():
        path = out / family / "web" / (family + ".woff2")
        font = TTFont(path, lazy=False)
        rename(font, new, reserved)
        font.flavor = "woff2"
        font.save(path)
        print(family, "->", new, path.stat().st_size, "bytes")


if __name__ == "__main__":
    if sys.argv[1] == "--rename":
        rename_existing(Path(sys.argv[2]))
    else:
        cut(Path(sys.argv[1]), Path(sys.argv[2]))
