//! pdf.text as action and transform with the files in testdata/.

use runnel_plugin::testing::Client;
use runnel_plugin::{Batch, Field, InitInput, RecordSchema, TO_ERROR, TO_MAIN, Value, code};
use serde_json::{Value as Json, json};

fn text(c: &Client, config: Json) -> Result<Json, String> {
    c.execute("pdf.text", config).map_err(|e| {
        assert_eq!(e.code, code::ACTION_FAILED, "{e}");
        e.message
    })
}

/// The lines of an invoice in the corpus: umlauts, €, amounts and columns.
const INVOICE: &[&str] = &[
    "Müller & Söhne GmbH · Hauptstraße 12 · 80331 München",
    "Bäckerei Groß KG   Rechnungsnummer:",
    "Prüfung gemäß DIN VDE 0701   1   Psch   158,77 €   158,77 €",
    "Gesamtbetrag   1.234,47 €",
    "IBAN: DE89 3704 0044 0532 0130 00 · BIC: COBADEFFXXX",
];

#[test]
fn invoices() {
    let c = Client::start(&pdf::plugin());
    for f in ["helvetica.pdf", "chromium.pdf", "rotated.pdf"] {
        let out = text(&c, json!({"path": format!("testdata/{f}")})).unwrap();
        let t = out["text"].as_str().unwrap();
        for line in INVOICE {
            assert!(t.lines().any(|l| l.contains(line)), "{f}: no line {line:?} in\n{t}");
        }
        assert_eq!(out["pageCount"], 1);
        assert_eq!(out["truncated"], false);
        assert_eq!(out["pages"], json!([{"page": 1, "text": t}]), "{f}");
    }
    // A scan has no text, but that is no error.
    let out = text(&c, json!({"path": "testdata/scan.pdf"})).unwrap();
    assert_eq!(
        (out["text"].as_str(), out["pages"][0]["page"].as_u64()),
        (Some(""), Some(1))
    );
    // The password of the file.
    let out = text(&c, json!({"path": "testdata/user-password.pdf", "password": "geheim"})).unwrap();
    assert!(out["text"].as_str().unwrap().contains("Gesamtbetrag   1.234,47 €"));
    c.close().unwrap();
}

