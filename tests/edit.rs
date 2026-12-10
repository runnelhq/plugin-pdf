//! pdf.merge, pdf.split and pdf.pages: the results are read again with pdf.text, pdf.info,
//! pdf.form-read and lopdf; refusals leave nothing written.

mod common;

use std::path::{Path, PathBuf};

use lopdf::{Document, Object};
use runnel_plugin::code;
use runnel_plugin::testing::Client;
use serde_json::{Value, json};

fn call(c: &Client, typ: &str, config: Value) -> Result<Value, String> {
    c.execute(typ, config).map_err(|e| {
        assert_eq!(e.code, code::ACTION_FAILED, "{e}");
        e.message
    })
}

fn project(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("pdf-edit-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("built-form.pdf"), common::form(false, false)).unwrap();
    dir
}

fn at(dir: &Path, p: &str) -> String {
    dir.join(p).to_string_lossy().into_owned()
}

/// Text of each page of a file.
fn texts(c: &Client, path: &str) -> Vec<String> {
    let out = call(c, "pdf.text", json!({"path": path})).unwrap();
    out["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["text"].as_str().unwrap().to_string())
        .collect()
}

fn form_names(c: &Client, path: &str) -> Vec<String> {
    let out = call(c, "pdf.form-read", json!({"path": path})).unwrap();
    out["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap().to_string())
        .collect()
}

/// The titles of the top-level bookmarks.
fn bookmarks(path: &str) -> Vec<String> {
    let doc = Document::load(path).unwrap();
    let Ok(outlines) = doc.catalog().unwrap().get(b"Outlines").and_then(Object::as_reference) else {
        return Vec::new();
    };
    let mut item = doc
        .get_dictionary(outlines)
        .unwrap()
        .get(b"First")
        .and_then(Object::as_reference)
        .ok();
    let mut titles = Vec::new();
    while let Some(id) = item {
        let d = doc.get_dictionary(id).unwrap();
        titles.push(lopdf::decode_text_string(d.get(b"Title").unwrap()).unwrap());
        item = d.get(b"Next").and_then(Object::as_reference).ok();
    }
    titles
}

fn rotations(path: &str) -> Vec<i64> {
    let doc = Document::load(path).unwrap();
    doc.get_pages()
        .values()
        .map(|id| {
            doc.get_dictionary(*id)
                .unwrap()
                .get(b"Rotate")
                .and_then(Object::as_i64)
                .unwrap_or(0)
        })
        .collect()
}

#[test]
fn merge() {
    let dir = project("merge");
    let c = Client::start(&pdf::plugin());
    let out = at(&dir, "out/merged.pdf");
    let got = call(
        &c,
        "pdf.merge",
        json!({"files": [
            {"path": "testdata/three-pages.pdf", "pages": "3,1"},
            {"path": "testdata/user-password.pdf", "password": "geheim"},
            {"path": "testdata/form.pdf"},
            {"path": at(&dir, "built-form.pdf")},
            {"path": "testdata/form.pdf"},
        ], "output": out}),
    )
    .unwrap();
    assert_eq!(got, json!({"path": out, "pageCount": 6}));
    let t = texts(&c, &out);
    assert!(
        t[0].contains("Seite 3 von 3") && t[1].contains("Seite 1 von 3"),
        "{t:?}"
    );
    assert!(t[2].contains("Rechnung"), "the page of the encrypted file: {t:?}");
    let info = call(&c, "pdf.info", json!({"path": out})).unwrap();
    assert_eq!(
        (info["pages"].clone(), info["encrypted"].clone()),
        (json!(6), json!(false))
    );
    assert_eq!(
        bookmarks(&out),
        ["three-pages", "user-password", "form", "built-form", "form"]
    );
    // names used before get the number of their file
    let names = form_names(&c, &out);
    let first = form_names(&c, "testdata/form.pdf");
    let built = ["kunde.name", "kunde.nr", "bezahlt_4", "zahlart_4", "artikel"];
    let second: Vec<String> = first.iter().map(|n| format!("{n}_5")).collect();
    let want: Vec<String> = first
        .iter()
        .cloned()
        .chain(built.map(String::from))
        .chain(second)
        .collect();
    assert_eq!(names, want);
    assert!(
        c.log_contains(
            "form fields renamed because the name was used: bezahlt → bezahlt_4, zahlart → zahlart_4, name → name_5"
        ),
        "{:?}",
        c.log()
    );

    // without bookmarks, and replacing the file
    let got = call(
        &c,
        "pdf.merge",
        json!({"files": [{"path": "testdata/helvetica.pdf"}], "output": out, "ifExists": "replace", "bookmarks": "none"}),
    )
    .unwrap();
    assert_eq!(got["pageCount"], 1);
    assert!(bookmarks(&out).is_empty());
}

#[test]
fn merge_refusals() {
    let dir = project("merge-refusals");
    let c = Client::start(&pdf::plugin());
    let out = at(&dir, "merged.pdf");
    std::fs::write(&out, b"old").unwrap();
    let three = json!({"path": "testdata/three-pages.pdf"});
    for (config, want) in [
        (json!({"files": [], "output": out}), "files is empty"),
        (
            json!({"files": [three], "output": out}),
            "merged.pdf exists; set ifExists to replace",
        ),
        (
            json!({"files": [three], "output": out, "ifExists": "skip"}),
            "ifExists must be replace or fail",
        ),
        (
            json!({"files": [three], "output": out, "bookmarks": "all"}),
            "bookmarks must be files or none",
        ),
        (
            json!({"files": [three], "output": dir.to_string_lossy(), "ifExists": "replace"}),
            "is a folder",
        ),
        (
            json!({"files": [three, {"path": "testdata/missing.pdf"}], "output": out, "ifExists": "replace"}),
            "cannot read testdata/missing.pdf: file not found",
        ),
        (
            json!({"files": [{"path": "testdata/three-pages.pdf", "pages": "2-5"}], "output": out, "ifExists": "replace"}),
            "testdata/three-pages.pdf: pages: page 5 does not exist; the file has 3 pages",
        ),
        (
            json!({"files": [{"path": "testdata/three-pages.pdf", "pages": "x"}], "output": out, "ifExists": "replace"}),
            "files[0]: pages: \"x\" is not a page",
        ),
        (
            json!({"files": [{"path": "testdata/user-password.pdf"}], "output": out, "ifExists": "replace"}),
            "is protected by a password; set password",
        ),
    ] {
        let e = call(&c, "pdf.merge", config).unwrap_err();
        assert!(e.contains(want), "{want}: {e}");
    }
    assert_eq!(std::fs::read(&out).unwrap(), b"old", "nothing written");
    let files: Vec<Value> = (0..1001).map(|_| json!({"path": "a.pdf"})).collect();
    let e = call(&c, "pdf.merge", json!({"files": files, "output": out})).unwrap_err();
    assert!(e.contains("at most 1000"), "{e}");
}

#[test]
fn split() {
    let dir = project("split");
    let c = Client::start(&pdf::plugin());
    let folder = at(&dir, "parts");
    let got = call(
        &c,
        "pdf.split",
        json!({"path": "testdata/three-pages.pdf", "folder": folder}),
    )
    .unwrap();
    let files = got["files"].as_array().unwrap();
    assert_eq!(files.len(), 3);
    for (i, f) in files.iter().enumerate() {
        let n = i + 1;
        let path = Path::new(&folder)
            .join(format!("three-pages-{n}.pdf"))
            .to_string_lossy()
            .into_owned();
        assert_eq!(f, &json!({"path": path, "firstPage": n, "lastPage": n, "pageCount": 1}));
        let t = texts(&c, &path);
        assert!(t.len() == 1 && t[0].contains(&format!("Seite {n} von 3")), "{t:?}");
    }
    // ranges and a name pattern; one of the parts exists: nothing is written
    let config =
        json!({"path": "testdata/three-pages.pdf", "folder": folder, "ranges": "1-2, 3", "name": "S {from}-{to}.pdf"});
    std::fs::write(Path::new(&folder).join("S 3-3.pdf"), b"old").unwrap();
    let e = call(&c, "pdf.split", config.clone()).unwrap_err();
    assert!(e.contains("S 3-3.pdf exists; set ifExists to replace"), "{e}");
    assert!(!Path::new(&folder).join("S 1-2.pdf").exists());
    let mut config = config;
    config["ifExists"] = json!("replace");
    let got = call(&c, "pdf.split", config).unwrap();
    assert_eq!(got["files"][0]["pageCount"], 2);
    assert_eq!(texts(&c, &at(&dir, "parts/S 1-2.pdf")).len(), 2);
    assert!(texts(&c, &at(&dir, "parts/S 3-3.pdf"))[0].contains("Seite 3 von 3"));
    // every 2 pages of a merged file: each part has only the fields of its pages
    let merged = at(&dir, "forms.pdf");
    call(
        &c,
        "pdf.merge",
        json!({"files": [{"path": "testdata/form.pdf"}, {"path": at(&dir, "built-form.pdf")}, {"path": "testdata/helvetica.pdf"}], "output": merged}),
    )
    .unwrap();
    let got = call(&c, "pdf.split", json!({"path": merged, "folder": folder, "every": 2})).unwrap();
    let parts: Vec<String> = got["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap().into())
        .collect();
    assert_eq!(parts.len(), 2);
    assert_eq!(form_names(&c, &parts[0]).len(), 4 + 5);
    assert!(form_names(&c, &parts[1]).is_empty());
    let size = |p: &str| std::fs::metadata(p).unwrap().len();
    assert!(size(&parts[1]) < size(&merged), "a part does not carry the other pages");
}

#[test]
fn split_refusals() {
    let dir = project("split-refusals");
    let c = Client::start(&pdf::plugin());
    let folder = at(&dir, "parts");
    let base = |extra: Value| {
        let mut v = json!({"path": "testdata/three-pages.pdf", "folder": folder});
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    for (config, want) in [
        (base(json!({"every": 0})), "every must be between 1 and 10000"),
        (base(json!({"ranges": "1,,2"})), "has an empty part"),
        (base(json!({"ranges": "1-2,4"})), "ranges: page 4 does not exist"),
        (base(json!({"name": "part.pdf"})), "name gives part.pdf twice"),
        (base(json!({"name": "{page}.pdf"})), "{page} is unknown"),
        (base(json!({"name": "../{n}.pdf"})), "not a path"),
        (base(json!({"path": "testdata/missing.pdf"})), "file not found"),
    ] {
        let e = call(&c, "pdf.split", config).unwrap_err();
        assert!(e.contains(want), "{want}: {e}");
    }
    assert!(!Path::new(&folder).exists(), "nothing written");
}

#[test]
fn pages() {
    let dir = project("pages");
    let c = Client::start(&pdf::plugin());
    let out = at(&dir, "pages.pdf");
    let got = call(
        &c,
        "pdf.pages",
        json!({"path": "testdata/three-pages.pdf", "pages": "3,1-2,1", "rotate": 90, "rotatePages": "1", "output": out}),
    )
    .unwrap();
    assert_eq!(got, json!({"path": out, "pageCount": 4}));
    let t = texts(&c, &out);
    let order: Vec<bool> = [3, 1, 2, 1]
        .iter()
        .zip(&t)
        .map(|(n, t)| t.contains(&format!("Seite {n} von 3")))
        .collect();
    assert_eq!(order, [true; 4], "{t:?}");
    assert_eq!(rotations(&out), [0, 90, 0, 90], "page 1 twice, both turned");

    // reverse, and turning back a rotated page, in place
    let copy = at(&dir, "rotated.pdf");
    std::fs::copy("testdata/rotated.pdf", &copy).unwrap();
    assert_eq!(rotations(&copy), [90]);
    call(
        &c,
        "pdf.pages",
        json!({"path": copy, "rotate": -90, "output": copy, "ifExists": "replace"}),
    )
    .unwrap();
    assert_eq!(rotations(&copy), [0]);
    call(
        &c,
        "pdf.pages",
        json!({"path": "testdata/three-pages.pdf", "reverse": true, "output": out, "ifExists": "replace"}),
    )
    .unwrap();
    assert!(texts(&c, &out)[0].contains("Seite 3 von 3"));
    // the form keeps its fields and values
    let form = at(&dir, "form.pdf");
    call(
        &c,
        "pdf.pages",
        json!({"path": at(&dir, "built-form.pdf"), "output": form}),
    )
    .unwrap();
    let values = call(&c, "pdf.form-read", json!({"path": form})).unwrap()["values"].clone();
    assert_eq!(values["kunde.name"], "Müller & Söhne");

    for (config, want) in [
        (
            json!({"path": "testdata/three-pages.pdf", "rotate": 45, "output": out}),
            "rotate must be 0, 90, 180 or 270",
        ),
        (
            json!({"path": "testdata/three-pages.pdf", "rotatePages": "4", "output": out, "ifExists": "replace"}),
            "rotatePages: page 4 does not exist",
        ),
        (
            json!({"path": "testdata/three-pages.pdf", "pages": "0", "output": out, "ifExists": "replace"}),
            "pages count from 1",
        ),
        (
            json!({"path": "testdata/three-pages.pdf", "output": out}),
            "exists; set ifExists to replace",
        ),
    ] {
        let e = call(&c, "pdf.pages", config).unwrap_err();
        assert!(e.contains(want), "{want}: {e}");
    }
}

#[test]
fn crafted_files_are_refused() {
    let dir = project("crafted");
    let c = Client::start(&pdf::plugin());
    for (name, data, _) in common::crafted() {
        let path = at(&dir, &format!("{name}.pdf"));
        std::fs::write(&path, data).unwrap();
        // refused or written, but never a crash
        let _ = call(
            &c,
            "pdf.pages",
            json!({"path": path, "reverse": true, "output": at(&dir, "out.pdf"), "ifExists": "replace"}),
        );
    }
}
