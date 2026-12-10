# plugin-pdf – PDF lesen und bearbeiten für Runnel

Runnel-Plugin für PDF-Dateien: Text, Formulare und Anhänge lesen, Dateien zusammenführen, aufteilen, stempeln und
verschlüsseln. Gebaut mit dem [Rust-SDK](https://github.com/runnelhq/sdk-rust). Plan und Bausteine:
[Roadmap der Plugins](https://github.com/runnelhq/runnel/blob/main/docs/PLUGINS-ROADMAP.md#pdf-plugin-pdf) (P13) und
die [Issues](https://github.com/runnelhq/plugin-pdf/issues) dieses Repositorys.

**Stand:** in Planung; noch kein Release. Der erste Schritt war eine Machbarkeitsprüfung (Befund unten).

| | |
|---|---|
| Namensraum | `pdf` |
| Bausteine (geplant) | v0.1.0 Lesen: `pdf.info`, `pdf.text`, `pdf.attachments`, `pdf.form-read`; danach Bearbeiten: `pdf.merge`, `pdf.split`, `pdf.pages`, `pdf.encrypt`, `pdf.decrypt`, `pdf.metadata`, `pdf.stamp`, `pdf.form-fill` |
| Später | Erzeugen mit Typst (`pdf.output`, `pdf.render`), E-Rechnung in der PDF erkennen |
| Lizenz | MIT |

## Befund der Machbarkeitsprüfung (P13-0, 2026-12-10)

Frage: Reicht Rust allein, und welche Bibliothek liest den Text deutscher Rechnungen gut genug? Geprüft unter Linux
x86_64 mit Rust 1.97; Probeprogramme und Korpus liegen nicht im Repository.

### Korpus

Dieselbe Rechnung (Umlaute, ß, €, Beträge `1.234,47 €`, IBAN, Adressblock links und Rechnungsdaten rechts,
Positionstabelle) aus verschiedenen Erzeugern, dazu Sonderfälle:

| Datei | Erzeuger | Besonderheit |
|---|---|---|
| c01 | DOCX (python-docx) → LibreOffice | Tabellenzellen brechen um („Größenverstell-bare“), wie bei Word |
| c02 | XLSX → LibreOffice Calc | Tabelle aus einer Tabellenkalkulation (ohne Empfängeradresse) |
| c03 | HTML → Chromium | CID-Schriften, Ligaturen (ﬁ, ﬂ) |
| c04 | reportlab, Helvetica | Standardschrift ohne Einbettung, rechtsbündige Beträge |
| c05 | reportlab, DejaVu | eingebettete Teilschrift |
| c06 | reportlab | jedes Zeichen einzeln gesetzt (wie manche ERP- und Druckertreiber) |
| c07 | Typst | eigene Schriften, Tabellen |
| c08 | wie c03 ohne `ToUnicode` | Text ist technisch nicht zurückzuführen |
| c09 | Bild einer Seite | Scan ohne Text |
| c10 | reportlab, 3 Seiten | 90 Positionen über Seiten hinweg |
| c11 | wie c04 mit `/Rotate 90` | gedrehte Seite |

Gezählt wurden je Datei 14 Phrasen (z. B. „Müller & Söhne GmbH“, „Prüfung gemäß DIN VDE 0701“, IBAN), 7 Paare aus
Bezeichnung und Wert auf einer Zeile (`Rechnungsnummer: RE-2026-0815`, `Gesamtbetrag 1.234,47 €`) und die
Positionszeilen mit allen Zellen in der richtigen Reihenfolge auf einer Zeile (4, bei c10 90).

### Texterkennung

Phrasen/Paare/Zeilen; ⚠ = Zeichen, die nicht zurückgeführt wurden (`�`) oder Ligaturen.

| Datei | `pdf-extract` 0.12.1 | `lopdf` 0.48 (eingebaut) | `hayro-interpret` 0.7 + eigene Zeilen | pdfium (Referenz) | poppler `-layout` (Referenz, GPL) |
|---|---|---|---|---|---|
| c01 DOCX | 13/7/0 | 13/0/0 | 11/7/0 | 13/7/0 | 11/7/0 |
| c02 Calc (max. 11 Phrasen) | 11/7/4 | 11/0/0 | 11/7/4 | 11/7/4 | 11/7/4 |
| c03 Chromium | **7/0/0** ⚠2 | 13/0/0 ⚠2 | 14/7/4 | 14/6/4 | 14/7/4 |
| c04 Helvetica | 14/7/4 | 14/0/0 | 14/7/4 | 14/7/4 | 14/7/4 |
| c05 TTF | 14/7/4 | 14/0/0 | 14/7/4 | 14/7/4 | 14/7/4 |
| c06 zeichenweise | 14/7/4 | **0/0/0** | 14/7/4 | 14/7/4 | 14/7/4 |
| c07 Typst | 14/7/4 | 14/0/0 | 14/7/4 | 14/7/4 | 14/7/4 |
| c08 ohne `ToUnicode` | 0/0/0 | 0/0/0 | 0/0/0 ⚠727 | 0/0/0 (verschobene Zeichen) | 0/0/0 |
| c09 Scan | 0/0/0 | 0/0/0 | 0/0/0 | 0/0/0 | 0/0/0 |
| c10 3 Seiten | 14/7/90 | 14/0/0 | 14/7/90 | 14/7/90 | 14/7/90 |
| c11 gedreht | 14/7/4 | 14/0/0 | 14/7/4 | 14/7/4 | 9/3/3 |
| **Summe** | 115/56/114 | 107/0/0 | **120/63/118** | 122/62/118 | 115/59/117 |

- **`pdf-extract`** setzt bei Chromium-PDFs Leerzeichen zwischen Ziffern (`1 2 ,0 0  €`) – für Beträge unbrauchbar –
  und bringt eine zweite Version von `lopdf` (0.42) mit.
- **`lopdf`** gibt je Textbefehl eine Zeile aus (Bezeichnung und Wert getrennt) und verliert zeichenweise gesetzten
  Text ganz.
- **`hayro-interpret`** (Apache-2.0 oder MIT) liefert je Zeichen Unicode und Position; Zeilen bildet das Plugin selbst
  (rund 100 Zeilen: gleiche Grundlinie, Lücke über 0,12 em = Leerzeichen, über 1,5 em = Spaltenabstand,
  Ligaturen aufgelöst, Drehung berücksichtigt). Ergebnis gleichauf mit pdfium und besser als poppler.
- **Grenzen aller Bibliotheken:** Umgebrochene Tabellenzellen (c01) stehen auf mehreren Zeilen; ohne `ToUnicode`
  (c08) und bei Scans (c09) gibt es keinen Text. hayro meldet solche Zeichen als `�` – daran kann `pdf.info`
  „kein verwertbarer Text“ erkennen (pdfium liefert stattdessen falsche Zeichen).
- **Zeit:** 500 Seiten in 1,8 s mit hayro (etwa 275 Seiten/s), 0,3 s mit `pdf-extract`, 0,6 s mit pdfium.

### Bösartige und kaputte Dateien

| Datei | `pdf-extract` | `lopdf` | `hayro` | hayro mit Vorprüfung |
|---|---|---|---|---|
| Inhalt entpackt 1 GB | 2,1 GB Speicher | abgelehnt (Grenze 256 MiB) | 2,1 GB Speicher | abgelehnt |
| 200.000 verschachtelte Arrays im Inhalt | panic | abgelehnt | **Stack Overflow** | abgelehnt |
| 200.000 verschachtelte Arrays im Seitenobjekt | ok | ok | **Stack Overflow** | ok |
| 1 Mio. `q` ohne `Q` | 1,1 GB Speicher | 0,6 GB | 0,7 GB | abgelehnt |
| Form zeichnet sich selbst | **Stack Overflow** | ok | ok | ok |
| Seitenbaum mit Schleife, Kette aus 50.000 Verweisen | panic bei der Kette | ok | ok | ok |
| 1.500 zufällig beschädigte Dateien | 11 panic | – | kein Absturz | kein Absturz (132 abgelehnt) |

Ein Stack Overflow beendet den Prozess; das SDK kann ihn nicht abfangen. **Vorprüfung:** `lopdf` lädt die Datei mit
Grenzen (entpackte Größe je Stream, Verschachtelung höchstens 100), prüft je Seite Inhalt (entpackt), Zahl der
Operatoren und Tiefe von `q`, und schreibt die Datei neu; erst diese Fassung liest hayro, in einem Thread mit eigenem
Stack. Kosten: etwa doppelte Zeit (500 Seiten 2,0 s), dafür kein Absturz in allen Fällen oben. Etwas mehr beschädigte
Dateien werden abgelehnt als von hayro allein.

### Bearbeiten mit `lopdf`

Gegengeprüft mit pdfium und pypdf.

| Aufgabe | Ergebnis |
|---|---|
| Verschlüsseln AES-256 | V5/R6, `AESV3`; pdfium und pypdf öffnen nur mit Passwort (auch mit `€` und `ä`); falsches Passwort klar abgelehnt |
| Entschlüsseln | ok |
| Zusammenführen | ok; eigener Code (Objekte umnummerieren, geerbte Angaben wie `MediaBox` an die Seiten), `lopdf` hat dafür nur ein Beispiel |
| Aufteilen, Seiten löschen, drehen | ok (`delete_pages`, `prune_objects`, `/Rotate`) |
| Stempel (Text) | ok mit Helvetica als Standardschrift, Umlaute, `–` und `€`; `lopdf` gibt seine Zeichentabellen nicht frei, also eigene WinAnsi-Tabelle (klein) |
| Anhänge lesen | ok, auch mit Umlauten im Namen; Name, Größe, MIME-Typ, `AFRelationship`, Zugehörigkeit zu `/AF` |
| Formular lesen | ok (Text, Checkbox, Auswahl) |
| Formular füllen, flatten | Werte ok, flatten ok; das **Erscheinungsbild** (Rahmen, Hintergrund aus `/MK`, Schriftgröße automatisch, Ausrichtung, mehrzeilig) muss das Plugin selbst erzeugen – größter Aufwand in P13b |

### Programmgröße (Release-Profil mit LTO, Linux)

| Variante | Programm | gzip |
|---|---|---|
| `lopdf` allein | 2,2 MB | 1,1 MB |
| `lopdf` + `pdf-extract` | 2,7 MB | 1,2 MB |
| `lopdf` + `hayro-interpret` | 6,3 MB | 2,9 MB |
| pdfium als Bibliothek | + 7,8 MB (`libpdfium.so`) | |
| mit Typst (später) | 45,8 MB | 21 MB |

### Lizenzen

Alles MIT-kompatibel. `hayro-interpret` bettet Ersatzschriften für die 14 Standardschriften ein (Foxit, aus PDFium,
BSD-3-Clause, Datei `assets/LICENSE_FOXIT`) und ein Farbprofil (CC0-1.0). Diese Lizenzen liegen nicht im Wurzelordner
des Crates; das Skript für `THIRD_PARTY_NOTICES` muss sie zusätzlich aufnehmen.

### Entscheidung

- **Rust allein reicht** (kein Go-Teil, keine `parts`).
- **Text:** `hayro-interpret` mit eigener Zeilenbildung, **immer hinter der Vorprüfung mit `lopdf`**. Nicht
  `pdf-extract` (Ziffern bei Chromium, Abstürze), nicht pdfium (zusätzliche Bibliothek, keine bessere Qualität).
- **Bearbeiten:** `lopdf` 0.48 (Grenzen für Entpacken, Verschachtelung, AES-256 sind eingebaut).
- **Risiken:** `hayro-interpret` ist laut eigener Beschreibung „still very much in development“ – Version fest
  pinnen, Änderungen der API bei Updates einplanen. Grenzen für Verschachtelung und Entpacken in hayro selbst wären
  wünschenswert (Hinweis an das Projekt). Das Erscheinungsbild von Formularfeldern bleibt der größte Aufwand.

### Folgen für die Schritte

- **P13a1:** Modul für Grenzen mit der Vorprüfung oben, Lesen in einem Thread mit eigenem Stack; Fuzz-Ziel aus
  selbst erzeugten Dateien wie im Korpus; `THIRD_PARTY_NOTICES` mit den Lizenzen aus `assets/` von hayro.
  `pdf.info` meldet „hat Text“ anhand des Anteils nicht zurückführbarer Zeichen.
- **P13a2:** Zeilenbildung wie oben, Testdaten aus den Erzeugern des Korpus (nur selbst erzeugte Dateien).
- **P13b1–P13b3:** Zusammenführen und WinAnsi-Tabelle als eigener Code; **P13b4:** Erscheinungsbild als eigener Teil
  einplanen.
