//! The plugin in Runnel itself (RUNNEL_BIN): workflows and pipelines with each building block, a
//! refusal and the catalog.

use runnel_plugin::testing::Project;

#[test]
fn with_runnel() {
    let Some(p) = Project::new(
        concat!(env!("CARGO_MANIFEST_DIR"), "/pdf.plugin.yaml"),
        env!("CARGO_BIN_EXE_pdf"),
    ) else {
        return;
    };
    std::fs::create_dir_all(p.dir.join("in")).unwrap();
    for name in ["pdfa-3.pdf", "scan.pdf", "stamp-rgba.png"] {
        std::fs::copy(
            concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/").to_string() + name,
            p.dir.join("in").join(name),
        )
        .unwrap();
    }
    p.write_file(
        "workflows/info.workflow.yaml",
        r#"kind: Workflow
apiVersion: runnel/v1
parameters:
  - name: FILE
    default: in/pdfa-3.pdf
outputs:
  - name: SUMMARY
    value: "{{ results.info.output.pages }}|{{ results.info.output.pdfa }}|{{ results.info.output.hasText }}|{{ results.info.output.title }}"
actions:
  - id: start
    type: core.start
  - id: info
    type: pdf.info
    with:
      path: "${FILE}"
links:
  - { from: start, to: info }
"#,
    );
    let (out, code) = p.validate();
    assert_eq!(code, 0, "{out}");
    let (out, code) = p.run("workflows/info.workflow.yaml", &[]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains(r#"output SUMMARY = "1|3B|true|Rechnung RE-2026-0815""#),
        "{out}"
    );

    let (out, code) = p.run("workflows/info.workflow.yaml", &["FILE=in/scan.pdf"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(r#"|false|"#), "a scan has no text: {out}");

    // the example of the README: a condition on the link
    p.write_file(
        "workflows/scan.workflow.yaml",
        r#"kind: Workflow
apiVersion: runnel/v1
actions:
  - id: start
    type: core.start
  - id: info
    type: pdf.info
    with:
      path: in/scan.pdf
  - id: scan
    type: core.log
    with:
      message: "{{ results.info.output.pages }} pages without text, probably a scan"
links:
  - { from: start, to: info }
  - { from: info, to: scan, when: "{{ !results.info.output.hasText }}" }
"#,
    );
    let (out, code) = p.validate();
    assert_eq!(code, 0, "{out}");
    let (out, code) = p.run("workflows/scan.workflow.yaml", &[]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("1 pages without text, probably a scan"), "{out}");

    // the pipeline of the README: file.list → pdf.text → core.calculate → core.to-result
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/three-pages.pdf"),
        p.dir.join("in").join("three-pages.pdf"),
    )
    .unwrap();
    p.write_file("pipelines/invoices.pipeline.yaml", INVOICES);
    p.write_file(
        "workflows/invoices.workflow.yaml",
        r#"kind: Workflow
apiVersion: runnel/v1
outputs:
  - name: FOUND
    value: "{{ join(map(results.invoices.output.records, #.name + ':' + string(#.page) + ':' + (#.number ?? '-') + ':' + (#.total ?? '-')), '|') }}"
actions:
  - id: start
    type: core.start
  - id: invoices
    type: core.run-pipeline
    with:
      pipeline: invoices
links:
  - { from: start, to: invoices }
"#,
    );
    let (out, code) = p.validate();
    assert_eq!(code, 0, "{out}");
    let (out, code) = p.run("workflows/invoices.workflow.yaml", &[]);
    assert_eq!(code, 0, "{out}");
    // pdfa-3.pdf has no invoice number, the scan no text
    assert!(
        out.contains(r#"output FOUND = "pdfa-3.pdf:1:-:1.234,47|scan.pdf:1:-:-|three-pages.pdf:1:RE-2026-0815:-""#),
        "{out}"
    );

    // pdf.attachments writes the XML of an e-invoice-like file into a folder
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/attachments.pdf"),
        p.dir.join("in").join("attachments.pdf"),
    )
    .unwrap();
    p.write_file(
        "workflows/xml.workflow.yaml",
        r#"kind: Workflow
apiVersion: runnel/v1
outputs:
  - name: XML
    value: "{{ results.xml.output.attachments[0].name }} {{ results.xml.output.attachments[0].size }} {{ results.xml.output.attachments[0].path }}"
actions:
  - id: start
    type: core.start
  - id: xml
    type: pdf.attachments
    with:
      path: in/attachments.pdf
      pattern: "*.xml"
      folder: out/xml
  - id: read
    type: file.read
    with:
      path: "{{ results.xml.output.attachments[0].path }}"
links:
  - { from: start, to: xml }
  - { from: xml, to: read }
"#,
    );
    let (out, code) = p.validate();
    assert_eq!(code, 0, "{out}");
    let (out, code) = p.run("workflows/xml.workflow.yaml", &[]);
    assert_eq!(code, 0, "{out}");
    let written = std::path::Path::new("out").join("xml").join("factur-x.xml");
    // the log shows outputs as JSON: \ of Windows paths doubled
    let shown = written.display().to_string().replace('\\', "\\\\");
    assert!(
        out.contains(&format!("output XML = \"factur-x.xml 121 {shown}\"")),
        "{out}"
    );
    assert!(
        std::fs::read_to_string(p.dir.join(&written))
            .unwrap()
            .contains("CrossIndustryInvoice")
    );
    // a second run fails: the file exists (ifExists: fail)
    let (out, code) = p.run("workflows/xml.workflow.yaml", &[]);
    assert_ne!(code, 0, "{out}");
    assert!(
        out.contains("factur-x.xml exists in out/xml; set ifExists to replace or skip"),
        "{out}"
    );

    // pdf.form-read as transform: one record per form in the folder forms/
    std::fs::create_dir_all(p.dir.join("forms")).unwrap();
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/form.pdf"),
        p.dir.join("forms").join("form.pdf"),
    )
    .unwrap();
    p.write_file(
        "pipelines/forms.pipeline.yaml",
        r#"kind: Pipeline
apiVersion: runnel/v1
transforms:
  - id: files
    type: file.list
    with:
      folder: forms
  - id: form
    type: pdf.form-read
  - id: result
    type: core.to-result
links:
  - { from: files, to: form }
  - { from: form, to: result }
"#,
    );
    p.write_file(
        "workflows/forms.workflow.yaml",
        r#"kind: Workflow
apiVersion: runnel/v1
outputs:
  - name: FORM
    value: "{{ join(map(results.forms.output.records, #.strasse + '|' + string(#.bezahlt) + '|' + #.zahlart), ';') }}"
actions:
  - id: start
    type: core.start
  - id: forms
    type: core.run-pipeline
    with:
      pipeline: forms
links:
  - { from: start, to: forms }
"#,
    );
    let (out, code) = p.validate();
    assert_eq!(code, 0, "{out}");
    let (out, code) = p.run("workflows/forms.workflow.yaml", &[]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains(r#"output FORM = "Hauptstraße 1|false|Lastschrift""#),
        "{out}"
    );

    // editing: merge with a range, split into single pages, reverse into a new file
    p.write_file(
        "workflows/edit.workflow.yaml",
        r#"kind: Workflow
apiVersion: runnel/v1
outputs:
  - name: EDIT
    value: "{{ results.merge.output.pageCount }}|{{ join(map(results.split.output.files, #.path), ',') }}|{{ results.pages.output.pageCount }}"
actions:
  - id: start
    type: core.start
  - id: merge
    type: pdf.merge
    with:
      files:
        - path: in/pdfa-3.pdf
        - path: in/scan.pdf
          pages: "1"
      output: out/merged.pdf
  - id: split
    type: pdf.split
    with:
      path: "{{ results.merge.output.path }}"
      folder: out/parts
      name: "page-{n}.pdf"
  - id: pages
    type: pdf.pages
    with:
      path: out/merged.pdf
      reverse: true
      rotate: 90
      output: out/reversed.pdf
links:
  - { from: start, to: merge }
  - { from: merge, to: split }
  - { from: split, to: pages }
"#,
    );
    let (out, code) = p.validate();
    assert_eq!(code, 0, "{out}");
    let (out, code) = p.run("workflows/edit.workflow.yaml", &[]);
    assert_eq!(code, 0, "{out}");
    let part = |n: u32| {
        std::path::Path::new("out")
            .join("parts")
            .join(format!("page-{n}.pdf"))
            .display()
            .to_string()
            .replace('\\', "\\\\")
    };
    assert!(
        out.contains(&format!("output EDIT = \"2|{},{}|2\"", part(1), part(2))),
        "{out}"
    );
    for f in ["out/merged.pdf", "out/parts/page-2.pdf", "out/reversed.pdf"] {
        assert!(std::fs::read(p.dir.join(f)).unwrap().starts_with(b"%PDF-"), "{f}");
    }

    // protection and metadata: encrypt, set the title in the encrypted file, decrypt
    p.write_file(
        "workflows/protect.workflow.yaml",
        r#"kind: Workflow
apiVersion: runnel/v1
outputs:
  - name: PROTECT
    value: "{{ results.locked.output.encrypted }}|{{ results.open.output.encrypted }}|{{ results.open.output.title }}"
actions:
  - id: start
    type: core.start
  - id: encrypt
    type: pdf.encrypt
    with:
      path: in/scan.pdf
      userPassword: nur-zum-test
      ownerPassword: eigentuemer-zum-test
      allowCopy: false
      output: out/locked.pdf
  - id: title
    type: pdf.metadata
    with:
      path: out/locked.pdf
      password: nur-zum-test
      title: Gescannt
      output: out/locked.pdf
      ifExists: replace
  - id: locked
    type: pdf.info
    with:
      path: out/locked.pdf
      password: nur-zum-test
  - id: decrypt
    type: pdf.decrypt
    with:
      path: out/locked.pdf
      password: eigentuemer-zum-test
      output: out/open.pdf
  - id: open
    type: pdf.info
    with:
      path: out/open.pdf
links:
  - { from: start, to: encrypt }
  - { from: encrypt, to: title }
  - { from: title, to: locked }
  - { from: locked, to: decrypt }
  - { from: decrypt, to: open }
"#,
    );
    let (out, code) = p.validate();
    assert_eq!(code, 0, "{out}");
    let (out, code) = p.run("workflows/protect.workflow.yaml", &[]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(r#"output PROTECT = "true|false|Gescannt""#), "{out}");

    // stamps: a date from an expression in the text, an image on the first page
    p.write_file(
        "workflows/stamp.workflow.yaml",
        r##"kind: Workflow
apiVersion: runnel/v1
outputs:
  - name: STAMP
    value: "{{ results.logo.output.stamped }}|{{ results.check.output.text }}"
actions:
  - id: start
    type: core.start
  - id: paid
    type: pdf.stamp
    with:
      path: in/pdfa-3.pdf
      text: "PAID {{ formatDate(now(), 'yyyy') }}"
      font: helvetica-bold
      color: "#c00000"
      position: top-right
      output: out/paid.pdf
  - id: logo
    type: pdf.stamp
    with:
      path: out/paid.pdf
      image: in/stamp-rgba.png
      width: 100
      position: bottom-left
      pages: "1"
      output: out/paid.pdf
      ifExists: replace
  - id: check
    type: pdf.text
    with:
      path: out/paid.pdf
      pages: "1"
links:
  - { from: start, to: paid }
  - { from: paid, to: logo }
  - { from: logo, to: check }
"##,
    );
    let (out, code) = p.validate();
    assert_eq!(code, 0, "{out}");
    let (out, code) = p.run("workflows/stamp.workflow.yaml", &[]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains(r#"output STAMP = "1|"#) && out.contains("PAID 20"),
        "{out}"
    );
    assert!(
        out.contains("in/pdfa-3.pdf is PDF/A, which needs embedded fonts"),
        "{out}"
    );

    // pdf.form-fill: values from an expression and a parameter, read again with pdf.form-read
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/form-fill.pdf"),
        p.dir.join("in").join("form-fill.pdf"),
    )
    .unwrap();
    p.write_file(
        "workflows/fill.workflow.yaml",
        r#"kind: Workflow
apiVersion: runnel/v1
parameters:
  - name: CUSTOMER
    default: Bäckerei Groß KG
outputs:
  - name: FORM
    value: "{{ results.filled.output.filled }}|{{ results.check.output.values.name }}|{{ results.check.output.values.bezahlt }}|{{ results.check.output.values.versand }}|{{ join(results.check.output.values.extras, '+') }}"
actions:
  - id: start
    type: core.start
  - id: filled
    type: pdf.form-fill
    with:
      path: in/form-fill.pdf
      values:
        name: ${CUSTOMER}
        plz: "{{ 50000 + 667 }}"
        bezahlt: true
        versand: Abholung
        extras: [Montage, Wartung]
      output: out/filled.pdf
  - id: check
    type: pdf.form-read
    with:
      path: out/filled.pdf
links:
  - { from: start, to: filled }
  - { from: filled, to: check }
"#,
    );
    let (out, code) = p.validate();
    assert_eq!(code, 0, "{out}");
    let (out, code) = p.run("workflows/fill.workflow.yaml", &[]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains(r#"output FORM = "5|Bäckerei Groß KG|true|Abholung|Montage+Wartung""#),
        "{out}"
    );

    // a missing file fails the step with a readable message
    let (out, code) = p.run("workflows/info.workflow.yaml", &["FILE=in/missing.pdf"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("cannot read in/missing.pdf: file not found"), "{out}");

    // The reference reaches the catalog of the editor (GET /api/v1/catalog of runnel serve).
    let catalog = catalog_of(&p);
    for (list, typ) in [
        ("actions", "pdf.info"),
        ("actions", "pdf.text"),
        ("transforms", "pdf.text"),
        ("actions", "pdf.attachments"),
        ("actions", "pdf.form-read"),
        ("transforms", "pdf.form-read"),
        ("actions", "pdf.merge"),
        ("actions", "pdf.split"),
        ("actions", "pdf.pages"),
        ("actions", "pdf.encrypt"),
        ("actions", "pdf.decrypt"),
        ("actions", "pdf.metadata"),
        ("actions", "pdf.stamp"),
        ("actions", "pdf.form-fill"),
    ] {
        let d = catalog[list]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["type"] == typ)
            .unwrap_or_else(|| panic!("{typ} not in the {list} of the catalog"));
        assert!(
            d["errors"].is_string() && d["outputs"].is_array() && d["limits"].is_array(),
            "{d}"
        );
        assert_eq!(d["records"].is_string(), list == "transforms", "{typ}: {d}");
    }
}

const INVOICES: &str = r#"kind: Pipeline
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
"#;

/// Starts runnel serve for the project and returns its catalog.
fn catalog_of(p: &Project) -> serde_json::Value {
    use std::io::{Read, Write};
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut server = p
        .command(&[
            "serve",
            &p.dir.to_string_lossy(),
            "--port",
            &port.to_string(),
            "--triggers",
            "",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let body = loop {
        let got = std::net::TcpStream::connect(("127.0.0.1", port))
            .ok()
            .and_then(|mut c| {
                write!(c, "GET /api/v1/catalog HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n").ok()?;
                let mut text = String::new();
                c.read_to_string(&mut text).ok()?;
                text.starts_with("HTTP/1.0 200")
                    .then(|| text.split_once("\r\n\r\n").map(|(_, b)| b.to_string()))?
            });
        if let Some(b) = got {
            break b;
        }
        assert!(std::time::Instant::now() < deadline, "runnel serve did not answer");
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let _ = server.kill();
    let _ = server.wait();
    serde_json::from_str(&body).unwrap()
}
