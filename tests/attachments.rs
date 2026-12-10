//! pdf.attachments with testdata/attachments.pdf and a file built here: an e-invoice-like XML
//! (AFRelationship, AF, type, dates), attachments on a page and names that must not be used
//! as they are.

mod common;

use runnel_plugin::code;
use runnel_plugin::testing::Client;
use serde_json::{Value, json};

fn attachments(c: &Client, config: Value) -> Result<Value, String> {
    c.execute("pdf.attachments", config).map_err(|e| {
        assert_eq!(e.code, code::ACTION_FAILED, "{e}");
        e.message
    })
}

fn project() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pdf-attachments-{}-{}", std::process::id(), rand()));
    std::fs::create_dir_all(dir.join("in")).unwrap();
    std::fs::write(dir.join("in/built.pdf"), common::attachments()).unwrap();
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/attachments.pdf"),
        dir.join("in/attachments.pdf"),
    )
    .unwrap();
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/helvetica.pdf"),
        dir.join("in/none.pdf"),
    )
    .unwrap();
    dir
}

fn rand() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

/// The test client sends projectDir "."; absolute paths reach the temporary project.
fn at(dir: &std::path::Path, p: &str) -> String {
    dir.join(p).to_string_lossy().into_owned()
}

#[test]
fn list() {
    let dir = project();
    let c = Client::start(&pdf::plugin());
    let out = attachments(&c, json!({"path": at(&dir, "in/built.pdf")})).unwrap();
    let list = out["attachments"].as_array().unwrap();
    let names: Vec<(&str, Value)> = list
        .iter()
        .map(|a| (a["name"].as_str().unwrap(), a["page"].clone()))
        .collect();
    assert_eq!(
        names,
        [
            ("factur-x.xml", Value::Null),
            ("../../evil.txt", Value::Null),
            ("CON", Value::Null),
            ("factur-x.XML", Value::Null),
            ("Notiz:1.txt", json!(1)),
        ],
        "the XML on the page is the same file specification and comes once"
    );
    // size counts the content, not Size in Params (46 there)
    assert_eq!(
        list[0],
        json!({
            "name": "factur-x.xml", "description": "Factur-X invoice", "mimeType": "text/xml", "size": 48,
            "created": "2026-12-10T14:30:05+01:00", "modified": "2026-12-11T08:00:00Z",
            "relationship": "Alternative", "associated": true, "page": null, "path": null,
        })
    );
    assert_eq!(
        (list[4]["size"].as_u64(), list[4]["associated"].as_bool()),
        (Some(12), Some(false))
    );

    // pdf.info counts the same
    assert_eq!(
        c.execute("pdf.info", json!({"path": at(&dir, "in/built.pdf")}))
            .unwrap()["attachments"],
        5
    );

    // pattern, regardless of case
    let out = attachments(&c, json!({"path": at(&dir, "in/built.pdf"), "pattern": "*.xml"})).unwrap();
    assert_eq!(out["attachments"].as_array().unwrap().len(), 2);

    // a file made with pypdf, and one without attachments
    let out = attachments(&c, json!({"path": at(&dir, "in/attachments.pdf")})).unwrap();
    let names: Vec<&str> = out["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Lieferschein Müller.csv", "factur-x.xml"]);
    let out = attachments(&c, json!({"path": at(&dir, "in/none.pdf"), "folder": at(&dir, "out")})).unwrap();
    assert_eq!(out["attachments"], json!([]));
    c.close().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn write() {
    let dir = project();
    let c = Client::start(&pdf::plugin());
    let folder = at(&dir, "out/xml");
    let out = attachments(&c, json!({"path": at(&dir, "in/built.pdf"), "folder": folder})).unwrap();
    let paths: Vec<String> = out["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            std::path::Path::new(a["path"].as_str().unwrap())
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        paths,
        ["factur-x.xml", "evil.txt", "_CON", "factur-x (2).XML", "Notiz_1.txt"]
    );
    let mut written: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    written.sort();
    assert_eq!(
        written,
        ["Notiz_1.txt", "_CON", "evil.txt", "factur-x (2).XML", "factur-x.xml"]
    );
    assert_eq!(
        std::fs::read(dir.join("out/xml/factur-x.xml")).unwrap(),
        b"<?xml version='1.0'?><rsm:CrossIndustryInvoice/>"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("out/xml/Notiz_1.txt")).unwrap(),
        "Prüfvermerk"
    );
    assert!(
        !dir.join("evil.txt").exists() && !dir.join("out/evil.txt").exists(),
        "nothing outside the folder"
    );

    // ifExists: fail (default) before anything is written, skip, replace
    std::fs::write(dir.join("out/xml/factur-x.xml"), "mine").unwrap();
    std::fs::remove_file(dir.join("out/xml/evil.txt")).unwrap();
    let e = attachments(&c, json!({"path": at(&dir, "in/built.pdf"), "folder": folder})).unwrap_err();
    assert!(e.contains("factur-x.xml exists in"), "{e}");
    assert!(e.contains("set ifExists to replace or skip"), "{e}");
    assert!(
        !dir.join("out/xml/evil.txt").exists(),
        "nothing written after the check failed"
    );

    let out = attachments(
        &c,
        json!({"path": at(&dir, "in/built.pdf"), "folder": folder, "ifExists": "skip"}),
    )
    .unwrap();
    assert_eq!(out["attachments"][0]["path"], Value::Null);
    assert!(out["attachments"][1]["path"].as_str().unwrap().ends_with("evil.txt"));
    assert_eq!(
        std::fs::read_to_string(dir.join("out/xml/factur-x.xml")).unwrap(),
        "mine"
    );

    attachments(
        &c,
        json!({"path": at(&dir, "in/built.pdf"), "folder": folder, "ifExists": "replace", "pattern": "factur-x.xml"}),
    )
    .unwrap();
    assert!(
        std::fs::read_to_string(dir.join("out/xml/factur-x.xml"))
            .unwrap()
            .contains("CrossIndustryInvoice")
    );
    let leftovers = std::fs::read_dir(&folder)
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp"))
        .count();
    assert_eq!(leftovers, 0);

    // a folder of the same name always conflicts; wrong options and files fail
    std::fs::create_dir_all(dir.join("out/dirs/factur-x.xml")).unwrap();
    for (config, want) in [
        (
            json!({"path": at(&dir, "in/built.pdf"), "folder": at(&dir, "out/dirs"), "ifExists": "replace"}),
            "factur-x.xml is a folder in",
        ),
        (
            json!({"path": at(&dir, "in/built.pdf"), "ifExists": "overwrite"}),
            "ifExists must be replace, skip or fail, not \"overwrite\"",
        ),
        (json!({"path": at(&dir, "in/missing.pdf")}), "file not found"),
        (
            json!({"path": "testdata/user-password.pdf"}),
            "is protected by a password; set password",
        ),
    ] {
        let e = attachments(&c, config.clone()).unwrap_err();
        assert!(e.contains(want), "{config}: {e}");
    }
    c.close().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
