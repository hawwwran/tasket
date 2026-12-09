"""The extension's fonts: the app's Roboto files, cut down to the Latin ranges and packed
as WOFF2 into public/fonts. Run it when the app's fonts change:

    python3 scripts/fonts.py

Needs fontTools and brotli. The licence that goes out with the files is copied beside them.
"""

import shutil
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

APP_FONTS = Path(__file__).parent / "../../crates/tasket-app/fonts"
OUT = Path(__file__).parent / "../public/fonts"
FILES = ["Roboto-Regular", "Roboto-Medium", "Roboto-Bold", "RobotoMono-Regular"]
# Basic Latin, Latin-1, Latin Extended-A, and the punctuation and arrows text uses.
RANGES = "U+0020-007E,U+00A0-017F,U+2010-2027,U+2030-203A,U+20AC,U+2122,U+2190-2193,U+2212"


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    for name in FILES:
        options = subset.Options()
        options.flavor = "woff2"
        options.layout_features = ["kern", "liga", "tnum", "locl", "ccmp", "mark", "mkmk"]
        font = TTFont(APP_FONTS / f"{name}.ttf")
        cut = subset.Subsetter(options)
        cut.populate(unicodes=subset.parse_unicodes(RANGES))
        cut.subset(font)
        font.flavor = "woff2"
        font.save(OUT / f"{name}.woff2")
    shutil.copy(APP_FONTS / "LICENSE-Apache-2.0.txt", OUT / "LICENSE-Apache-2.0.txt")


if __name__ == "__main__":
    main()
