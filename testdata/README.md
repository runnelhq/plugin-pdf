# Testdateien

Alle Dateien sind selbst erzeugt (Machbarkeitsprüfung P13-0, 2026-12-10) und enthalten nur erfundene Daten. Die
Rechnungen sind deutsch: Umlaute, `€`, Beträge wie `1.234,47`, Tabellen. Erzeugt werden sie mit
`scripts/testdata.py` (Voraussetzungen dort); neu erzeugte Dateien unterscheiden sich nur in Datum und IDs, die Tests
prüfen nur den Inhalt.

| Datei | Erzeugt mit | Wofür |
|---|---|---|
| `chromium.pdf` | HTML-Rechnung, gedruckt mit Chromium (headless) | Text mit Schriften-Teilmengen |
| `helvetica.pdf` | reportlab 4 (Python), Standardschrift Helvetica (WinAnsi) | einfacher Text |
| `no-tounicode.pdf` | `chromium.pdf`, mit pypdf alle `/ToUnicode` entfernt | Text, der sich nicht zurückführen lässt: `hasText: false` |
| `scan.pdf` | `helvetica.pdf` mit pypdfium2 als Bild gerendert und mit reportlab als ganze Seite eingebettet | Scan ohne Text |
| `rotated.pdf` | reportlab, Seite um 90° gedreht | Drehung |
| `three-pages.pdf` | reportlab, drei Seiten | Seitenzahl |
| `pdfa-3.pdf` | DOCX (python-docx) mit LibreOffice 24.2 als PDF/A-3b, Titel `Rechnung RE-2026-0815` | `pdfa: 3B`, Metadaten |
| `javascript-metadata.pdf` | `helvetica.pdf` mit pypdf: `add_js`, Metadaten mit Zeitzonen `+01'00'` und `Z` | `javascript`, Datumswerte |
| `attachments.pdf` | `helvetica.pdf` mit pypdf `add_attachment`: `factur-x.xml` und `Lieferschein Müller.csv` | `attachments` |
| `form.pdf` | reportlab `acroForm` (Text, Kontrollkästchen, Auswahl) | `formFields` |
| `form-fill.pdf` | reportlab `acroForm`: Text (Größe 0), mehrzeilig, Kammfeld mit `MaxLen` 5, Radio, Kontrollkästchen, Auswahl, Liste mit Mehrfachauswahl | `pdf.form-fill` |
| `owner-password.pdf` | `helvetica.pdf` mit pypdf, AES-256, nur Kennwort des Eigentümers | `encrypted: true` ohne Kennwort |
| `stamp-rgba.png`, `stamp-palette.png` | Pillow: Rahmen mit Text, halbtransparent; als RGBA und mit Palette und transparenter Farbe | Bilder mit Transparenz für `pdf.stamp` |
| `stamp.jpg`, `stamp-cmyk.jpg` | Pillow: dasselbe Bild als JPEG in RGB und CMYK | JPEG für `pdf.stamp` |
| `runnel-test-sans.ttf`, `runnel-test-sans.otf` | fontTools `FontBuilder`: Rechtecke als Glyphen mit verschiedenen Breiten für ASCII und `äöüß€őłóź→Ж`, als TrueType und mit CFF | eigene Schriften für `pdf.stamp` |
| `user-password.pdf` | `helvetica.pdf` mit pypdf, AES-256, Kennwort zum Öffnen `geheim` | Kennwort richtig, falsch, fehlt |

Präparierte, bösartige Dateien (Bomben, tiefe Verschachtelung, Schleifen) erzeugen die Tests selbst
(`tests/common/mod.rs`, `crafted()`), damit sie nicht als Datei im Repository liegen.
