# Änderungen

## v0.1.0 (2026-12-24)

Erste Version: PDF lesen (`pdf.info`, `pdf.text`, `pdf.attachments`, `pdf.form-read`) und bearbeiten (`pdf.merge`,
`pdf.split`, `pdf.pages`, `pdf.encrypt`, `pdf.decrypt`, `pdf.metadata`, `pdf.stamp`, `pdf.form-fill`). Der Code des
Plugins ist der von `v0.1.0-rc.2`; die Einzelheiten stehen bei den beiden Release Candidates darunter.

## v0.1.0-rc.2 (2026-12-24)

- **Behoben:** Eine beschädigte oder präparierte PDF, deren Formulare sich vielfach selbst zeichnen, hielt `pdf.info`
  und `pdf.text` praktisch endlos auf, und ein Abbruch des Laufs wirkte nicht. Eine Seite endet jetzt nach
  5.000.000 Zeichenschritten oder 10 Sekunden mit einem Fehler und beachtet den Abbruch.
- **Behoben:** Das Linux-Archiv startete nur auf Systemen mit glibc 2.43 oder neuer, z. B. nicht unter Ubuntu 24.04.
  Das Programm ist jetzt statisch gebaut (musl) und läuft unabhängig von der Distribution.
- **Behoben:** Text, der nur als Kontur gezeichnet ist, fehlte in `pdf.text` und zählte in `pdf.info` nicht mit.
- `pdf.form-fill`: `null` leert ein Feld wie ein leerer Text; Werte von `pdf.form-read` passen damit unverändert.
- Felder mit Dateien und Ordnern sind für Runnel als Pfade markiert (`x-runnel-path`): Zusammengesetzte Actions melden
  feste Pfade außerhalb des Projekts (Runnel 1.1).
- `pdf.text` und `pdf.info` lesen etwa dreimal so schnell (500 Seiten: 0,18 s statt 0,52 s).
- Rust-SDK `v0.4.0`; `hayro-interpret` und `hayro-syntax` 0.10.0, `skrifa` 0.50.0, `kurbo` 0.13.2; Rust ab 1.92.

## v0.1.0-rc.1 (2026-12-13)

- Action `pdf.info`: Seitenzahl, Version, Metadaten (Titel, Autor, Zeitpunkte als RFC 3339 …), Verschlüsselung,
  PDF/A-Stufe, ob die Seiten lesbaren Text haben (`hasText`, `textPages`; `false` bei Scans), Zahl der
  Formularfelder und Anhänge, XFA und JavaScript. Kennwort zum Öffnen über `password` (Secret).
- `pdf.text` als Action (Text je Seite und ganz, Auswahl `pages` wie `1-3,7`, `maxChars`) und als Transform (ein
  Datensatz je Seite für jede Datei aus einem Feld, z. B. nach `file.list`; nicht lesbare Dateien auf den
  Fehler-Link; parallel mit `copies:`). Zeilen aus den Zeichen der Seite: Spalten durch drei Leerzeichen,
  Ligaturen aufgelöst, gedrehte Seiten in Leserichtung.
- Action `pdf.attachments`: eingebettete Dateien des Dokuments und an Seiten auflisten (Name, Beschreibung, Typ,
  Größe, Zeitpunkte, `AFRelationship`, `AF`, Seite) und mit `folder` schreiben; `pattern`, `ifExists`
  (`replace|skip|fail`), bereinigte Namen. Keine Erkennung von E-Rechnungen
  ([#12](https://github.com/runnelhq/plugin-pdf/issues/12)). `pdf.info` zählt Anhänge genauso, also auch solche
  an Seiten.
- `pdf.form-read` als Action (Werte je Feldname und Liste der Felder mit Typ) und als Transform (ein Datensatz je
  Datei, ein Feld je Formularfeld): Text, Checkbox, Radio, Auswahl und Liste, volle Namen mit Punkt. XFA-Formulare
  werden erkannt und gemeldet, nicht gelesen.
- Bearbeiten: `pdf.merge` (Dateien oder Seitenbereiche zu einer PDF, Lesezeichen je Datei, doppelte Namen von
  Formularfeldern umbenannt), `pdf.split` (nach Bereichen oder alle n Seiten, Muster für Dateinamen, Liste der
  Dateien) und `pdf.pages` (Seiten auswählen, ordnen, umdrehen und drehen). Geschrieben wird über eine temporäre
  Datei mit `ifExists` (`replace|fail`), geprüft bevor etwas geschrieben wird. `pdf.attachments` schreibt genauso.
- Schützen und Metadaten: `pdf.encrypt` (AES-256, Kennwort zum Öffnen und des Eigentümers, Rechte für Drucken,
  Kopieren und Ändern), `pdf.decrypt` und `pdf.metadata` (Titel, Autor, Betreff, Stichwörter, Ersteller im
  Info-Dictionary und in XMP gleich; verschlüsselte Dateien bleiben verschlüsselt).
- Stempel und Wasserzeichen: `pdf.stamp` setzt Text in einer Standardschrift (Helvetica, Times, Courier, auch fett;
  Zeichen aus Windows-1252) oder ein Bild (PNG mit Transparenz, JPEG) auf ausgewählte Seiten: Lage, Rand, Drehung,
  Farbe, Deckkraft, über oder unter dem Inhalt, aufrecht auch auf gedrehten Seiten. Mit `fontFile` eine eigene
  Schrift (TTF/OTF), eingebettet und lesbar, für jedes Zeichen der Schrift.
- Formular füllen: `pdf.form-fill` setzt Text, Checkbox, Radio, Auswahl und Liste je vollem Feldnamen und zeichnet
  das Erscheinungsbild (Schrift und Größe aus dem Feld, passende Größe, Ausrichtung, mehrzeilig, Kammfelder,
  Rahmen und Hintergrund), mit `fontFile` auch für andere Zeichen; klare Fehler für unbekannte Felder und Werte.
  Mit `flatten: true` wird das Formular danach fester Inhalt: Werte sichtbar und als Text lesbar, Felder entfernt.
- `skrifa` 0.42.1 direkt (Schriften für `pdf.stamp` lesen; dieselbe Version nutzt `hayro-interpret`).
- `flate2` 1.1.11 direkt (PNG für `pdf.stamp` entpacken und packen; dieselbe Version nutzt `lopdf`).
- `getrandom` 0.4.3 direkt (für den Schlüssel von `pdf.encrypt`; dieselbe Version nutzt `lopdf`).
- Grenzen für jede Datei vor dem Lesen: 200 MB, 10.000 Seiten, 2.000.000 Objekte, 64 MB je entpacktem Stream und
  512 MB zusammen, Inhalts-Streams mit höchstens 1.000.000 Operatoren und `q` höchstens 64 tief. Gelesen wird in
  einem eigenen Thread; ein Panic einer Bibliothek beendet nur den Aufruf.
- Machbarkeitsprüfung (P13-0) in `docs/MACHBARKEIT.md`: Rust allein, Text mit `hayro-interpret`, Bearbeiten mit
  `lopdf`.
- Rust-SDK `v0.3.1`, `serde` 1.0.230 (1.0.229 ist zurückgezogen); `lopdf` 0.48.0, `hayro-interpret` 0.7.0, `hayro-syntax` 0.7.2, `kurbo` 0.13.1 (fest gepinnt).
- Erzeuger der Testdateien (`scripts/testdata.py`), Benchmark (`make bench`).
- Fuzz-Ziel aus zufällig veränderten Testdateien (`make fuzz`, wöchentlich in der CI); Test gegen Runnel mit
  Workflow und Katalog des Editors (`make runnel-test`).
