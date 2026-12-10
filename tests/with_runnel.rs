//! The plugin in Runnel itself (RUNNEL_BIN): a workflow with pdf.info, a refusal and the catalog.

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
    for name in ["pdfa-3.pdf", "scan.pdf"] {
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

    // a missing file fails the step with a readable message
    let (out, code) = p.run("workflows/info.workflow.yaml", &["FILE=in/missing.pdf"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("cannot read in/missing.pdf: file not found"), "{out}");

    // The reference reaches the catalog of the editor (GET /api/v1/catalog of runnel serve).
    let catalog = catalog_of(&p);
    let d = catalog["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["type"] == "pdf.info")
        .unwrap_or_else(|| panic!("pdf.info not in the catalog"));
    assert!(
        d["errors"].is_string() && d["outputs"].is_array() && d["limits"].is_array(),
        "{d}"
    );
}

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
