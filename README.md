# plugin-pdf – PDF lesen und bearbeiten für Runnel

Runnel-Plugin für PDF-Dateien: Text, Formulare und Anhänge lesen, Dateien zusammenführen, aufteilen, stempeln und
verschlüsseln. Gebaut mit dem [Rust-SDK](https://github.com/runnelhq/sdk-rust),
[lopdf](https://github.com/J-F-Liu/lopdf) (MIT) und [hayro](https://github.com/LaurenzV/hayro) (MIT oder
Apache-2.0). Plan: [Roadmap der Plugins](https://github.com/runnelhq/runnel/blob/main/docs/PLUGINS-ROADMAP.md#pdf-plugin-pdf)
(P13) und die [Issues](https://github.com/runnelhq/plugin-pdf/issues) dieses Repositorys; Befund der
Machbarkeitsprüfung in [docs/MACHBARKEIT.md](docs/MACHBARKEIT.md).

**Stand:** in Arbeit für v0.1.0 (Lesen); noch kein Release.

| | |
|---|---|
| Namensraum | `pdf` |
| Bausteine | Action `pdf.info`; geplant für v0.1.0: `pdf.text`, `pdf.attachments`, `pdf.form-read`; danach Bearbeiten: `pdf.merge`, `pdf.split`, `pdf.pages`, `pdf.encrypt`, `pdf.decrypt`, `pdf.metadata`, `pdf.stamp`, `pdf.form-fill` |
| Später | Erzeugen mit Typst (`pdf.output`, `pdf.render`), E-Rechnung in der PDF erkennen |
| Runnel | Dateinamen nach ADR 0032; die Datei `pdf.plugin.yaml` verlangt `requires: ">=1.0"` |
| Lizenz | MIT |

## Beispiel

```yaml
kind: Workflow
apiVersion: runnel/v1
actions:
  - id: start
    type: core.start
  - id: info
    type: pdf.info
    with:
      path: in/invoice.pdf
  - id: scan
    type: core.log
    with:
      message: "{{ results.info.output.pages }} pages without text, probably a scan"
links:
  - { from: start, to: info }
  - { from: info, to: scan, when: "{{ !results.info.output.hasText }}" }
```

## `pdf.info`

Liest Seitenzahl, Metadaten und den Inhalt einer PDF, ohne den Text auszugeben.

| Feld | Bedeutung |
|---|---|
| `path` | Datei, relativ zum Projektordner (Pflicht) |
| `password` | Kennwort zum Öffnen, z. B. `${secret:PDF_PASSWORD}`; nur für Dateien mit Kennwort zum Öffnen nötig |

Ergebnis (`results.<id>.output`):

| Feld | Typ | Bedeutung |
|---|---|---|
| `pages` | integer | Seitenzahl |
| `version` | string | PDF-Version, z. B. `1.7` |
| `title`, `author`, `subject`, `keywords`, `creator`, `producer` | string | aus den Metadaten, `null`, wenn nicht gesetzt |
| `created`, `modified` | datetime | Zeitpunkte aus den Metadaten (RFC 3339), `null`, wenn nicht gesetzt oder ungültig |
| `encrypted` | boolean | verschlüsselt, auch ohne Kennwort zum Öffnen (nur mit Kennwort des Eigentümers) |
| `pdfa` | string | Teil und Stufe von PDF/A aus den XMP-Metadaten, z. B. `3B`; sonst `null` |
| `hasText` | boolean | ob eine Seite lesbaren Text hat; `false` bei Scans und Schriften ohne Zuordnung zu Unicode |
| `textPages` | integer | Zahl der Seiten mit lesbarem Text |
| `formFields` | integer | Zahl der Formularfelder |
| `xfa` | boolean | XFA-Formular (kann `pdf.form-read` nicht lesen) |
| `attachments` | integer | Zahl eingebetteter Dateien |
| `javascript` | boolean | ob die Datei JavaScript enthält; es wird nie ausgeführt |

„Lesbarer Text“ heißt: mindestens drei Zeichen, und höchstens jedes zehnte Zeichen lässt sich nicht auf Unicode
zurückführen.

Fehler: Datei fehlt, ist keine PDF oder beschädigt, Kennwort fehlt oder ist falsch, eine Grenze ist überschritten.
Die Meldung nennt den Pfad wie im Workflow, z. B. `wrong password for in/invoice.pdf`.

## Grenzen

Jede Datei wird vor dem Lesen geprüft (Befund in [docs/MACHBARKEIT.md](docs/MACHBARKEIT.md#bösartige-und-kaputte-dateien)):

| Grenze | Wert |
|---|---|
| Dateigröße | 200 MB |
| Seiten / Objekte | 10.000 / 2.000.000 |
| Entpackter Stream | 64 MB je Stream, 512 MB für alle Streams außer Bildern zusammen |
| Inhalts-Streams (Seiten, Formulare, Muster, Type-3-Zeichen) | höchstens 1.000.000 Operatoren, `q` höchstens 64 tief verschachtelt, müssen sich lesen lassen |
| Verschachtelung von Objekten | 100 (in `lopdf`) |

Erst danach liest `hayro` eine neu geschriebene, bereinigte Fassung der Datei – in einem eigenen Thread mit 64 MB
Stack. Ein Fehler im Inneren einer Bibliothek (Panic) beendet nur den Aufruf mit
`the PDF could not be read (internal error, see the log)`, nicht das Plugin.

## Installieren

1. Archiv für das System aus den [Releases](https://github.com/runnelhq/plugin-pdf/releases) laden
   (`runnel-plugin-pdf_<version>_windows_amd64.zip` oder `…_linux_amd64.zip`) und mit `SHA256SUMS` prüfen.
2. In den Ordner `plugins/` des Projekts entpacken; es entsteht `plugins/pdf/` mit `pdf.plugin.yaml`, Programm,
   `LICENSE`, `README.md` und `THIRD_PARTY_NOTICES`.
3. Freigeben:

```bash
runnel plugins trust D:/flows
```

Selbst bauen: `make dist` (Linux) bzw. `scripts/dist.sh x86_64-pc-windows-msvc` unter Windows.

## Entwickeln

Das Rust-SDK kommt als Git-Tag (`v0.3.0`, siehe `Cargo.toml`); die Bibliotheken für PDF sind fest gepinnt
(`hayro-interpret` ist laut eigener Beschreibung noch in Entwicklung). Regeln für Beiträge: [AGENTS.md](AGENTS.md).

| Zweck | Befehl |
|---|---|
| Tests (Dateien aus `testdata/`, Kennwörter, Ablehnungen, präparierte Dateien) | `make test` |
| Lint (rustfmt, Clippy für Linux- und Windows-Code) | `make lint` |
| Zufällig veränderte Dateien (wöchentlich in der CI mit 200.000 Durchläufen) | `make fuzz FUZZ_ITERATIONS=20000` |
| Lizenzen und Schwachstellen | `make deny` |
| Release-Archiv mit Lizenzhinweisen und `SHA256SUMS` | `make dist`; Release: Tag `v0.1.0` (Workflow `release.yml`) |
| Test gegen Runnel (Workflow mit `pdf.info`, Katalog des Editors) | `make runnel-test RUNNEL_BIN=../runnel/bin/runnel` |

Herkunft der Testdateien: [testdata/README.md](testdata/README.md).
