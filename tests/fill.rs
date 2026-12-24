//! pdf.form-fill: filled values read again with pdf.form-read, the appearances checked in the
//! file, fonts, nested names, XFA and refusals.

mod common;

use std::path::{Path, PathBuf};

use lopdf::{Document, Object, ObjectId};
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
    let dir = std::env::temp_dir().join(format!("pdf-fill-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn at(dir: &Path, p: &str) -> String {
    dir.join(p).to_string_lossy().into_owned()
}

/// The widget of a field (the field itself or its first kid) by its name at the top.
fn widgets(doc: &Document, name: &str) -> Vec<ObjectId> {
    let root = doc.catalog().unwrap();
    let form = doc
        .dereference(root.get(b"AcroForm").unwrap())
        .unwrap()
        .1
        .as_dict()
        .unwrap();
    for f in form.get(b"Fields").unwrap().as_array().unwrap() {
        let id = f.as_reference().unwrap();
        let d = doc.get_dictionary(id).unwrap();
        if lopdf::decode_text_string(d.get(b"T").unwrap()).unwrap() == name {
            return match d.get(b"Kids") {
                Ok(k) => k
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|k| k.as_reference().unwrap())
                    .collect(),
                Err(_) => vec![id],
            };
        }
    }
    panic!("no field {name}")
}

/// The normal appearance of a widget as text.
fn appearance(doc: &Document, widget: ObjectId) -> String {
    let ap = doc
        .get_dictionary(widget)
        .unwrap()
        .get(b"AP")
        .unwrap()
        .as_dict()
        .unwrap();
    let n = doc.get_object(ap.get(b"N").unwrap().as_reference().unwrap()).unwrap();
    String::from_utf8_lossy(&n.as_stream().unwrap().decompressed_content().unwrap()).into_owned()
}

fn state(doc: &Document, widget: ObjectId) -> String {
    let s = doc
        .get_dictionary(widget)
        .unwrap()
        .get(b"AS")
        .unwrap()
        .as_name()
        .unwrap();
    String::from_utf8_lossy(s).into_owned()
}

