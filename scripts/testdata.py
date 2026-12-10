#!/usr/bin/env python3
"""Creates the PDF files in testdata/ (see testdata/README.md): one German invoice with
made-up data, written by several programs, and variants of it.

Needs Python 3 with reportlab, pypdf, pypdfium2, python-docx, Pillow and fontTools, LibreOffice (soffice) and
Node with Playwright (Chromium). The files differ from the ones in the repository in their
dates and IDs; the tests only rely on their content.

    python3 scripts/testdata.py [folder]      # default: testdata/
"""
import html
import os
import subprocess
import sys
import tempfile

SELLER = ["Müller & Söhne GmbH", "Hauptstraße 12", "80331 München"]
BUYER = ["Bäckerei Groß KG", "z. Hd. Frau Jürgensen", "Lindenweg 7", "50667 Köln"]
META = [("Rechnungsnummer", "RE-2026-0815"), ("Rechnungsdatum", "10.12.2026"), ("Kundennummer", "KD-4711"),
        ("Leistungszeitraum", "01.11.–30.11.2026")]
HEAD = ["Pos.", "Artikel", "Menge", "Einheit", "Einzelpreis", "Betrag"]
ROWS = [
    ["1", "Schraube M8 (verzinkt)", "100", "Stk", "0,12 €", "12,00 €"],
    ["2", "Größenverstellbare Halterung", "4", "Stk", "89,90 €", "359,60 €"],
    ["3", "Montage vor Ort, Auflage Profi", "6,5", "Std", "78,00 €", "507,00 €"],
    ["4", "Prüfung gemäß DIN VDE 0701", "1", "Psch", "158,77 €", "158,77 €"],
]
SUMS = [("Nettobetrag", "1.037,37 €"), ("zzgl. 19 % USt.", "197,10 €"), ("Gesamtbetrag", "1.234,47 €")]
TEXT = ["Zahlbar innerhalb von 14 Tagen ohne Abzug. Bitte geben Sie bei der Überweisung die Rechnungsnummer an.",
        "IBAN: DE89 3704 0044 0532 0130 00 · BIC: COBADEFFXXX",
        "Vielen Dank für Ihren Auftrag. Mit freundlichen Grüßen"]

OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "testdata")
os.makedirs(OUT, exist_ok=True)
TMP = tempfile.mkdtemp(prefix="pdf-testdata-")


def out(name):
    return os.path.join(OUT, name)


def chromium():
    """chromium.pdf: HTML printed by Chromium (font subsets with ToUnicode)."""
    left = "<br>".join(html.escape(x) for x in BUYER)
    meta = "".join(f"<tr><td>{html.escape(k)}:</td><td>{html.escape(v)}</td></tr>" for k, v in META)
    rows = "".join("<tr>" + "".join(f"<td class='{'r' if i >= 2 else ''}'>{html.escape(c)}</td>"
                                    for i, c in enumerate(r)) + "</tr>" for r in ROWS)
    sums = "".join(f"<tr><td colspan=5 class=r>{html.escape(k)}</td><td class=r>{html.escape(v)}</td></tr>"
                   for k, v in SUMS)
    text = "".join(f"<p>{html.escape(t)}</p>" for t in TEXT)
    head = "".join(f"<th>{html.escape(h)}</th>" for h in HEAD)
    doc = f"""<!DOCTYPE html><html lang=de><head><meta charset=utf-8><style>
body{{font-family:'DejaVu Sans',sans-serif;font-size:10pt;margin:2cm}} .r{{text-align:right}} table{{border-collapse:collapse}}
.items{{width:100%;margin-top:1cm}} .items td,.items th{{border-bottom:1px solid #999;padding:3px}} .small{{font-size:7pt}}
</style></head><body><div class=small>{html.escape(' · '.join(SELLER))}</div>
<table width="100%"><tr><td valign=top>{left}</td><td valign=top align=right><table>{meta}</table></td></tr></table>
<h1>Rechnung</h1><table class=items><tr>{head}</tr>{rows}{sums}</table>{text}</body></html>"""
    page = os.path.join(TMP, "invoice.html")
    with open(page, "w", encoding="utf-8") as f:
        f.write(doc)
    js = ("const {chromium}=require('playwright');(async()=>{const b=await chromium.launch();const p=await b.newPage();"
          f"await p.goto({('file://' + page)!r});await p.pdf({{path:{out('chromium.pdf')!r},format:'A4'}});"
          "await b.close();})();")
    subprocess.run(["node", "-e", js], check=True)


