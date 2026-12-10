//! Pages per second of pdf.text (with the check before reading), with the test client of the
//! SDK (without Runnel): cargo test --release --test bench -- --ignored --nocapture

use std::time::Instant;

use lopdf::{Document, Object};
use runnel_plugin::testing::Client;
use runnel_plugin::{Batch, Field, TO_MAIN, Value};
use serde_json::json;

/// helvetica.pdf (an invoice page) with its page n times.
fn pages(n: usize) -> Vec<u8> {
    let mut doc = Document::load(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/helvetica.pdf")).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    let tree = doc
        .get_object(page)
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"Parent")
        .unwrap()
        .as_reference()
        .unwrap();
    let copy = doc.get_object(page).unwrap().clone();
    let kids: Vec<Object> = (0..n)
        .map(|_| Object::Reference(doc.add_object(copy.clone())))
        .collect();
    let pages = doc.get_object_mut(tree).unwrap().as_dict_mut().unwrap();
    pages.set("Kids", kids);
    pages.set("Count", n as i64);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
#[ignore = "benchmark: make bench"]
fn bench_text() {
    let dir = std::env::temp_dir().join(format!("pdf-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let big = dir.join("500.pdf");
    std::fs::write(&big, pages(500)).unwrap();
    let small: Vec<_> = (0..50)
        .map(|i| {
            let p = dir.join(format!("{i}.pdf"));
            std::fs::write(&p, pages(2)).unwrap();
            p
        })
        .collect();
    let c = Client::start(&pdf::plugin());

    let start = Instant::now();
    let out = c.execute("pdf.text", json!({"path": big.to_string_lossy()})).unwrap();
    let secs = start.elapsed().as_secs_f64();
    assert_eq!(out["pages"].as_array().unwrap().len(), 500);
    println!(
        "action, one file of 500 pages: {secs:.2} s, {:.0} pages/s",
        500.0 / secs
    );

    let batch = Batch {
        fields: vec![Field::new("path", "string")],
        rows: small
            .iter()
            .map(|p| vec![Value::String(p.to_string_lossy().into())])
            .collect(),
    };
    let start = Instant::now();
    let r = c.run_transform("pdf.text", json!({}), &[batch]).unwrap();
    let secs = start.elapsed().as_secs_f64();
    assert_eq!(r.records(TO_MAIN).len(), 100);
    println!(
        "transform, 50 files of 2 pages: {secs:.2} s, {:.0} pages/s",
        100.0 / secs
    );
    c.close().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
