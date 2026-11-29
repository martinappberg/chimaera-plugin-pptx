"""Writes assets/blank.ttf, the font the converter lays text out with (python assets/make_blank_font.py; needs fontTools).

usvg keeps a <text> only when a font lays it out and the layout has an extent. The converter never draws glyphs (it
writes live text boxes), so this font has one glyph for every character: an advance of 0.55 em and an outline one
font unit across, small enough to be invisible in a thumbnail and enough for usvg to keep the text. Arial's vertical
metrics, so a text's extent is the usual one. No glyph is taken from any other font.
"""
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen


def dot():
    pen = TTGlyphPen(None)
    pen.moveTo((0, 0))
    pen.lineTo((0, 1))
    pen.lineTo((1, 1))
    pen.lineTo((1, 0))
    pen.closePath()
    return pen.glyph()


fb = FontBuilder(1000, isTTF=True)
fb.setupGlyphOrder([".notdef", "space"])
fb.setupCharacterMap({32: "space"})
fb.setupGlyf({".notdef": dot(), "space": dot()})
fb.setupHorizontalMetrics({".notdef": (550, 0), "space": (278, 0)})
fb.setupHorizontalHeader(ascent=905, descent=-212)
# fontdb refuses a face without a family name and a PostScript name.
fb.setupNameTable({"familyName": "Deck Blank", "styleName": "Regular", "psName": "DeckBlank-Regular",
                   "fullName": "Deck Blank Regular", "uniqueFontIdentifier": "DeckBlank-Regular"})
fb.setupOS2(sTypoAscender=905, sTypoDescender=-212, usWinAscent=905, usWinDescent=212, sxHeight=519, sCapHeight=716)
fb.setupPost()
fb.save(__file__.rsplit("/", 1)[0] + "/blank.ttf")