def reportlab(name, pages=1, rotate=False):
    """An invoice drawn with reportlab and the standard font Helvetica (WinAnsi)."""
    from reportlab.lib.pagesizes import A4
    from reportlab.pdfbase import pdfmetrics
    from reportlab.pdfgen import canvas
    c = canvas.Canvas(out(name), pagesize=A4)
    _, h = A4

    def s(x, y, t, size=10, right=False):
        c.setFont("Helvetica", size)
        if right:
            x -= pdfmetrics.stringWidth(t, "Helvetica", size)
        c.drawString(x, y, t)

    rows = ROWS if pages == 1 else [[str(i + 1)] + ROWS[i % 4][1:] for i in range(90)]
    i = 0
    for pg in range(pages):
        if rotate:
            c.setPageRotation(90)
        s(56, h - 60, " · ".join(SELLER), 7)
        y = h - 100
        for x in BUYER:
            s(56, y, x)
            y -= 13
        y = h - 100
        for k, v in META:
            s(340, y, k + ":")
            s(450, y, v)
            y -= 13
        s(56, h - 200, "Rechnung" + (f" – Seite {pg + 1} von {pages}" if pages > 1 else ""), 16)
        xs = [56, 86, 330, 380, 470, 540]
        y = h - 230
        for j, head in enumerate(HEAD):
            s(xs[j], y, head, right=j >= 2)
        y -= 16
        while i < len(rows) and y > 120:
            for j, cell in enumerate(rows[i]):
                s(xs[j], y, cell, right=j >= 2)
            y -= 14
            i += 1
        if i >= len(rows):
            for k, v in SUMS:
                s(470, y, k, right=True)
                s(540, y, v, right=True)
                y -= 14
            y -= 10
            for t in TEXT:
                s(56, y, t, 8)
                y -= 12
        s(56, 40, "Müller & Söhne GmbH · Amtsgericht München HRB 123456 · USt-IdNr. DE123456789", 7)
        c.showPage()
    c.save()


def no_tounicode():
    """no-tounicode.pdf: chromium.pdf without the text mapping of its fonts."""
    from pypdf import PdfWriter
    from pypdf.generic import NameObject
    w = PdfWriter(clone_from=out("chromium.pdf"))
    for page in w.pages:
        fonts = page["/Resources"].get("/Font", {})
        for k in fonts:
            f = fonts[k].get_object()
            if "/ToUnicode" in f:
                del f[NameObject("/ToUnicode")]
    w.write(out("no-tounicode.pdf"))


def scan():
    """scan.pdf: helvetica.pdf as a picture of the whole page, without text."""
    import pypdfium2 as pdfium
    from reportlab.lib.pagesizes import A4
    from reportlab.lib.utils import ImageReader
    from reportlab.pdfgen import canvas
    img = pdfium.PdfDocument(out("helvetica.pdf"))[0].render(scale=2).to_pil()
    c = canvas.Canvas(out("scan.pdf"), pagesize=A4)
    c.drawImage(ImageReader(img), 0, 0, *A4)
    c.showPage()
    c.save()


def pdfa():
    """pdfa-3.pdf: a DOCX written by LibreOffice as PDF/A-3b, with title and author."""
    import docx
    d = docx.Document()
    d.add_heading("Rechnung", 1)
    d.add_paragraph("Müller & Söhne GmbH – Gesamtbetrag 1.234,47 €")
    d.core_properties.title = "Rechnung RE-2026-0815"
    d.core_properties.author = "Müller & Söhne GmbH"
    src = os.path.join(TMP, "pdfa.docx")
    d.save(src)
    subprocess.run(["soffice", "--headless", "--convert-to",
                    'pdf:writer_pdf_Export:{"SelectPdfVersion":{"type":"long","value":"3"}}', "--outdir", TMP, src],
                   check=True, capture_output=True)
    os.replace(os.path.join(TMP, "pdfa.pdf"), out("pdfa-3.pdf"))


