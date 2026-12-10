//! pdf.encrypt, pdf.decrypt and pdf.metadata: results read again with pdf.info, pdf.text and
//! lopdf; passwords never appear in messages or the log.

mod common;

use std::path::{Path, PathBuf};

use lopdf::{Document, Object};
use runnel_plugin::code;
use runnel_plugin::testing::Client;
use serde_json::{Value, json};

const USER: &str = "Benutzer-ü1";
const OWNER: &str = "Eigentümer-2";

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
    let dir = std::env::temp_dir().join(format!("pdf-protect-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn at(dir: &Path, p: &str) -> String {
    dir.join(p).to_string_lossy().into_owned()
}

fn text(c: &Client, path: &str, password: &str) -> String {
    call(c, "pdf.text", json!({"path": path, "password": password})).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The permissions (P) and revision (R) of an encrypted file, opened with a password.
fn security(path: &str, password: &str) -> (i64, i64) {
    let options = lopdf::LoadOptions {
        password: Some(password.to_string()),
        ..Default::default()
    };
    let doc = Document::load_with_options(path, options).unwrap();
    let state = doc.encryption_state.unwrap();
    (state.permissions().bits() as i64, state.revision())
}

#[test]
fn encrypt_and_decrypt() {
    let dir = project("crypt");
    let c = Client::start(&pdf::plugin());
    let plain = text(&c, "testdata/three-pages.pdf", "");
    let enc = at(&dir, "enc.pdf");
    let got = call(
        &c,
        "pdf.encrypt",
        json!({"path": "testdata/three-pages.pdf", "userPassword": USER, "ownerPassword": OWNER, "allowCopy": false, "output": enc}),
    )
    .unwrap();
    assert_eq!(got, json!({"path": enc, "pageCount": 3}));
    let (p, r) = security(&enc, USER);
    assert_eq!(r, 6, "AES-256");
    assert_eq!(
        p & 0b1111_0011_1100,
        0b1111_0010_1100,
        "print, modify, annotate, fill, accessibility, assemble; no copy: {p:b}"
    );
    let e = call(&c, "pdf.info", json!({"path": enc})).unwrap_err();
    assert!(e.contains("is protected by a password; set password"), "{e}");
    let info = call(&c, "pdf.info", json!({"path": enc, "password": USER})).unwrap();
    assert_eq!(info["encrypted"], true);
    assert_eq!(text(&c, &enc, USER), plain);
    assert_eq!(text(&c, &enc, OWNER), plain);

    // decrypt with the user password, in place
    let copy = at(&dir, "copy.pdf");
    std::fs::copy(&enc, &copy).unwrap();
    call(
        &c,
        "pdf.decrypt",
        json!({"path": copy, "password": USER, "output": copy, "ifExists": "replace"}),
    )
    .unwrap();
    assert_eq!(call(&c, "pdf.info", json!({"path": copy})).unwrap()["encrypted"], false);
    assert_eq!(text(&c, &copy, ""), plain);
    // the testdata file with a password made by pypdf
    let open = at(&dir, "open.pdf");
    call(
        &c,
        "pdf.decrypt",
        json!({"path": "testdata/user-password.pdf", "password": "geheim", "output": open}),
    )
    .unwrap();
    assert!(text(&c, &open, "").contains("Rechnung"));
    // not encrypted: written as it is, with a warning
    call(
        &c,
        "pdf.decrypt",
        json!({"path": "testdata/helvetica.pdf", "output": at(&dir, "same.pdf")}),
    )
    .unwrap();
    assert!(
        c.log_contains("testdata/helvetica.pdf is not encrypted; it is written as it is"),
        "{:?}",
        c.log()
    );
    // only print allowed, and a file encrypted again with new passwords
    let again = at(&dir, "again.pdf");
    call(
        &c,
        "pdf.encrypt",
        json!({"path": enc, "password": OWNER, "ownerPassword": "neu", "allowCopy": false, "allowModify": false, "output": again}),
    )
    .unwrap();
    let (p, _) = security(&again, "neu");
    assert_eq!(p & 0b1111_0011_1100, 0b1010_0000_0100, "{p:b}");
    assert_eq!(text(&c, &again, ""), plain, "no user password: it opens without one");

    // PDF/A does not allow encryption
    call(
        &c,
        "pdf.encrypt",
        json!({"path": "testdata/pdfa-3.pdf", "ownerPassword": OWNER, "output": at(&dir, "pdfa.pdf")}),
    )
    .unwrap();
    assert!(
        c.log_contains("testdata/pdfa-3.pdf is PDF/A, which does not allow encryption"),
        "{:?}",
        c.log()
    );
}

#[test]
fn refusals_without_passwords() {
    let dir = project("refusals");
    let c = Client::start(&pdf::plugin());
    let out = at(&dir, "out.pdf");
    let enc = at(&dir, "enc.pdf");
    call(
        &c,
        "pdf.encrypt",
        json!({"path": "testdata/helvetica.pdf", "userPassword": USER, "ownerPassword": OWNER, "output": enc}),
    )
    .unwrap();
    for (typ, config, want) in [
        (
            "pdf.encrypt",
            json!({"path": "testdata/helvetica.pdf", "output": out}),
            "ownerPassword is empty",
        ),
        (
            "pdf.encrypt",
            json!({"path": "testdata/helvetica.pdf", "userPassword": OWNER, "ownerPassword": OWNER, "output": out}),
            "are the same",
        ),
        (
            "pdf.encrypt",
            json!({"path": enc, "ownerPassword": "x", "output": out}),
            "is protected by a password; set password",
        ),
        (
            "pdf.decrypt",
            json!({"path": enc, "output": out}),
            "is protected by a password; set password",
        ),
        (
            "pdf.decrypt",
            json!({"path": enc, "password": "Benutzer-ü2", "output": out}),
            "wrong password for",
        ),
        (
            "pdf.decrypt",
            json!({"path": enc, "password": USER, "output": enc}),
            "exists; set ifExists to replace",
        ),
        (
            "pdf.decrypt",
            json!({"path": enc, "password": USER, "output": out, "ifExists": "skip"}),
            "ifExists must be replace or fail",
        ),
        (
            "pdf.metadata",
            json!({"path": enc, "password": "Benutzer-ü2", "title": "x", "output": out}),
            "wrong password for",
        ),
    ] {
        let e = call(&c, typ, config).unwrap_err();
        assert!(e.contains(want), "{want}: {e}");
        for secret in [USER, OWNER, "Benutzer-ü2"] {
            assert!(!e.contains(secret), "{e}");
        }
    }
    assert!(!Path::new(&out).exists(), "nothing written");
    let log = format!("{:?}", c.log());
    for secret in [USER, OWNER, "Benutzer-ü2"] {
        assert!(!log.contains(secret), "{log}");
    }
}

/// The XMP metadata of a file as text.
fn xmp(path: &str) -> String {
    let doc = Document::load(path).unwrap();
    let id = doc
        .catalog()
        .unwrap()
        .get(b"Metadata")
        .and_then(Object::as_reference)
        .unwrap();
    let s = doc.get_object(id).unwrap().as_stream().unwrap();
    assert!(!s.dict.has(b"Filter"), "uncompressed");
    String::from_utf8(s.content.clone()).unwrap()
}

#[test]
fn metadata() {
    let dir = project("metadata");
    let c = Client::start(&pdf::plugin());
    let out = at(&dir, "pdfa.pdf");
    call(
        &c,
        "pdf.metadata",
        json!({"path": "testdata/pdfa-3.pdf", "title": "Rechnung RE-2026-0816 <neu>", "author": "", "keywords": "Rechnung, 2026", "output": out}),
    )
    .unwrap();
    let info = call(&c, "pdf.info", json!({"path": out})).unwrap();
    assert_eq!(info["title"], "Rechnung RE-2026-0816 <neu>");
    assert_eq!(info["author"], Value::Null, "an empty value removes it");
    assert_eq!(info["keywords"], "Rechnung, 2026");
    assert_eq!(info["creator"], "Writer", "not set: unchanged");
    assert_eq!(info["pdfa"], "3B");
    let modified = info["modified"].as_str().unwrap();
    assert!(
        modified.starts_with("20") && !modified.starts_with("2013"),
        "{modified}"
    );
    let x = xmp(&out);
    assert!(
        x.contains("<rdf:li xml:lang=\"x-default\">Rechnung RE-2026-0816 &lt;neu&gt;</rdf:li>"),
        "{x}"
    );
    assert!(!x.contains("RE-2026-0815") && !x.contains("<dc:creator>"), "{x}");
    assert!(
        x.contains("<pdf:Keywords>Rechnung, 2026</pdf:Keywords>")
            && x.contains("<xmp:CreatorTool>Writer</xmp:CreatorTool>"),
        "{x}"
    );
    assert!(
        x.contains(&format!(
            "<xmp:ModifyDate>{}</xmp:ModifyDate>",
            modified.replace("+00:00", "Z")
        )),
        "{x} {modified}"
    );
    assert!(x.contains("<pdfaid:part>3</pdfaid:part>"), "{x}");
    assert!(!c.log_contains("PDF/A"), "{:?}", c.log());

    // a file without information and XMP gets the information only
    let plain = at(&dir, "plain.pdf");
    std::fs::write(&plain, common::form(false, false)).unwrap();
    call(
        &c,
        "pdf.metadata",
        json!({"path": plain, "subject": "Antrag", "output": plain, "ifExists": "replace"}),
    )
    .unwrap();
    assert_eq!(
        call(&c, "pdf.info", json!({"path": plain})).unwrap()["subject"],
        "Antrag"
    );

    // an encrypted file stays encrypted
    let enc = at(&dir, "enc.pdf");
    call(
        &c,
        "pdf.encrypt",
        json!({"path": "testdata/helvetica.pdf", "userPassword": USER, "ownerPassword": OWNER, "output": enc}),
    )
    .unwrap();
    call(
        &c,
        "pdf.metadata",
        json!({"path": enc, "password": USER, "title": "Geheim", "output": enc, "ifExists": "replace"}),
    )
    .unwrap();
    assert!(
        call(&c, "pdf.info", json!({"path": enc}))
            .unwrap_err()
            .contains("set password")
    );
    let info = call(&c, "pdf.info", json!({"path": enc, "password": OWNER})).unwrap();
    assert_eq!(
        (info["title"].clone(), info["encrypted"].clone()),
        (json!("Geheim"), json!(true))
    );
}
