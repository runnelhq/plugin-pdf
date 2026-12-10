# Änderungen

## v0.1.0 (unveröffentlicht)

- Action `pdf.info`: Seitenzahl, Version, Metadaten (Titel, Autor, Zeitpunkte als RFC 3339 …), Verschlüsselung,
  PDF/A-Stufe, ob die Seiten lesbaren Text haben (`hasText`, `textPages`; `false` bei Scans), Zahl der
  Formularfelder und Anhänge, XFA und JavaScript. Kennwort zum Öffnen über `password` (Secret).
- Grenzen für jede Datei vor dem Lesen: 200 MB, 10.000 Seiten, 2.000.000 Objekte, 64 MB je entpacktem Stream und
  512 MB zusammen, Inhalts-Streams mit höchstens 1.000.000 Operatoren und `q` höchstens 64 tief. Gelesen wird in
  einem eigenen Thread; ein Panic einer Bibliothek beendet nur den Aufruf.
- Machbarkeitsprüfung (P13-0) in `docs/MACHBARKEIT.md`: Rust allein, Text mit `hayro-interpret`, Bearbeiten mit
  `lopdf`.
- Rust-SDK `v0.3.1`, `serde` 1.0.230 (1.0.229 ist zurückgezogen); `lopdf` 0.48.0, `hayro-interpret` 0.7.0, `hayro-syntax` 0.7.2, `kurbo` 0.13.1 (fest gepinnt).
- Fuzz-Ziel aus zufällig veränderten Testdateien (`make fuzz`, wöchentlich in der CI); Test gegen Runnel mit
  Workflow und Katalog des Editors (`make runnel-test`).
