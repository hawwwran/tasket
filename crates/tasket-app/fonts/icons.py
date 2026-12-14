#!/usr/bin/env python3
"""Builds Tasket-Icons.ttf, the app's own few icons, from the strokes below.

Run it after changing a stroke: `python3 icons.py` (needs fontTools). The font is part of
Tasket and under its licence. The icons are drawn here instead of taken from a text
font because Roboto has no arrows or check mark, and an icon set from elsewhere would
bring its own licence.
"""

import math
import os
import pathlib

# The same bytes on every run: fontTools stamps the file with this.
os.environ["SOURCE_DATE_EPOCH"] = "1765152000"

from fontTools.fontBuilder import FontBuilder  # noqa: E402
from fontTools.pens.ttGlyphPen import TTGlyphPen  # noqa: E402

EM = 1000
STROKE = 88


def arc(x, y, radius, start, end, steps=10):
    """The points of an arc around (x, y), from one angle to another in degrees."""
    angles = [math.radians(start + (end - start) * step / steps) for step in range(steps + 1)]
    return [(x + radius * math.cos(angle), y + radius * math.sin(angle)) for angle in angles]


def turned(points, degrees):
    """The points turned around the middle of the icons, (500, 300)."""
    cos, sin = math.cos(math.radians(degrees)), math.sin(math.radians(degrees))
    return [
        (500 + (x - 500) * cos - (y - 300) * sin, 300 + (x - 500) * sin + (y - 300) * cos)
        for x, y in points
    ]


# Strokes are drawn around (500, 300): the middle of a capital letter in Roboto.
ICONS = {
    # name: (code point, polylines)
    "arrow-left": (0xE001, [[(800, 300), (200, 300)], [(440, 540), (200, 300), (440, 60)]]),
    "arrow-up": (0xE002, [[(500, 20), (500, 580)], [(250, 330), (500, 580), (750, 330)]]),
    "arrow-down": (0xE003, [[(500, 580), (500, 20)], [(250, 270), (500, 20), (750, 270)]]),
    "check": (0xE004, [[(200, 300), (410, 90), (800, 530)]]),
    "close": (0xE005, [[(240, 40), (760, 560)], [(240, 560), (760, 40)]]),
    "chevron-down": (0xE006, [[(250, 420), (500, 170), (750, 420)]]),
    "folder": (
        0xE007,
        [[(140, 40), (140, 560), (400, 560), (490, 440), (860, 440), (860, 40), (140, 40)]],
    ),
    "bin": (
        0xE008,
        [
            [(170, 470), (830, 470)],
            [(390, 470), (390, 580), (610, 580), (610, 470)],
            [(250, 470), (300, 20), (700, 20), (750, 470)],
        ],
    ),
    # A paper clip, leaning: the inner strand, round to the middle one, over the top and
    # down the outer one.
    "clip": (
        0xE009,
        [
            turned(
                [(500, 390)]
                + arc(600, 190, 100, 180, 360)
                + arc(500, 390, 200, 0, 180)
                + [(300, 10)],
                -40,
            )
        ],
    ),
    # Cross hairs, for picking a widget in another app: a ring with four ticks outside it
    # and a dot in the middle.
    "pick": (
        0xE00A,
        [arc(500, 300, 170, 0, 360, steps=24), [(500, 300)]]
        + [
            [
                (500 + 235 * math.cos(math.radians(angle)), 300 + 235 * math.sin(math.radians(angle))),
                (500 + 300 * math.cos(math.radians(angle)), 300 + 300 * math.sin(math.radians(angle))),
            ]
            for angle in (0, 90, 180, 270)
        ],
    ),
}


def clockwise(points):
    area = sum(
        (x1 * y2 - x2 * y1)
        for (x1, y1), (x2, y2) in zip(points, points[1:] + points[:1])
    )
    return points if area < 0 else points[::-1]


def segment(start, end):
    """The stroke between two points, as a rectangle."""
    (x1, y1), (x2, y2) = start, end
    length = math.hypot(x2 - x1, y2 - y1)
    nx, ny = -(y2 - y1) / length * STROKE / 2, (x2 - x1) / length * STROKE / 2
    return [(x1 + nx, y1 + ny), (x2 + nx, y2 + ny), (x2 - nx, y2 - ny), (x1 - nx, y1 - ny)]


def joint(point, sides=16):
    """A round end or corner."""
    x, y = point
    return [
        (
            x + STROKE / 2 * math.cos(2 * math.pi * step / sides),
            y + STROKE / 2 * math.sin(2 * math.pi * step / sides),
        )
        for step in range(sides)
    ]


def glyph(polylines):
    pen = TTGlyphPen(None)
    shapes = []
    for line in polylines:
        shapes += [segment(a, b) for a, b in zip(line, line[1:])]
        shapes += [joint(point) for point in line]
    # Overlapping contours fill as one shape as long as all wind the same way.
    for shape in shapes:
        points = [(round(x), round(y)) for x, y in clockwise(shape)]
        pen.moveTo(points[0])
        for point in points[1:]:
            pen.lineTo(point)
        pen.closePath()
    return pen.glyph()


def main():
    names = [".notdef"] + list(ICONS)
    builder = FontBuilder(EM, isTTF=True)
    builder.setupGlyphOrder(names)
    builder.setupCharacterMap({code: name for name, (code, _) in ICONS.items()})
    glyphs = {".notdef": TTGlyphPen(None).glyph()}
    glyphs.update({name: glyph(lines) for name, (_, lines) in ICONS.items()})
    builder.setupGlyf(glyphs)
    builder.setupHorizontalMetrics({name: (EM, 0) for name in names})
    builder.setupHorizontalHeader(ascent=800, descent=-200)
    builder.setupNameTable(
        {
            "familyName": "Tasket Icons",
            "styleName": "Regular",
            "fullName": "Tasket Icons",
            # Iced's font database skips a font without a PostScript name.
            "psName": "TasketIcons-Regular",
            "version": "Version 1.0",
            "copyright": "Copyright 2026 hawwwran",
            "licenseDescription": "Part of Tasket, under the GNU Affero General Public License, version 3.",
        }
    )
    builder.setupOS2(sTypoAscender=800, sTypoDescender=-200, usWinAscent=800, usWinDescent=200)
    builder.setupPost()
    builder.save(pathlib.Path(__file__).with_name("Tasket-Icons.ttf"))


if __name__ == "__main__":
    main()