def pypdf_variants():
    """JavaScript and metadata, attachments and passwords, all from helvetica.pdf."""
    from pypdf import PdfWriter
    w = PdfWriter(clone_from=out("helvetica.pdf"))
    w.add_js("app.alert('never run');")
    w.add_metadata({"/Title": "Rechnung RE-2026-0815", "/Author": "Müller & Söhne GmbH", "/Subject": "Rechnung",
                    "/Keywords": "Rechnung, Test", "/Creator": "Runnel test data", "/Producer": "pypdf",
                    "/CreationDate": "D:20261210143005+01'00'", "/ModDate": "D:20261211080000Z"})
    w.write(out("javascript-metadata.pdf"))

    w = PdfWriter(clone_from=out("helvetica.pdf"))
    w.add_attachment("factur-x.xml", b"<?xml version='1.0'?><rsm:CrossIndustryInvoice "
                                     b"xmlns:rsm='urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100'/>")
    w.add_attachment("Lieferschein Müller.csv", "Pos;Artikel\n1;Schraube\n".encode())
    w.write(out("attachments.pdf"))

    for name, user in [("owner-password.pdf", ""), ("user-password.pdf", "geheim")]:
        w = PdfWriter(clone_from=out("helvetica.pdf"))
        w.encrypt(user_password=user, owner_password="own", algorithm="AES-256")
        w.write(out(name))


def form():
    """form.pdf: a form with text fields, a check box and a choice."""
    from reportlab.lib.pagesizes import A4
    from reportlab.pdfgen import canvas
    c = canvas.Canvas(out("form.pdf"), pagesize=A4)
    f = c.acroForm
    c.setFont("Helvetica", 11)
    c.drawString(56, 780, "Name:")
    f.textfield(name="name", x=150, y=770, width=250, height=20, value="")
    c.drawString(56, 740, "Straße:")
    f.textfield(name="strasse", x=150, y=730, width=250, height=20, value="Hauptstraße 1")
    c.drawString(56, 700, "Bezahlt:")
    f.checkbox(name="bezahlt", x=150, y=695, size=14, checked=False)
    c.drawString(56, 660, "Zahlart:")
    f.choice(name="zahlart", options=["Überweisung", "Lastschrift", "Bar"], value="Lastschrift",
             x=150, y=650, width=150, height=20)
    c.showPage()
    c.save()


def form_fill():
    """form-fill.pdf: every kind of field to fill: text, multiline, comb, radio, check box, choice, list."""
    from reportlab.lib.pagesizes import A4
    from reportlab.pdfgen import canvas
    c = canvas.Canvas(out("form-fill.pdf"), pagesize=A4)
    f = c.acroForm
    c.setFont("Helvetica", 11)
    rows = [("Name:", 780), ("Notiz:", 700), ("PLZ:", 660), ("Versand:", 620), ("Bezahlt:", 580),
            ("Zahlart:", 540), ("Extras:", 480)]
    for label, y in rows:
        c.drawString(56, y, label)
    f.textfield(name="name", x=150, y=770, width=250, height=20, value="", fontSize=0)
    f.textfield(name="notiz", x=150, y=690, width=250, height=50, value="", fieldFlags="multiline", fontSize=10)
    f.textfield(name="plz", x=150, y=650, width=100, height=20, value="", fieldFlags="comb", maxlen=5)
    for i, opt in enumerate(["Post", "Abholung"]):
        f.radio(name="versand", value=opt, selected=i == 0, x=150 + i * 80, y=615, size=14)
        c.drawString(170 + i * 80, 618, opt)
    f.checkbox(name="bezahlt", x=150, y=575, size=14, checked=False)
    f.choice(name="zahlart", options=["Überweisung", "Lastschrift", "Bar"], value="Lastschrift",
             x=150, y=530, width=150, height=20)
    f.listbox(name="extras", options=["Montage", "Entsorgung", "Wartung"], value=["Montage"],
              x=150, y=450, width=150, height=50, fieldFlags="multiSelect")
    c.showPage()
    c.save()