#[test]
fn pages_and_limits() {
    let c = Client::start(&pdf::plugin());
    let read = |pages: &str| {
        let out = text(&c, json!({"path": "testdata/three-pages.pdf", "pages": pages})).unwrap();
        let numbers: Vec<u64> = out["pages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["page"].as_u64().unwrap())
            .collect();
        (numbers, out)
    };
    let (numbers, out) = read("2");
    assert_eq!(numbers, [2]);
    assert_eq!(out["pageCount"], 3);
    assert!(
        out["text"].as_str().unwrap().contains("Rechnung – Seite 2 von 3"),
        "{out}"
    );
    let (numbers, out) = read("3,1");
    assert_eq!(numbers, [1, 3], "in the order of the file");
    let t = out["text"].as_str().unwrap();
    let (first, last) = t.split_once("\n\n").unwrap();
    assert!(first.contains("Seite 1 von 3") && last.contains("Seite 3 von 3"), "{t}");
    assert_eq!(read("2-").0, [2, 3]);
    assert_eq!(read("").0, [1, 2, 3]);
    // pages beyond the end are left out, with a warning
    let (numbers, out) = read("7-9");
    assert!(numbers.is_empty());
    assert_eq!(out["text"], "");
    assert!(
        c.log_contains("no page of testdata/three-pages.pdf is in pages"),
        "{:?}",
        c.log()
    );

    // maxChars cuts off, over all pages
    let out = text(&c, json!({"path": "testdata/three-pages.pdf", "maxChars": 30})).unwrap();
    assert_eq!(out["truncated"], true);
    assert_eq!(out["text"].as_str().unwrap().chars().count(), 30);
    assert_eq!(out["text"], "Müller & Söhne GmbH · Hauptstr");
    assert_eq!(out["pages"].as_array().unwrap().len(), 1);
    assert!(c.log_contains("cut off at page 1 after maxChars (30)"), "{:?}", c.log());

    for (config, want) in [
        (
            json!({"path": "testdata/helvetica.pdf", "pages": "3-1"}),
            "pages: \"3-1\" goes backwards",
        ),
        (
            json!({"path": "testdata/helvetica.pdf", "pages": "0"}),
            "pages count from 1",
        ),
        (
            json!({"path": "testdata/helvetica.pdf", "maxChars": 0}),
            "maxChars must be between 1 and 1000000",
        ),
        (
            json!({"path": "testdata/helvetica.pdf", "maxChars": 1_000_001}),
            "maxChars must be between 1 and 1000000",
        ),
        (
            json!({"path": "testdata/missing.pdf"}),
            "cannot read testdata/missing.pdf: file not found",
        ),
        (
            json!({"path": "testdata/user-password.pdf"}),
            "is protected by a password; set password",
        ),
        (
            json!({"path": "testdata/user-password.pdf", "password": "falsch"}),
            "wrong password for",
        ),
        (json!({"path": "testdata/README.md"}), "testdata/README.md is not a PDF"),
    ] {
        let e = text(&c, config.clone()).unwrap_err();
        assert!(e.contains(want), "{config}: {e}");
    }
    c.close().unwrap();
}

fn batch(paths: &[Option<&str>]) -> Batch {
    Batch {
        fields: vec![Field::new("path", "string"), Field::new("customer", "string")],
        rows: paths
            .iter()
            .map(|p| {
                vec![
                    p.map_or(Value::Null, |p| Value::String(p.into())),
                    Value::String("KD-4711".into()),
                ]
            })
            .collect(),
    }
}

#[test]
fn records() {
    let c = Client::start(&pdf::plugin());
    let r = c
        .run_transform(
            "pdf.text",
            json!({}),
            &[
                batch(&[Some("testdata/three-pages.pdf"), Some("testdata/missing.pdf")]),
                batch(&[Some("testdata/helvetica.pdf"), None, Some("testdata/scan.pdf")]),
            ],
        )
        .unwrap();
    assert_eq!(r.error, None);
    let main = r.records(TO_MAIN);
    let got: Vec<(&str, u64)> = main
        .iter()
        .map(|m| (m["path"].as_str().unwrap(), m["page"].as_u64().unwrap()))
        .collect();
    assert_eq!(
        got,
        [
            ("testdata/three-pages.pdf", 1),
            ("testdata/three-pages.pdf", 2),
            ("testdata/three-pages.pdf", 3),
            ("testdata/helvetica.pdf", 1),
            ("testdata/scan.pdf", 1),
        ]
    );
    assert!(
        main.iter().all(|m| m["customer"] == "KD-4711"),
        "the fields of the input stay"
    );
    let names: Vec<&str> = r.emits[0].fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["path", "customer", "page", "text"]);
    assert!(main[3]["text"].as_str().unwrap().contains("Gesamtbetrag   1.234,47 €"));
    assert_eq!(main[4]["text"], "");

    let errors = r.records(TO_ERROR);
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert_eq!(errors[0]["path"], "testdata/missing.pdf");
    assert!(
        errors[0]["_error"].as_str().unwrap().contains("file not found"),
        "{errors:?}"
    );
    assert_eq!(errors[0]["_errorField"], "path");
    assert_eq!(errors[1]["_error"], "path is empty");

    // other field, pages and maxChars per page
    let r = c
        .run_transform(
            "pdf.text",
            json!({"field": "file", "pages": "2-", "maxChars": 5}),
            &[Batch {
                fields: vec![Field::new("file", "string")],
                rows: vec![vec![Value::String("testdata/three-pages.pdf".into())]],
            }],
        )
        .unwrap();
    let main = r.records(TO_MAIN);
    let got: Vec<(u64, &str)> = main
        .iter()
        .map(|m| (m["page"].as_u64().unwrap(), m["text"].as_str().unwrap()))
        .collect();
    assert_eq!(got, [(2, "Mülle"), (3, "Mülle")]);

    // the field is missing in the records: the transform fails
    let r = c
        .run_transform("pdf.text", json!({"field": "file"}), &[batch(&[Some("x.pdf")])])
        .unwrap();
    assert!(
        r.error
            .unwrap()
            .contains("field \"file\" is not in the incoming records")
    );
    c.close().unwrap();
}

#[test]
fn init() {
    let c = Client::start(&pdf::plugin());
    let input = InitInput {
        input: RecordSchema {
            fields: vec![Field::new("path", "string"), Field::new("page", "string")],
            open: false,
        },
        ..Default::default()
    };
    let r = c.init("pdf.text", json!({}), &input).unwrap();
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    let out = r.output.unwrap();
    let fields: Vec<(&str, &str)> = out.fields.iter().map(|f| (f.name.as_str(), f.type_.as_str())).collect();
    assert_eq!(fields, [("path", "string"), ("page", "int"), ("text", "string")]);

    let r = c
        .init(
            "pdf.text",
            json!({"field": "file", "pages": "x", "maxChars": 0}),
            &input,
        )
        .unwrap();
    let problems: Vec<(&str, &str)> = r
        .problems
        .iter()
        .map(|p| (p.path.as_str(), p.message.as_str()))
        .collect();
    assert_eq!(
        problems,
        [
            ("pages", "pages: \"x\" is not a page or range like 1-3, 7 or 10-"),
            ("maxChars", "maxChars must be between 1 and 1000000"),
            ("field", "field \"file\" is not in the incoming records"),
        ]
    );
    // variables and open inputs are checked in the run
    let open = InitInput {
        input: RecordSchema {
            fields: vec![],
            open: true,
        },
        ..Default::default()
    };
    let r = c
        .init("pdf.text", json!({"field": "file", "pages": "${PAGES}"}), &open)
        .unwrap();
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    c.close().unwrap();
}
