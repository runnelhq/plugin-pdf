# plugin-pdf – PDF lesen und bearbeiten für Runnel

Runnel-Plugin für PDF-Dateien: Text, Formulare und Anhänge lesen, Dateien zusammenführen, aufteilen, stempeln und
verschlüsseln. Gebaut mit dem [Rust-SDK](https://github.com/runnelhq/sdk-rust),
[lopdf](https://github.com/J-F-Liu/lopdf) (MIT) und [hayro](https://github.com/LaurenzV/hayro) (MIT oder
Apache-2.0). Plan: [Roadmap der Plugins](https://github.com/runnelhq/runnel/blob/main/docs/PLUGINS-ROADMAP.md#pdf-plugin-pdf)
(P13) und die [Issues](https://github.com/runnelhq/plugin-pdf/issues) dieses Repositorys; Befund der
Machbarkeitsprüfung in [docs/MACHBARKEIT.md](docs/MACHBARKEIT.md).

**Stand:** v0.1.0-rc.2 (Release Candidate von v0.1.0) – Lesen und Bearbeiten sind fertig; Erzeugen mit Typst und E-Rechnung kommen später.

| | |
|---|---|
| Namensraum | `pdf` |
| Bausteine | Lesen: Actions `pdf.info`, `pdf.text`, `pdf.attachments` und `pdf.form-read`, Transforms `pdf.text` und `pdf.form-read`. Bearbeiten: Actions `pdf.merge`, `pdf.split`, `pdf.pages`, `pdf.encrypt`, `pdf.decrypt`, `pdf.metadata`, `pdf.stamp` und `pdf.form-fill` (auch flatten) |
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
| `attachments` | integer | Zahl eingebetteter Dateien, des Dokuments und an Seiten (wie `pdf.attachments`) |
| `javascript` | boolean | ob die Datei JavaScript enthält; es wird nie ausgeführt |

„Lesbarer Text“ heißt: mindestens drei Zeichen, und höchstens jedes zehnte Zeichen lässt sich nicht auf Unicode
zurückführen.

Fehler: Datei fehlt, ist keine PDF oder beschädigt, Kennwort fehlt oder ist falsch, eine Grenze ist überschritten.
Die Meldung nennt den Pfad wie im Workflow, z. B. `wrong password for in/invoice.pdf`.

## `pdf.text`

Liest den Text der Seiten, als Action für eine Datei und als Transform für viele (z. B. nach `file.list`).

**Zeilen:** Zeichen auf derselben Grundlinie bilden eine Zeile, von links nach rechts. Eine Lücke von mehr als 0,12
Schriftgröße wird zum Leerzeichen, eine von mehr als 1,5 Schriftgröße zu drei Leerzeichen (Spalten).
- Ligaturen wie `ﬁ` werden zu ihren Buchstaben.
- Gedrehte Seiten und gedrehter Text werden in Leserichtung gelesen.
- Umbrochene Tabellenzellen stehen auf mehreren Zeilen.
- Ein Scan ergibt leeren Text, keinen Fehler; ob eine Datei Text hat, sagt `pdf.info`.

### Action

| Feld | Bedeutung |
|---|---|
| `path` | Datei, relativ zum Projektordner (Pflicht) |
| `password` | Kennwort zum Öffnen (Secret) |
| `pages` | Seiten, z. B. `1-3,7` oder `2-` (bis zum Ende); leer für alle. Seiten hinter dem Ende fallen weg (mit Warnung im Log) |
| `maxChars` | höchstens so viele Zeichen Text, Vorgabe und Grenze 1.000.000; der Rest wird abgeschnitten (`truncated: true`, Warnung im Log) |

Ergebnis: `pageCount` (Seiten der Datei), `pages` (Liste mit `page` und `text` der gelesenen Seiten), `text` (alle
gelesenen Seiten, getrennt durch eine Leerzeile) und `truncated`.

### Transform

Liest für jeden eingehenden Datensatz die Datei aus einem Feld und gibt **einen Datensatz je Seite** weiter: die
Felder des Eingangs mit `page` und `text` (vorhandene Felder dieses Namens werden ersetzt).

| Feld | Bedeutung |
|---|---|
| `field` | Feld mit dem Pfad, Vorgabe `path` (passt zu `file.list`) |
| `password`, `pages` | wie bei der Action, für jede Datei |
| `maxChars` | höchstens so viele Zeichen je Seite (Vorgabe und Grenze 1.000.000) |

Eine Datei, die sich nicht lesen lässt (fehlt, keine PDF, beschädigt, falsches Kennwort, Grenze), geht mit ihrem
Datensatz auf den Fehler-Link; ohne Fehler-Link hält die Pipeline an. Der Transform kann mit `copies:` parallel
laufen.

Beispiel: Rechnungsnummer und Gesamtbetrag aus der ersten Seite aller PDFs im Ordner `in/`:

```yaml
kind: Pipeline
apiVersion: runnel/v1
transforms:
  - id: files
    type: file.list
    with:
      folder: in
      pattern: "*.pdf"
  - id: text
    type: pdf.text
    with:
      field: path
      pages: "1"
  - id: fields
    type: core.calculate
    with:
      fields:
        - { name: number, value: '{{ record.text matches `Rechnungsnummer:\s*\S` ? replaceRegex(record.text, `(?s).*Rechnungsnummer:\s*(\S+).*`, "$1") : nil }}' }
        - { name: total, value: '{{ record.text matches `Gesamtbetrag\s+[\d.,]+ €` ? replaceRegex(record.text, `(?s).*Gesamtbetrag\s+([\d.,]+) €.*`, "$1") : nil }}' }
  - id: result
    type: core.to-result
links:
  - { from: files, to: text }
  - { from: text, to: fields }
  - { from: fields, to: result }
```

`replaceRegex` gibt ohne Treffer den ganzen Text zurück; deshalb prüft `matches` vorher, ob die Angabe auf der Seite
steht, sonst wird das Feld `nil`.

## `pdf.attachments`

Listet die eingebetteten Dateien einer PDF auf und schreibt sie auf Wunsch in einen Ordner. Gefunden werden die
Dateien des Dokuments (Namensbaum `EmbeddedFiles`) und Anhänge an Seiten (Anmerkungen `FileAttachment`); eine
Datei, auf die beides zeigt, kommt einmal.

| Feld | Bedeutung |
|---|---|
| `path` | Datei, relativ zum Projektordner (Pflicht) |
| `password` | Kennwort zum Öffnen (Secret) |
| `pattern` | nur Anhänge, deren Name passt, mit `*` und `?`, ohne Rücksicht auf Groß/klein, z. B. `*.xml`; leer für alle |
| `folder` | Ordner zum Schreiben, relativ zum Projektordner; wird angelegt. Leer: nur auflisten |
| `ifExists` | wenn eine Datei im Ordner existiert: `replace`, `skip` (Pfad `null`) oder `fail` (Vorgabe), geprüft bevor etwas geschrieben wird |

Ergebnis `attachments`, je Datei:

| Feld | Typ | Bedeutung |
|---|---|---|
| `name` | string | Name, wie ihn die PDF angibt |
| `description` | string | Beschreibung, sonst `null` |
| `mimeType` | string | Art des Inhalts, z. B. `text/xml`, sonst `null` |
| `size` | integer | Größe in Bytes (gezählt am Inhalt) |
| `created`, `modified` | datetime | Zeitpunkte, sonst `null` |
| `relationship` | string | Beziehung zum Dokument (`AFRelationship`), z. B. `Alternative`, `Data`, `Source`; sonst `null` |
| `associated` | boolean | ob das Dokument die Datei als zugehörig nennt (`AF`), wie bei E-Rechnungen |
| `page` | integer | Seite eines Anhangs an einer Seite, `null` für Dateien des Dokuments |
| `path` | string | Pfad der geschriebenen Datei; `null` ohne `folder` oder bei `skip` |

**Namen zum Schreiben** werden bereinigt, denn sie stammen aus der Datei:
- Nur der letzte Teil eines Pfades zählt (`../../x.txt` wird zu `x.txt`).
- Zeichen, die Windows nicht erlaubt, und Steuerzeichen werden zu `_`.
- Reservierte Namen wie `CON` oder `COM1` bekommen ein `_` vorangestellt.
- Namen haben höchstens 200 Zeichen.
- Gleiche Namen bekommen ` (2)`, ` (3)` … (ohne Rücksicht auf Groß/klein).

`name` im Ergebnis bleibt der Name aus der PDF. Geschrieben wird über eine temporäre Datei im Ordner.

Beispiel: die XML einer E-Rechnung (ZUGFeRD, Factur-X) ablegen. Eine eigene Erkennung der E-Rechnung gibt es
nicht ([#12](https://github.com/runnelhq/plugin-pdf/issues/12)); die Datei heißt `factur-x.xml`,
`zugferd-invoice.xml` oder `xrechnung.xml`.

```yaml
  - id: xml
    type: pdf.attachments
    with:
      path: in/invoice.pdf
      pattern: "*.xml"
      folder: out/xml
```

Anhänge, die selbst PDFs mit Anhängen sind, werden nicht weiter entpackt.

## `pdf.form-read`

Liest die Felder eines PDF-Formulars (AcroForm) mit ihren Werten, als Action für eine Datei und als Transform für
viele.

| Typ (`type`) | Wert |
|---|---|
| `text` | Text, `null` wenn leer gelassen |
| `checkbox` | `true` oder `false` |
| `radio` | Name der gewählten Option, `null` wenn keine |
| `choice` (Auswahlfeld) | gewählte Option, `null` wenn keine |
| `list` (Liste) | Liste der gewählten Optionen |

Felder heißen mit vollem Namen: die Namen der übergeordneten Felder mit Punkt, z. B. `kunde.name`. Schaltflächen
und Signaturfelder fallen weg. XFA-Formulare werden nur erkannt: Hat die Datei außer XFA auch AcroForm-Felder,
werden diese gelesen (`xfa: true`, Warnung im Log); ohne sie ist es ein Fehler. Eine Datei ohne Formular ergibt
keine Felder, keinen Fehler.

### Action

`path` (Pflicht) und `password` (Secret). Ergebnis: `values` (Wert je Feldname, z. B.
`results.form.output.values['kunde.name']`), `fields` (Liste mit `name`, `type`, `value` in der Reihenfolge des
Formulars) und `xfa`.

### Transform

Liest für jeden eingehenden Datensatz die Datei aus einem Feld (`field`, Vorgabe `path`) und gibt **einen Datensatz
je Datei** weiter: die Felder des Eingangs und je Formularfeld ein Feld (Text als `string`, Checkbox als `bool`,
Liste als `json`). Ein Formularfeld ersetzt ein eingehendes Feld gleichen Namens. Weil Dateien verschiedene Felder
haben können, sind die Felder danach vor dem Lauf nicht bekannt. Nicht lesbare Dateien gehen auf den Fehler-Link.

```yaml
kind: Pipeline
apiVersion: runnel/v1
transforms:
  - id: files
    type: file.list
    with:
      folder: forms
      pattern: "*.pdf"
  - id: form
    type: pdf.form-read
  - id: result
    type: core.to-result
links:
  - { from: files, to: form }
  - { from: form, to: result }
```

## Bearbeiten: `pdf.merge`, `pdf.split`, `pdf.pages`

Die drei Actions schreiben neue PDF-Dateien aus den Seiten vorhandener. Für alle gilt:

- Eingaben werden wie beim Lesen geprüft (Grenzen unten); das Ergebnis hat höchstens 10.000 Seiten.
- Geschrieben wird über eine temporäre Datei im selben Ordner, die erst am Ende umbenannt wird; der Ordner wird
  angelegt. `ifExists`: `fail` (Vorgabe) oder `replace`, geprüft, bevor etwas geschrieben wird.
- Übernommen werden die Seiten mit Inhalt, Links und Anmerkungen (geerbte Ressourcen, Größe und Drehung werden an
  der Seite festgehalten), Formularfelder mit einem Widget auf einer übernommenen Seite und die Metadaten (`Info`)
  der ersten Datei.
- Nicht übernommen werden Lesezeichen, benannte Ziele, JavaScript des Dokuments, XFA-Daten und die Struktur von
  Tagged PDF. Links auf weggelassene Seiten führen ins Leere.
- Das Ergebnis ist **nicht verschlüsselt**, auch wenn eine Eingabe ein Kennwort brauchte (Verschlüsseln kommt mit
  `pdf.encrypt`).

### `pdf.merge`

| Feld | Bedeutung |
|---|---|
| `files` | Liste der Dateien in ihrer Reihenfolge (Pflicht), je Eintrag `path` (Pflicht), `pages` (z. B. `1-3,7` oder `2-`, in dieser Reihenfolge; leer für alle) und `password` (Secret); höchstens 1.000 Dateien und 400 MB zusammen |
| `output` | neue Datei (Pflicht) |
| `ifExists` | `fail` (Vorgabe) oder `replace` |
| `bookmarks` | `files` (Vorgabe): ein Lesezeichen je Datei mit ihrem Namen ohne `.pdf`; `none`: keine |

Ergebnis: `path` (wie in `output`) und `pageCount`. Formularfelder einer späteren Datei, deren Name schon vergeben
ist, bekommen die Nummer ihrer Datei angehängt (`kunde` aus der zweiten Datei wird `kunde_2`); das Log nennt sie.

```yaml
- id: report
  type: pdf.merge
  with:
    files:
      - path: in/deckblatt.pdf
      - path: in/bericht.pdf
        pages: 2-
      - path: "{{ results.anlage.output.path }}"
    output: out/bericht.pdf
```

### `pdf.split`

| Feld | Bedeutung |
|---|---|
| `path`, `password` | Datei (Pflicht) und Kennwort (Secret) |
| `ranges` | eine Datei je Teil, durch Komma getrennt, jeder Teil eine Seite oder ein Bereich, z. B. `1-2,3,4-` |
| `every` | ohne `ranges`: alle n Seiten eine neue Datei (Vorgabe 1, also je Seite) |
| `folder` | Ordner für die neuen Dateien (Pflicht) |
| `name` | Muster der Dateinamen, Vorgabe `{name}-{n}.pdf`: `{name}` Name der Datei ohne `.pdf`, `{n}` Nummer des Teils (mit Nullen vorn, damit die Namen sortieren), `{from}` und `{to}` erste und letzte Seite. Ergibt es einen Namen zweimal, ist das ein Fehler |
| `ifExists` | `fail` (Vorgabe) oder `replace`, für alle Dateien geprüft, bevor die erste geschrieben wird |

Ergebnis: `files`, je Teil `path`, `firstPage`, `lastPage` und `pageCount`. Ein Teil bekommt nur die Objekte seiner
Seiten, nicht die ganze Datei.

### `pdf.pages`

| Feld | Bedeutung |
|---|---|
| `path`, `password` | Datei (Pflicht) und Kennwort (Secret) |
| `pages` | Seiten in der neuen Reihenfolge, z. B. `3,1-2`; eine Seite darf mehrmals vorkommen. Leer: alle |
| `reverse` | Reihenfolge umdrehen (nach `pages`) |
| `rotate` | um so viele Grad im Uhrzeigersinn drehen: `0`, `90`, `180`, `270` (`-90` ist `270`); zur vorhandenen Drehung |
| `rotatePages` | welche Seiten gedreht werden, nach ihrer Nummer in der Datei, z. B. `2,4`; leer: alle |
| `output` | neue Datei (Pflicht); darf `path` sein, um die Datei selbst zu ändern (mit `ifExists: replace`) |
| `ifExists` | `fail` (Vorgabe) oder `replace` |

Ergebnis: `path` und `pageCount`. Seiten hinter dem Ende sind bei allen drei Actions ein Fehler, keine Warnung wie bei
`pdf.text`.

## Schützen und Metadaten: `pdf.encrypt`, `pdf.decrypt`, `pdf.metadata`

Diese Actions ändern eine Datei als Ganzes: Seiten, Lesezeichen, Formular und alles andere bleiben, die Datei wird
neu geschrieben (über eine temporäre Datei, `ifExists` wie oben). `output` darf `path` sein, um die Datei selbst zu
ändern. Ergebnis jeweils `path` und `pageCount`. Kennwörter gehören in Secrets (`${secret:…}`); sie stehen nie in
Meldungen oder im Log.

### `pdf.encrypt`

Verschlüsselt mit AES-256 (Revision 6, PDF 2.0).

| Feld | Bedeutung |
|---|---|
| `path`, `password` | Datei (Pflicht) und ihr Kennwort, falls sie schon eines hat |
| `userPassword` | Kennwort zum Öffnen; leer: die Datei öffnet ohne, mit den Rechten unten |
| `ownerPassword` | Kennwort des Eigentümers (Pflicht), gibt alle Rechte; muss sich von `userPassword` unterscheiden |
| `allowPrint`, `allowCopy`, `allowModify` | Drucken, Kopieren von Text und Bildern, Ändern (Seiten, Kommentare, Formulare) ohne Kennwort des Eigentümers; Vorgabe jeweils `true`. Vorlesen für Barrierefreiheit bleibt immer erlaubt |

Rechte sind eine Bitte an das Anzeigeprogramm; Programme, die sie nicht beachten, können trotzdem drucken oder
kopieren. PDF/A erlaubt keine Verschlüsselung: Bei einer PDF/A-Datei warnt das Log, dass das Ergebnis keine PDF/A
mehr ist.

```yaml
- id: protect
  type: pdf.encrypt
  with:
    path: out/rechnung.pdf
    userPassword: ${secret:PDF_USER}
    ownerPassword: ${secret:PDF_OWNER}
    allowCopy: false
    output: out/rechnung-geschuetzt.pdf
```

### `pdf.decrypt`

Schreibt die Datei ohne Kennwort und Rechte. `password` ist das Kennwort zum Öffnen oder des Eigentümers; Dateien,
die ohne Kennwort öffnen (nur mit Rechten), brauchen keines. Ein falsches Kennwort ist ein Fehler
(`wrong password for …`); eine Datei ohne Verschlüsselung wird unverändert geschrieben, mit Warnung im Log.

### `pdf.metadata`

Setzt `title`, `author`, `subject`, `keywords` und `creator` (Programm, das das Original erzeugt hat). Nicht
angegeben: unverändert; leer (`""`): entfernt. Der Zeitpunkt der Änderung wird auf jetzt gesetzt.

- Geändert wird das Info-Dictionary und, wenn die Datei sie hat, die XMP-Metadaten mit denselben Werten
  (`dc:title`, `dc:creator`, `dc:description`, `pdf:Keywords`, `xmp:CreatorTool`, `xmp:ModifyDate`), unkomprimiert;
  so bleibt eine PDF/A-Datei in diesem Punkt gültig. Lassen sich die XMP-Metadaten einer PDF/A-Datei nicht ändern,
  warnt das Log.
- Eine verschlüsselte Datei (mit `password` geöffnet) bleibt mit denselben Kennwörtern verschlüsselt.

## Stempel und Wasserzeichen: `pdf.stamp`

Setzt einen Text oder ein Bild auf die Seiten, über den Inhalt oder darunter. Wie oben bleibt der Rest der Datei, eine
verschlüsselte Datei bleibt verschlüsselt, `output` darf `path` sein. Ergebnis `path`, `pageCount` und `stamped`
(Zahl der gestempelten Seiten).

| Feld | Bedeutung |
|---|---|
| `path`, `password` | Datei (Pflicht) und ihr Kennwort |
| `text` | Text, mehrere Zeilen mit Zeilenumbruch; Ausdrücke wie `{{ formatDate(now(), 'dd.MM.yyyy') }}` |
| `image` | stattdessen ein Bild (PNG oder JPEG), relativ zum Projektordner; genau eines von `text` und `image` |
| `font` | `helvetica` (Vorgabe), `helvetica-bold`, `times`, `times-bold`, `courier`, `courier-bold`: Standardschriften, die jedes Anzeigeprogramm hat; Zeichen aus Windows-1252 (westeuropäische Sprachen, `€`, `–`), andere sind ein Fehler |
| `fontFile` | stattdessen eine eigene Schrift (TTF oder OTF), relativ zum Projektordner: jedes Zeichen der Schrift geht, z. B. `ő`, `ł`, `→`, `Ж`; die Schrift wird eingebettet |
| `size`, `color` | Größe in Punkt (Vorgabe 24) und Farbe wie `#c00000` (Vorgabe schwarz) |
| `width`, `height` | Größe des Bildes in Punkt (72 je Zoll); eines genügt, das Seitenverhältnis bleibt; ohne: 96 Pixel je Zoll |
| `opacity` | Deckkraft 0 bis 1 (Vorgabe 1) |
| `rotate` | Drehung in Grad gegen den Uhrzeigersinn, z. B. `45` für eine Diagonale |
| `position`, `margin` | `center` (Vorgabe), `top`, `bottom`, `left`, `right`, `top-left` …; Abstand zum Rand in Punkt (Vorgabe 36) |
| `pages` | Seiten wie `1` oder `2-`; leer: alle |
| `layer` | `over` (Vorgabe) oder `under`: unter dem Inhalt wie ein Wasserzeichen; verdeckt, wo die Seite einen Hintergrund malt (z. B. Scans) |

Die Lage gilt für die Seite, wie sie angezeigt wird: Auf einer gedrehten Seite steht der Stempel aufrecht oben rechts.
Bilder mit Transparenz (PNG mit Alpha oder transparenter Palettenfarbe) bleiben transparent; jedes Bild steht nur
einmal in der Datei, auch auf vielen Seiten. Die Standardschriften werden nicht eingebettet; bei einer PDF/A-Datei
warnt das Log deshalb, dass das Ergebnis keine PDF/A mehr ist. Eine Schrift aus `fontFile` (bis 20 MB) wird ganz
eingebettet (Type0 mit `Identity-H` und `ToUnicode`), damit bleibt der Text lesbar und durchsuchbar. Die Lizenz
der Schrift muss das Einbetten erlauben (`fsType`), sonst ist es ein Fehler; Sammlungen (`.ttc`) und variable
Schriften mit CFF2 gehen nicht.

```yaml
- id: paid
  type: pdf.stamp
  with:
    path: out/rechnung.pdf
    text: "BEZAHLT {{ formatDate(now(), 'dd.MM.yyyy') }}"
    font: helvetica-bold
    color: "#c00000"
    rotate: 15
    position: top-right
    pages: "1"
    output: out/rechnung.pdf
    ifExists: replace
```

## Formular füllen: `pdf.form-fill`

Setzt Felder eines PDF-Formulars (AcroForm) und zeichnet ihr Erscheinungsbild neu, damit jedes Anzeigeprogramm die
Werte zeigt. Wie oben bleibt der Rest der Datei, eine verschlüsselte Datei bleibt verschlüsselt, `output` darf
`path` sein. Ergebnis `path`, `pageCount` und `filled` (Zahl der gesetzten Felder).

| Feld | Bedeutung |
|---|---|
| `path`, `password` | Datei (Pflicht) und ihr Kennwort |
| `values` | Werte je vollem Feldnamen (Pflicht), so wie `pdf.form-read` sie liefert: Text (Zahlen werden Text), `true`/`false` für Checkboxen, Name der Option für Radio und Auswahl, Liste von Optionen für Listen. Leerer Text, leere Liste oder `null` leert das Feld. Nicht genannte Felder bleiben |
| `fontFile` | eigene Schrift (TTF/OTF) für alle gefüllten Felder, eingebettet; für Zeichen außerhalb von Windows-1252 |
| `flatten` | `true`: nach dem Füllen das Formular in festen Inhalt umwandeln; die Werte bleiben sichtbar und als Text lesbar (`pdf.text`), die Felder sind weg. Mit leerem `values` nur umwandeln |

- **Erscheinungsbild:** Für Text- und Auswahlfelder zeichnet das Plugin Hintergrund und Rahmen (`MK`, `BS`), Text in
  Schrift, Größe und Farbe aus `DA` (Größe 0: passend zur Höhe, kleiner bei langem Text), Ausrichtung (`Q`),
  mehrzeilig mit Umbruch, Kammfelder (`comb`) und Listen mit markierter Auswahl; Kennwortfelder zeigen `*`.
  Checkboxen und Radio schalten auf ihre vorhandenen Zustände.
- **Schriften:** Felder in Helvetica (Arial), Times oder Courier behalten ihre Schrift; andere werden in Helvetica
  gezeigt, mit Warnung im Log. Zeichen außerhalb von Windows-1252 sind ein Fehler, außer mit `fontFile`.
- **Fehler:** Unbekannte Felder (mit Liste der vorhandenen), falscher Typ, Option nicht vorhanden, Text länger als
  `MaxLen` des Felds oder 10.000 Zeichen, Schaltflächen und Signaturfelder. Dann wird nichts geschrieben.
- **flatten:** Jedes sichtbare Feld wird so in den Seiteninhalt übernommen, wie es erscheint (auch Checkboxen,
  Radio und Listen); versteckte Felder fallen weg, ebenso das Formular selbst. Felder, die ein Anzeigeprogramm
  selbst zeichnen müsste (`NeedAppearances`, z. B. von anderen Programmen gefüllt), zeichnet das Plugin vorher.
- **XFA:** Hat die Datei auch AcroForm-Felder, wird XFA entfernt (Warnung im Log), damit Anzeigeprogramme die
  gefüllten Felder zeigen; reine XFA-Formulare sind ein Fehler. Signaturen werden durch das Füllen ungültig
  (Warnung im Log).

```yaml
- id: fill
  type: pdf.form-fill
  with:
    path: forms/auftrag.pdf
    values:
      kunde.name: "{{ results.kunde.output.name }}"
      bezahlt: true
      versand: Abholung
      extras: [Montage, Wartung]
    output: out/auftrag.pdf
```

## Grenzen

Jede Datei wird vor dem Lesen geprüft (Befund in [docs/MACHBARKEIT.md](docs/MACHBARKEIT.md#bösartige-und-kaputte-dateien)):

| Grenze | Wert |
|---|---|
| Dateigröße | 200 MB |
| Seiten / Objekte | 10.000 / 2.000.000 |
| Entpackter Stream | 64 MB je Stream, 512 MB für alle Streams außer Bildern zusammen |
| Inhalts-Streams (Seiten, Formulare, Muster, Type-3-Zeichen) | höchstens 1.000.000 Operatoren, `q` höchstens 64 tief verschachtelt, müssen sich lesen lassen |
| Text einer Seite lesen | höchstens 5.000.000 Zeichenschritte und 10 Sekunden je Seite, z. B. bei Formularen, die sich gegenseitig zeichnen |
| Verschachtelung von Objekten | 100 (in `lopdf`) |

Erst danach liest `hayro` eine neu geschriebene, bereinigte Fassung der Datei – in einem eigenen Thread mit 64 MB
Stack. Ein Fehler im Inneren einer Bibliothek (Panic) beendet nur den Aufruf mit
`the PDF could not be read (internal error, see the log)`, nicht das Plugin.

## In Tests von Workflows

`runnel test` (ab Runnel 1.1) führt Schritte, die Dateien lesen oder schreiben, nur auf Wunsch aus. Das gilt auch für
alle Bausteine dieses Plugins: Entweder ersetzt ein Mock den Schritt, oder `allowExternal` nennt ihn, und er läuft
wirklich.

```yaml
# tests/rechnung.test.yaml
kind: Test
apiVersion: runnel/v1
workflow: rechnung
allowExternal: [info]      # Schritt mit pdf.info liest die Datei wirklich
expect:
  status: success
  outputs: { PAGES: 1 }
```

## Installieren

1. Archiv für das System aus den [Releases](https://github.com/runnelhq/plugin-pdf/releases) laden
   (`runnel-plugin-pdf_<version>_windows_amd64.zip` oder `…_linux_amd64.zip`, statisch gebaut und damit unabhängig von der
   Linux-Distribution) und mit `SHA256SUMS` prüfen.
2. In den Ordner `plugins/` des Projekts entpacken; es entsteht `plugins/pdf/` mit `pdf.plugin.yaml`, Programm,
   `LICENSE`, `README.md` und `THIRD_PARTY_NOTICES`.
3. Freigeben:

```bash
runnel plugins trust D:/flows
```

Selbst bauen: `make dist` (Linux) bzw. `scripts/dist.sh x86_64-pc-windows-msvc` unter Windows.

## Entwickeln

Das Rust-SDK kommt als Git-Tag (`v0.4.0`, siehe `Cargo.toml`); die Bibliotheken für PDF sind fest gepinnt
(`hayro-interpret` ist laut eigener Beschreibung noch in Entwicklung). Regeln für Beiträge: [AGENTS.md](AGENTS.md).

| Zweck | Befehl |
|---|---|
| Tests (Dateien aus `testdata/`, Kennwörter, Ablehnungen, präparierte Dateien) | `make test` |
| Lint (rustfmt, Clippy für Linux- und Windows-Code) | `make lint` |
| Benchmark (Seiten je Sekunde von `pdf.text`) | `make bench` |
| Zufällig veränderte Dateien durch Lesen und Bearbeiten (in der CI mit 200.000 Durchläufen: wöchentlich oder von Hand über den Workflow `CI`, „Run workflow“) | `make fuzz FUZZ_ITERATIONS=20000` |
| Lizenzen und Schwachstellen | `make deny` |
| Release-Archiv mit Lizenzhinweisen und `SHA256SUMS` | `make dist`; Release: Tag `vX.Y.Z` passend zu `version` in `pdf.plugin.yaml` (Workflow `release.yml`) |
| Test gegen Runnel (Workflows mit `pdf.info`, `pdf.attachments`, `pdf.merge`, `pdf.split`, `pdf.pages`, `pdf.encrypt`, `pdf.metadata`, `pdf.decrypt`, `pdf.stamp` und `pdf.form-fill`, Pipelines mit `pdf.text` und `pdf.form-read`, Katalog des Editors) | `make runnel-test RUNNEL_BIN=../runnel/bin/runnel` |

Herkunft der Testdateien: [testdata/README.md](testdata/README.md); neu erzeugen mit `scripts/testdata.py`.