#[test]
fn fill_every_kind() {
    let dir = project("all");
    let c = Client::start(&pdf::plugin());
    let out = at(&dir, "out.pdf");
    let values = json!({
        "name": "Bäckerei Groß KG (Filiale Köln-Süd, Lindenweg 7)",
        "notiz": "Bitte hinten klingeln.\nLieferung nur vormittags zwischen 8 und 11 Uhr.",
        "plz": 50667,
        "versand": "Abholung",
        "bezahlt": true,
        "zahlart": "Bar",
        "extras": ["Entsorgung", "Wartung"],
    });
    let got = call(
        &c,
        "pdf.form-fill",
        json!({"path": "testdata/form-fill.pdf", "values": values, "output": out}),
    )
    .unwrap();
    assert_eq!(got, json!({"path": out, "pageCount": 1, "filled": 7}));
    let read = call(&c, "pdf.form-read", json!({"path": out})).unwrap();
    let mut want = values.clone();
    want["plz"] = json!("50667");
    assert_eq!(read["values"], want);

    let doc = Document::load(&out).unwrap();
    let form = doc
        .dereference(doc.catalog().unwrap().get(b"AcroForm").unwrap())
        .unwrap()
        .1
        .as_dict()
        .unwrap();
    assert_eq!(form.get(b"NeedAppearances").unwrap(), &Object::Boolean(false));
    // the name is too wide for 12 pt: smaller, in WinAnsi (ä as \344)
    let name = appearance(&doc, widgets(&doc, "name")[0]);
    assert!(
        name.contains(r"(B\344ckerei Gro\337 KG \(Filiale K\366ln-S\374d, Lindenweg 7\)) Tj"),
        "{name}"
    );
    let size: f64 = name
        .split(" Tf")
        .next()
        .unwrap()
        .rsplit(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(size < 12.0 && size > 6.0, "{name}");
    assert!(
        name.contains("0.8 0.843 1 rg 0 0 250 20 re f"),
        "background from MK: {name}"
    );
    // two paragraphs in lines from the top, size 10 from DA
    let notiz = appearance(&doc, widgets(&doc, "notiz")[0]);
    assert!(
        notiz.contains("/F0 10 Tf") && notiz.contains("(Bitte hinten klingeln.) Tj"),
        "{notiz}"
    );
    assert_eq!(notiz.matches(" Tj").count(), 2, "{notiz}");
    // comb: one character in each of 5 cells of 20 pt
    let plz = appearance(&doc, widgets(&doc, "plz")[0]);
    assert_eq!(plz.matches(" Tj").count(), 5, "{plz}");
    assert!(plz.contains(") Tj\n1 0 0 1 2") && plz.contains("(7) Tj"), "{plz}");
    // radio and check box switch to their states
    let versand = widgets(&doc, "versand");
    assert_eq!(
        (state(&doc, versand[0]), state(&doc, versand[1])),
        ("Off".into(), "Abholung".into())
    );
    assert_eq!(state(&doc, widgets(&doc, "bezahlt")[0]), "Yes");
    // the list marks the chosen options; I has their indices
    let extras = widgets(&doc, "extras")[0];
    assert_eq!(appearance(&doc, extras).matches("0.6 0.75 0.875 rg").count(), 2);
    let i = doc
        .get_dictionary(extras)
        .unwrap()
        .get(b"I")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(i, &vec![Object::Integer(1), Object::Integer(2)]);

    // empty clears: no text, unchecked, nothing chosen; null too, as pdf.form-read gives it
    let cleared = at(&dir, "cleared.pdf");
    call(
        &c,
        "pdf.form-fill",
        json!({"path": out, "values": {"name": "", "bezahlt": false, "versand": null, "extras": []}, "output": cleared}),
    )
    .unwrap();
    let read = call(&c, "pdf.form-read", json!({"path": cleared})).unwrap();
    assert_eq!(read["values"]["name"], Value::Null);
    assert_eq!(read["values"]["bezahlt"], false);
    assert_eq!(read["values"]["versand"], Value::Null);
    assert_eq!(read["values"]["extras"], json!([]));
    assert_eq!(read["values"]["zahlart"], "Bar", "the rest stays");
}

#[test]
fn own_font_and_nested_names() {
    let dir = project("font");
    let c = Client::start(&pdf::plugin());
    let out = at(&dir, "font.pdf");
    call(
        &c,
        "pdf.form-fill",
        json!({"path": "testdata/form-fill.pdf", "values": {"name": "Łódź → Ж"}, "fontFile": "testdata/runnel-test-sans.otf", "output": out}),
    )
    .unwrap();
    let doc = Document::load(&out).unwrap();
    let name = appearance(&doc, widgets(&doc, "name")[0]);
    assert!(name.contains("> Tj") && name.contains("<"), "glyph ids as hex: {name}");
    assert_eq!(
        call(&c, "pdf.form-read", json!({"path": out})).unwrap()["values"]["name"],
        "Łódź → Ж"
    );
    let e = call(
        &c,
        "pdf.form-fill",
        json!({"path": "testdata/form-fill.pdf", "values": {"name": "Łódź"}, "output": at(&dir, "x.pdf")}),
    )
    .unwrap_err();
    assert!(
        e.contains("values: name: the font of the field does not have the character 'Ł'; set fontFile"),
        "{e}"
    );

    // the made form: nested names, no fonts, hybrid XFA
    let file = at(&dir, "xfa.pdf");
    std::fs::write(&file, common::form(true, false)).unwrap();
    let out = at(&dir, "nested.pdf");
    call(
        &c,
        "pdf.form-fill",
        json!({"path": file, "values": {"kunde.nr": "KD-4711", "artikel": ["Mutter"]}, "output": out}),
    )
    .unwrap();
    assert!(c.log_contains("also has an XFA form, which is removed"));
    let read = call(&c, "pdf.form-read", json!({"path": out})).unwrap();
    assert_eq!(read["values"]["kunde.nr"], "KD-4711");
    assert_eq!(read["values"]["artikel"], json!(["Mutter"]));
    assert_eq!(read["xfa"], false);
}

#[test]
fn refusals() {
    let dir = project("refuse");
    let c = Client::start(&pdf::plugin());
    let out = at(&dir, "out.pdf");
    let made = at(&dir, "made.pdf");
    std::fs::write(&made, common::form(false, false)).unwrap();
    let only_xfa = at(&dir, "only-xfa.pdf");
    std::fs::write(&only_xfa, common::form(true, true)).unwrap();
    for (path, values, want) in [
        ("testdata/form-fill.pdf", json!({}), "values is empty"),
        (
            "testdata/form-fill.pdf",
            json!({"nam": "x"}),
            "values: the form has no field \"nam\"; it has bezahlt, extras, name",
        ),
        (
            "testdata/form-fill.pdf",
            json!({"name": true}),
            "values: name is a text field and needs a text, not true",
        ),
        (
            "testdata/form-fill.pdf",
            json!({"bezahlt": "ja"}),
            "values: bezahlt is a check box and needs true or false",
        ),
        (
            "testdata/form-fill.pdf",
            json!({"versand": "Bahn"}),
            "values: versand has no option \"Bahn\"; it has Post, Abholung",
        ),
        (
            "testdata/form-fill.pdf",
            json!({"zahlart": "Karte"}),
            "values: zahlart has no option \"Karte\"; it has Überweisung, Lastschrift, Bar",
        ),
        (
            "testdata/form-fill.pdf",
            json!({"zahlart": ["Bar"]}),
            "values: zahlart is a choice and needs one of its options",
        ),
        (
            "testdata/form-fill.pdf",
            json!({"plz": "506670"}),
            "values: plz allows at most 5 characters",
        ),
        (
            "testdata/helvetica.pdf",
            json!({"a": "b"}),
            "testdata/helvetica.pdf has no form",
        ),
        (
            made.as_str(),
            json!({"senden": true}),
            "values: senden is a push button and has no value",
        ),
        (
            made.as_str(),
            json!({"signatur": "x"}),
            "values: signatur is a signature field and cannot be filled",
        ),
        (
            made.as_str(),
            json!({"zahlart": "Bar"}),
            "values: zahlart has no appearances for its states",
        ),
        (
            only_xfa.as_str(),
            json!({"a": "b"}),
            "is an XFA form; pdf.form-fill fills only AcroForm fields",
        ),
    ] {
        let e = call(
            &c,
            "pdf.form-fill",
            json!({"path": path, "values": values, "output": out}),
        )
        .unwrap_err();
        assert!(e.contains(want), "{values}: {e}");
    }
    assert!(!Path::new(&out).exists(), "nothing is written");
}

fn page_text(c: &Client, path: &str) -> String {
    call(c, "pdf.text", json!({"path": path})).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn flatten() {
    let dir = project("flatten");
    let c = Client::start(&pdf::plugin());
    let out = at(&dir, "flat.pdf");
    let got = call(
        &c,
        "pdf.form-fill",
        json!({"path": "testdata/form-fill.pdf", "values": {"name": "Bäckerei Groß KG", "notiz": "zweite\nZeile", "bezahlt": true, "zahlart": "Bar"},
               "flatten": true, "output": out}),
    )
    .unwrap();
    assert_eq!(got["filled"], 4);
    let read = call(&c, "pdf.form-read", json!({"path": out})).unwrap();
    assert_eq!(read["fields"], json!([]));
    assert_eq!(call(&c, "pdf.info", json!({"path": out})).unwrap()["formFields"], 0);
    let text = page_text(&c, &out);
    for want in ["Bäckerei Groß KG", "zweite", "Zeile", "Bar", "Montage"] {
        assert!(text.contains(want), "{want}: {text}");
    }
    let doc = Document::load(&out).unwrap();
    assert!(doc.catalog().unwrap().get(b"AcroForm").is_err());
    let page = doc.get_dictionary(doc.get_pages()[&1]).unwrap();
    assert!(page.get(b"Annots").is_err(), "no widgets left");
    let xobjects = page
        .get(b"Resources")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"XObject")
        .unwrap()
        .as_dict()
        .unwrap();
    assert_eq!(
        xobjects.len(),
        8,
        "6 fields with one widget and 2 radio buttons: every widget drawn"
    );

    // a file filled by another program with NeedAppearances and no appearance: drawn first
    let mut doc = Document::load("testdata/form-fill.pdf").unwrap();
    let name = widgets(&doc, "name")[0];
    let w = doc.get_dictionary_mut(name).unwrap();
    w.set("V", lopdf::text_string("Von außen gesetzt"));
    w.remove(b"AP");
    let form = doc.catalog().unwrap().get(b"AcroForm").unwrap().as_reference().unwrap();
    doc.get_dictionary_mut(form).unwrap().set("NeedAppearances", true);
    let file = at(&dir, "viewer.pdf");
    doc.save(&file).unwrap();
    let out = at(&dir, "viewer-flat.pdf");
    call(
        &c,
        "pdf.form-fill",
        json!({"path": file, "values": {}, "flatten": true, "output": out}),
    )
    .unwrap();
    assert!(page_text(&c, &out).contains("Von außen gesetzt"));
}
