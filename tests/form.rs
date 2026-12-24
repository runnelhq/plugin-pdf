//! pdf.form-read as action and transform with testdata/form.pdf and forms built here.

mod common;

use runnel_plugin::testing::Client;
use runnel_plugin::{Batch, Field, InitInput, RecordSchema, TO_ERROR, TO_MAIN, Value, code};
use serde_json::{Value as Json, json};

fn form(c: &Client, path: &str) -> Result<Json, String> {
    c.execute("pdf.form-read", json!({"path": path})).map_err(|e| {
        assert_eq!(e.code, code::ACTION_FAILED, "{e}");
        e.message
    })
}

fn project() -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("pdf-form-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("built.pdf"), common::form(false, false)).unwrap();
    std::fs::write(dir.join("hybrid.pdf"), common::form(true, false)).unwrap();
    std::fs::write(dir.join("xfa.pdf"), common::form(true, true)).unwrap();
    dir
}

fn at(dir: &std::path::Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

#[test]
fn fields_and_values() {
    let dir = project();
    let c = Client::start(&pdf::plugin());
    let out = form(&c, &at(&dir, "built.pdf")).unwrap();
    assert_eq!(
        out["fields"],
        json!([
            {"name": "kunde.name", "type": "text", "value": "Müller & Söhne"},
            {"name": "kunde.nr", "type": "text", "value": null},
            {"name": "bezahlt", "type": "checkbox", "value": true},
            {"name": "zahlart", "type": "radio", "value": "Lastschrift"},
            {"name": "artikel", "type": "list", "value": ["Schraube", "Dübel"]},
        ]),
        "push button and signature are left out"
    );
    assert_eq!(out["values"]["kunde.name"], "Müller & Söhne");
    assert_eq!(out["values"]["artikel"], json!(["Schraube", "Dübel"]));
    assert_eq!(out["xfa"], false);

    // the form of reportlab: an empty text, a text, a box not checked, a combo box
    let out = form(&c, "testdata/form.pdf").unwrap();
    assert_eq!(
        out["values"],
        json!({"name": "", "strasse": "Hauptstraße 1", "bezahlt": false, "zahlart": "Lastschrift"})
    );
    assert_eq!(out["fields"][3]["type"], "choice");

    // no form is no error
    assert_eq!(form(&c, "testdata/helvetica.pdf").unwrap()["fields"], json!([]));
    // XFA: with AcroForm fields they are read with a warning, without them it fails
    let out = form(&c, &at(&dir, "hybrid.pdf")).unwrap();
    assert_eq!(
        (out["xfa"].as_bool(), out["fields"].as_array().unwrap().len()),
        (Some(true), 5)
    );
    assert!(
        c.log_contains("also has XFA data; only the AcroForm fields are read"),
        "{:?}",
        c.log()
    );
    let e = form(&c, &at(&dir, "xfa.pdf")).unwrap_err();
    assert!(
        e.ends_with("xfa.pdf is an XFA form; pdf.form-read reads only AcroForm fields"),
        "{e}"
    );
    for (path, want) in [
        ("testdata/missing.pdf", "file not found"),
        ("testdata/user-password.pdf", "is protected by a password; set password"),
    ] {
        let e = form(&c, path).unwrap_err();
        assert!(e.contains(want), "{path}: {e}");
    }
    c.close().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn records() {
    let dir = project();
    let c = Client::start(&pdf::plugin());
    let batch = Batch {
        fields: vec![Field::new("path", "string"), Field::new("bezahlt", "string")],
        rows: [at(&dir, "built.pdf"), "testdata/form.pdf".into(), at(&dir, "xfa.pdf")]
            .into_iter()
            .map(|p| vec![Value::String(p), Value::String("?".into())])
            .collect(),
    };
    let r = c.run_transform("pdf.form-read", json!({}), &[batch]).unwrap();
    assert_eq!(r.error, None);
    let main = r.records(TO_MAIN);
    assert_eq!(main.len(), 2);
    assert_eq!(main[0]["kunde.name"], "Müller & Söhne");
    assert_eq!(main[0]["bezahlt"], true, "a form field replaces an incoming field");
    assert_eq!(main[0]["artikel"], json!(["Schraube", "Dübel"]));
    assert_eq!(main[1]["strasse"], "Hauptstraße 1");
    let fields: Vec<(&str, &str)> = r.emits[0]
        .fields
        .iter()
        .map(|f| (f.name.as_str(), f.type_.as_str()))
        .collect();
    assert_eq!(
        fields,
        [
            ("path", "string"),
            ("bezahlt", "bool"),
            ("kunde.name", "string"),
            ("kunde.nr", "string"),
            ("zahlart", "string"),
            ("artikel", "json"),
        ]
    );
    let errors = r.records(TO_ERROR);
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0]["_error"].as_str().unwrap().contains("is an XFA form"),
        "{errors:?}"
    );

    // init: the fields after it are open; a missing field is an error
    let input = InitInput {
        input: RecordSchema {
            fields: vec![Field::new("file", "string")],
            open: false,
        },
        ..Default::default()
    };
    let r = c.init("pdf.form-read", json!({}), &input).unwrap();
    assert!(r.output.unwrap().open);
    assert_eq!(r.problems[0].message, "field \"path\" is not in the incoming records");
    assert!(
        c.init("pdf.form-read", json!({"field": "file"}), &input)
            .unwrap()
            .problems
            .is_empty()
    );
    c.close().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
