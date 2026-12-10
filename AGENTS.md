# AGENTS.md – Hinweise für KI-Agenten

Runnel-Plugin `pdf` in Rust (P13 der [Roadmap der Plugins](https://github.com/runnelhq/runnel/blob/main/docs/PLUGINS-ROADMAP.md#pdf-plugin-pdf)).
Es gelten die Regeln aus [AGENTS.md von Runnel](https://github.com/runnelhq/runnel/blob/main/AGENTS.md) sinngemäß
(Sprache, PR-Arten, Größe, Tests, Sicherheit, Abhängigkeiten). Hier nur, was für dieses Repository dazukommt.

## Befehle

| Zweck | Befehl |
|---|---|
| Tests | `make test` (mit `RUNNEL_BIN=…` auch gegen Runnel) |
| Lint | `make lint` (Clippy auch für `x86_64-pc-windows-msvc`: `rustup target add x86_64-pc-windows-msvc`) |
| Formatieren | `make fmt` |
| Fuzzing | `make fuzz FUZZ_ITERATIONS=20000` |
| Benchmark | `make bench` |
| Testdateien neu erzeugen | `python3 scripts/testdata.py` (LibreOffice, Chromium, reportlab, pypdf …); danach `make test` |
| Lizenzen und Schwachstellen | `make deny` |

**Vor jedem Push:** `make lint` und `make test` grün.

## Struktur

| Pfad | Inhalt |
|---|---|
| `src/limits.rs` | Grenzen, Pfade relativ zum Projektordner, Datei lesen, Thread mit eigenem Stack (fängt Panics) |
| `src/guard.rs` | Vorprüfung mit `lopdf`: Laden mit Kennwort und Grenzen, jeden Stream mit Grenze entpacken, Inhalts-Streams prüfen; liefert die bereinigte Fassung für `hayro` |
| `src/text.rs` | Text je Seite mit `hayro-interpret` und eigener Zeilenbildung |
| `src/info.rs` | Action `pdf.info` |
| `src/extract.rs` | `pdf.text` als Action und Transform |
| `src/pages.rs` | Auswahl von Seiten (`1-3,7`, `10-`) |
| `src/form.rs` | `pdf.form-read` als Action und Transform: Felder des AcroForm mit geerbten Werten, XFA erkennen |
| `src/assemble.rs` | Neues Dokument aus Seiten geprüfter Dokumente: eigene Nummerierung, geerbte Attribute, Formularfelder der Seiten mit eindeutigen Namen, Lesezeichen; `slim` für Teile von `pdf.split` |
| `src/merge.rs`, `src/split.rs`, `src/arrange.rs` | Actions `pdf.merge`, `pdf.split`, `pdf.pages` |
| `src/protect.rs` | Actions `pdf.encrypt` (AES-256, R6) und `pdf.decrypt`; `rewrite`: geprüfte Datei ändern und neu schreiben |
| `src/metadata.rs` | Action `pdf.metadata`: Info-Dictionary und XMP gleich setzen |
| `src/stamp.rs` | Action `pdf.stamp`: Text oder Bild je Seite, Lage in Leserichtung (auch bei `/Rotate`), über oder unter dem Inhalt |
| `src/fill.rs` | Action `pdf.form-fill`: Felder mit geerbten Angaben, Werte setzen, Erscheinungsbild von Text und Auswahl zeichnen |
| `src/flatten.rs` | Formular flatten: Erscheinungsbild jedes Widgets in den Seiteninhalt, Widgets und AcroForm entfernen |
| `src/fontfile.rs` | Eigene Schrift (TTF/OTF) mit `skrifa` prüfen, Zeichen zu Glyphen, einbetten als Type0 mit `ToUnicode` |
| `src/fonts.rs`, `src/image.rs` | Breiten der Standardschriften und WinAnsi (aus den AFM von reportlab); PNG und JPEG lesen mit Grenzen, Alpha als SMask |
| `src/output.rs` | Dateien schreiben über eine temporäre Datei, `ifExists` |
| `src/attachments.rs` | Action `pdf.attachments`: Anhänge finden, Namen bereinigen, schreiben mit `ifExists` |
| `tests/` | `info.rs` (Dateien, Kennwörter, Ablehnungen, präparierte Dateien), `text.rs`, `attachments.rs`, `form.rs`, `edit.rs`, `protect.rs`, `stamp.rs`, `fill.rs`, `fuzz.rs`, `bench.rs`, `with_runnel.rs`; Helfer und präparierte Dateien in `common/` |
| `testdata/` | selbst erzeugte PDFs, Bilder und Schriften, Herkunft in `testdata/README.md`, Erzeuger `scripts/testdata.py` |
| `docs/MACHBARKEIT.md` | Befund P13-0 |

## Regeln

- **Nie eine Datei an `hayro` ohne `guard::open`:** `hayro` hat keine eigenen Grenzen für Verschachtelung und
  Entpacken; es liest nur `Checked::clean_bytes()`, und nur innerhalb von `limits::with_stack`.
- **Bibliotheken für PDF fest pinnen** (`=`); ein Update von `hayro-*` mit `make fuzz FUZZ_ITERATIONS=20000` prüfen.
- **Testdateien nur selbst erzeugt**, ohne echte Daten; Herkunft in `testdata/README.md`, Erzeugung in
  `scripts/testdata.py`. Bösartige Dateien erzeugen die Tests (`tests/common/mod.rs`).
- **Fehlermeldungen** englisch, mit dem Pfad wie im Workflow, ohne Interna der Bibliotheken.
- **Commits und PRs deutsch**, Format `<Schritt>: <Inhalt>`, z. B. `P13a2: …`; der PR schließt sein Issue.
