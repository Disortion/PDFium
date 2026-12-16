#!/usr/bin/env python3
"""Generate tests/fixtures/arabic.pdf — a one-page PDF containing Arabic and
Latin text with an embedded Noto Sans Arabic subset, used by the integration
test to prove the whole pipeline (MuPDF render + text extraction + BiDi
search) works with real Arabic content.

Requires: reportlab (bundled with this sandbox's PDF toolchain).
Arabic shaping (joined letter forms) is not needed for extraction testing;
if arabic_reshaper is available we use it so the rendered page also *looks*
correct.
"""
from __future__ import annotations

import os

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(os.path.dirname(HERE), "tests", "fixtures", "arabic.pdf")
FONT = os.path.join(os.path.dirname(HERE), "assets", "fonts", "NotoSansArabic-Regular.ttf")

AR_TEXT = "مرحبا"
EN_TEXT = "ButterPDF"


def main() -> int:
    from reportlab.lib.pagesizes import A4
    from reportlab.pdfbase import pdfmetrics
    from reportlab.pdfbase.ttfonts import TTFont
    from reportlab.pdfgen import canvas

    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    pdfmetrics.registerFont(TTFont("NotoSansArabic", FONT))

    shaped = AR_TEXT
    try:  # nicer rendering if available; extraction works either way
        import arabic_reshaper
        from bidi.algorithm import get_display

        shaped = get_display(arabic_reshaper.reshape(AR_TEXT))
    except Exception:
        pass

    c = canvas.Canvas(OUT, pagesize=A4)
    w, h = A4
    c.setFont("NotoSansArabic", 28)
    c.drawString(72, h - 120, shaped)  # visual-order glyphs if reshaped
    c.setFont("NotoSansArabic", 22)
    c.drawString(72, h - 170, AR_TEXT)  # raw logical order
    c.setFont("Helvetica", 26)
    c.drawString(72, h - 240, EN_TEXT)
    c.showPage()
    c.save()
    print(f"wrote {OUT} ({os.path.getsize(OUT)} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