def images():
    """Small stamp images: PNG with alpha, PNG with palette and transparency, JPEG in RGB and CMYK."""
    from PIL import Image, ImageDraw

    img = Image.new("RGBA", (120, 60), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((2, 2, 117, 57), radius=10, outline=(192, 0, 0, 255), width=5, fill=(255, 255, 255, 128))
    d.text((30, 22), "BEZAHLT", fill=(192, 0, 0, 255))
    img.save(out("stamp-rgba.png"))
    pal = img.convert("RGB").quantize(colors=8)
    pal.info["transparency"] = pal.getpixel((0, 0))
    pal.save(out("stamp-palette.png"), transparency=pal.getpixel((0, 0)))
    img.convert("RGB").save(out("stamp.jpg"), quality=85)
    img.convert("RGB").convert("CMYK").save(out("stamp-cmyk.jpg"), quality=85)


def fonts():
    """Two self-made fonts with box glyphs (the shapes do not matter, the tests read the text): TrueType
    outlines (TTF) and CFF outlines (OTF), for ASCII and some characters outside of Windows-1252."""
    from fontTools.fontBuilder import FontBuilder
    from fontTools.pens.t2CharStringPen import T2CharStringPen
    from fontTools.pens.ttGlyphPen import TTGlyphPen

    chars = [chr(c) for c in range(0x21, 0x7f)] + list("äöüßÄÖÜ€őŐłŁóź→Ж")
    names = [".notdef", "space"] + ["u%04X" % ord(c) for c in chars]
    widths = {".notdef": 500, "space": 250}
    for i, c in enumerate(chars):
        widths["u%04X" % ord(c)] = 400 + (i * 37) % 300

    def box(pen, w):
        pen.moveTo((50, 0))
        pen.lineTo((50, 700))
        pen.lineTo((w - 50, 700))
        pen.lineTo((w - 50, 0))
        pen.closePath()

    for cff in (False, True):
        fb = FontBuilder(1000, isTTF=not cff)
        fb.setupGlyphOrder(names)
        cmap = {32: "space"}
        cmap.update({ord(c): "u%04X" % ord(c) for c in chars})
        fb.setupCharacterMap(cmap)
        if cff:
            charstrings = {}
            for n in names:
                pen = T2CharStringPen(widths[n], None)
                if n != "space":
                    box(pen, widths[n])
                charstrings[n] = pen.getCharString()
            fb.setupCFF("RunnelTestSans-CFF", {"FullName": "Runnel Test Sans CFF"}, charstrings, {})
        else:
            glyphs = {}
            for n in names:
                pen = TTGlyphPen(None)
                if n != "space":
                    box(pen, widths[n])
                glyphs[n] = pen.glyph()
            fb.setupGlyf(glyphs)
        fb.setupHorizontalMetrics({n: (widths[n], 50) for n in names})
        fb.setupHorizontalHeader(ascent=800, descent=-200)
        family = "Runnel Test Sans" + (" CFF" if cff else "")
        fb.setupNameTable({"familyName": family, "styleName": "Regular"})
        fb.setupOS2(sTypoAscender=800, sTypoDescender=-200, usWinAscent=800, usWinDescent=200)
        fb.setupPost()
        fb.save(out("runnel-test-sans.otf" if cff else "runnel-test-sans.ttf"))


if __name__ == "__main__":
    chromium()
    reportlab("helvetica.pdf")
    reportlab("three-pages.pdf", pages=3)
    reportlab("rotated.pdf", rotate=True)
    no_tounicode()
    scan()
    pdfa()
    pypdf_variants()
    form()
    form_fill()
    images()
    fonts()
    print("\n".join(sorted(f for f in os.listdir(OUT) if f.endswith(".pdf"))))
