//! pdf.info with the files in testdata/, refusals and crafted files.

mod common;

use runnel_plugin::Cancel;
use runnel_plugin::code;
use runnel_plugin::testing::{Client, check_references};
use serde_json::{Value, json};

fn info(c: &Client, path: &str, password: &str) -> Result<Value, String> {
    c.execute("pdf.info", json!({"path": path, "password": password}))
        .map_err(|e| {
            assert_eq!(e.code, code::ACTION_FAILED, "{e}");
            e.message
        })
}

#[test]
fn files() {
    let c = Client::start(&pdf::plugin());
    let i = info(&c, "testdata/helvetica.pdf", "").unwrap();
    assert_eq!(i["pages"], 1);
    assert_eq!(i["hasText"], true);
    assert_eq!(i["textPages"], 1);
    assert_eq!(i["encrypted"], false);
    assert_eq!(i["pdfa"], Value::Null);
    assert_eq!(i["javascript"], false);
    assert_eq!(
        (i["formFields"].as_u64(), i["attachments"].as_u64()),
        (Some(0), Some(0))
    );
    assert!(i["producer"].as_str().unwrap().contains("ReportLab"), "{i}");

    let i = info(&c, "testdata/three-pages.pdf", "").unwrap();
    assert_eq!((i["pages"].as_u64(), i["textPages"].as_u64()), (Some(3), Some(3)));
    for f in ["chromium.pdf", "rotated.pdf"] {
        assert_eq!(info(&c, &format!("testdata/{f}"), "").unwrap()["hasText"], true, "{f}");
    }
    // a scan and fonts without a text mapping: no text one can use
    for f in ["scan.pdf", "no-tounicode.pdf"] {
        let i = info(&c, &format!("testdata/{f}"), "").unwrap();
        assert_eq!(
            (i["hasText"].as_bool(), i["textPages"].as_u64()),
            (Some(false), Some(0)),
            "{f}: {i}"
        );
    }
    assert_eq!(info(&c, "testdata/attachments.pdf", "").unwrap()["attachments"], 2);
    let i = info(&c, "testdata/form.pdf", "").unwrap();
    assert_eq!((i["formFields"].as_u64(), i["xfa"].as_bool()), (Some(4), Some(false)));

    let i = info(&c, "testdata/pdfa-3.pdf", "").unwrap();
    assert_eq!(i["pdfa"], "3B");
    assert_eq!(i["title"], "Rechnung RE-2026-0815");

    let i = info(&c, &common::testdata("javascript-metadata.pdf"), "").unwrap();
    assert_eq!(i["javascript"], true);
    assert_eq!(i["author"], "Müller & Söhne GmbH");
    assert_eq!(i["keywords"], "Rechnung, Test");
    assert_eq!(i["created"], "2026-12-10T14:30:05+01:00");
    assert_eq!(i["modified"], "2026-12-11T08:00:00Z");
    c.close().unwrap();
}

#[test]
fn passwords() {
    let c = Client::start(&pdf::plugin());
    // only an owner password: opens, but is encrypted
    let i = info(&c, "testdata/owner-password.pdf", "").unwrap();
    assert_eq!(
        (i["encrypted"].as_bool(), i["hasText"].as_bool()),
        (Some(true), Some(true))
    );
    let e = info(&c, "testdata/user-password.pdf", "").unwrap_err();
    assert_eq!(e, "testdata/user-password.pdf is protected by a password; set password");
    let e = info(&c, "testdata/user-password.pdf", "falsch").unwrap_err();
    assert_eq!(e, "wrong password for testdata/user-password.pdf");
    let i = info(&c, "testdata/user-password.pdf", "geheim").unwrap();
    assert_eq!((i["encrypted"].as_bool(), i["pages"].as_u64()), (Some(true), Some(1)));
    // the password is not in the log
    assert!(!c.log().iter().any(|l| l.contains("geheim")));
    c.close().unwrap();
}

#[test]
fn refusals() {
    let c = Client::start(&pdf::plugin());
    let dir = std::env::temp_dir().join(format!("pdf-info-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let text = dir.join("note.pdf");
    std::fs::write(&text, "no PDF").unwrap();
    let broken = dir.join("broken.pdf");
    std::fs::write(&broken, b"%PDF-1.7\n1 0 obj << /Type /Catalog").unwrap();
    for (path, want) in [
        (
            "testdata/missing.pdf".to_string(),
            "cannot read testdata/missing.pdf: file not found".to_string(),
        ),
        ("testdata".to_string(), "testdata is not a file".to_string()),
        (
            text.to_string_lossy().into(),
            format!("{} is not a PDF", text.to_string_lossy()),
        ),
        (
            broken.to_string_lossy().into(),
            format!(
                "cannot read {}: the file is damaged or not a valid PDF",
                broken.to_string_lossy()
            ),
        ),
        ("".to_string(), "path is empty".to_string()),
    ] {
        assert_eq!(info(&c, &path, "").unwrap_err(), want, "{path}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
    c.close().unwrap();
}

#[test]
fn crafted_files_do_not_crash() {
    for (what, data, want) in common::crafted() {
        let r = pdf::limits::with_stack(move || pdf::info::inspect(&data, "", "x.pdf", &Cancel::default()));
        match (r, want) {
            (Ok(_), None) => {}
            (Err(e), Some(w)) => assert!(e.contains(w), "{what}: {e}"),
            (r, w) => panic!("{what}: got {:?}, want {w:?}", r.map(|_| "ok")),
        }
    }
}

#[test]
fn reference_and_schema() {
    check_references(&pdf::plugin()).unwrap();
    let c = Client::start(&pdf::plugin());
    let d = c.describe().unwrap();
    let a = &d["actions"][0];
    assert_eq!(a["type"], "pdf.info");
    assert_eq!(a["schema"]["required"], json!(["path"]));
    assert_eq!(a["schema"]["properties"]["password"]["format"], "runnel-secret");
    // Runnel checks fixed paths in composite actions by this mark (ADR 0034)
    for a in d["actions"].as_array().unwrap() {
        let p = &a["schema"]["properties"];
        for field in ["path", "output", "folder", "image", "fontFile"] {
            if p[field].is_object() {
                assert_eq!(p[field]["x-runnel-path"], true, "{} {field}", a["type"]);
            }
        }
        if a["type"] == "pdf.merge" {
            assert_eq!(p["files"]["items"]["properties"]["path"]["x-runnel-path"], true);
        }
    }
    c.close().unwrap();
}

#[test]
fn version_matches_plugin_yaml() {
    let yaml = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/pdf.plugin.yaml")).unwrap();
    assert!(
        yaml.lines().any(|l| l == format!("version: {}", pdf::VERSION)),
        "pdf.plugin.yaml has another version than {}",
        pdf::VERSION
    );
}
