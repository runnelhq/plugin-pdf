//! pdf.stamp: the stamp is read again with pdf.text and lopdf; placement on rotated pages,
//! images with transparency, encrypted files and refusals.

mod common;

use std::path::{Path, PathBuf};

use lopdf::content::Content;
use lopdf::{Document, Object, ObjectId};
use runnel_plugin::code;
use runnel_plugin::testing::Client;
use serde_json::{Value, json};

fn call(c: &Client, config: Value) -> Result<Value, String> {
    call_type(c, "pdf.stamp", config)
}

fn call_type(c: &Client, typ: &str, config: Value) -> Result<Value, String> {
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
    let dir = std::env::temp_dir().join(format!("pdf-stamp-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn at(dir: &Path, p: &str) -> String {
    dir.join(p).to_string_lossy().into_owned()
}

fn page_texts(c: &Client, path: &str, password: &str) -> Vec<String> {
    let got = call_type(c, "pdf.text", json!({"path": path, "password": password})).unwrap();
    got["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["text"].as_str().unwrap().to_string())
        .collect()
}

fn page(doc: &Document, n: u32) -> ObjectId {
    doc.get_pages()[&n]
}

/// The contents of a page as a list of stream ids.
fn contents(doc: &Document, id: ObjectId) -> Vec<ObjectId> {
    match doc.get_dictionary(id).unwrap().get(b"Contents").unwrap() {
        Object::Array(a) => a.iter().map(|o| o.as_reference().unwrap()).collect(),
        o => vec![o.as_reference().unwrap()],
    }
}

/// Where the origin of the stamp (its centre) lands in the coordinates of the page: the product
/// of the first two `cm` of the stamp's stream.
fn centre(doc: &Document, stream: ObjectId) -> (f64, f64) {
    let data = doc
        .get_object(stream)
        .unwrap()
        .as_stream()
        .unwrap()
        .decompressed_content()
        .unwrap();
    let ops = Content::decode(&data).unwrap().operations;
    let cms: Vec<Vec<f64>> = ops
        .iter()
        .filter(|o| o.operator == "cm")
        .take(2)
        .map(|o| o.operands.iter().map(|v| v.as_float().unwrap() as f64).collect())
        .collect();
    let (m, s) = (&cms[0], &cms[1]);
    let (x, y) = (s[4], s[5]);
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

#[test]
fn text_on_chosen_pages() {
    let dir = project("text");
    let c = Client::start(&pdf::plugin());
    let before = page_texts(&c, "testdata/three-pages.pdf", "");
    let out = at(&dir, "out.pdf");
    let got = call(
        &c,
        json!({"path": "testdata/three-pages.pdf", "text": "BEZAHLT\nam 10.12.2026 – Größe €", "font": "helvetica-bold",
               "color": "#c00000", "opacity": 0.5, "size": 10, "position": "bottom", "margin": 4, "pages": "2-", "output": out}),
    )
    .unwrap();
    assert_eq!(got, json!({"path": out, "pageCount": 3, "stamped": 2}));
    let after = page_texts(&c, &out, "");
    assert_eq!(after[0], before[0]);
    for p in &after[1..] {
        assert!(p.contains("BEZAHLT"), "{p}");
        assert!(p.contains("am 10.12.2026 – Größe €"), "{p}");
    }
    assert!(after[1].contains(&before[1][..40]), "the content stays");

    let doc = Document::load(&out).unwrap();
    let id = page(&doc, 2);
    let streams = contents(&doc, id);
    let first = doc.get_object(streams[0]).unwrap().as_stream().unwrap();
    assert_eq!(first.content, b"q\n", "over: the old content is wrapped");
    let res = doc
        .get_dictionary(id)
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_dict()
        .unwrap();
    let font = res.get(b"Font").unwrap().as_dict().unwrap().get(b"RnStamp").unwrap();
    let font = doc.get_dictionary(font.as_reference().unwrap()).unwrap();
    assert_eq!(font.get(b"BaseFont").unwrap().as_name().unwrap(), b"Helvetica-Bold");
    let gs = res
        .get(b"ExtGState")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"RnStamp")
        .unwrap();
    let gs = doc.get_dictionary(gs.as_reference().unwrap()).unwrap();
    assert_eq!(gs.get(b"ca").unwrap().as_float().unwrap(), 0.5);
    // middle of A4 at the bottom: two lines of 10 pt are 22 pt high, 4 pt from the edge
    let (x, y) = centre(&doc, *streams.last().unwrap());
    assert!((x - 297.64).abs() < 0.1 && (y - 15.0).abs() < 0.1, "{x} {y}");
}

#[test]
fn placed_as_the_page_is_shown() {
    let dir = project("rotated");
    let c = Client::start(&pdf::plugin());
    // MediaBox 841.89 × 595.28 with /Rotate 90: shown upright as 595.28 × 841.89; the top
    // right corner shown is the top left corner of the page (0, 595.28)
    let out = at(&dir, "out.pdf");
    call(
        &c,
        json!({"path": "testdata/rotated.pdf", "text": "X", "size": 20, "position": "top-right", "margin": 10, "output": out}),
    )
    .unwrap();
    let doc = Document::load(&out).unwrap();
    let streams = contents(&doc, page(&doc, 1));
    let (x, y) = centre(&doc, *streams.last().unwrap());
    assert!(x < 50.0 && y > 545.0, "{x} {y}");
    assert!(page_texts(&c, &out, "")[0].contains('X'));
    // without the page's rotation, top right is (841.89, 595.28)
    let out = at(&dir, "plain.pdf");
    call(
        &c,
        json!({"path": "testdata/helvetica.pdf", "text": "X", "position": "bottom-left", "margin": 0, "output": out}),
    )
    .unwrap();
    let doc = Document::load(&out).unwrap();
    let streams = contents(&doc, page(&doc, 1));
    let (x, y) = centre(&doc, *streams.last().unwrap());
    assert!(x > 0.0 && x < 20.0 && y > 0.0 && y < 20.0, "{x} {y}");
    // turned by 90°: the box of 24 × 13.3 pt becomes 13.3 × 24 pt and keeps off the edges
    let out = at(&dir, "turned.pdf");
    call(
        &c,
        json!({"path": "testdata/helvetica.pdf", "text": "XX", "rotate": 90, "position": "bottom-left", "margin": 0, "output": out}),
    )
    .unwrap();
    let doc = Document::load(&out).unwrap();
    let streams = contents(&doc, page(&doc, 1));
    let (x, y) = centre(&doc, *streams.last().unwrap());
    assert!((x - 12.0).abs() < 0.1 && (y - 16.01).abs() < 0.1, "{x} {y}");
    let data = doc
        .get_object(*streams.last().unwrap())
        .unwrap()
        .as_stream()
        .unwrap()
        .content
        .clone();
    assert!(
        String::from_utf8_lossy(&data).contains("0 1 -1 0 12 16.008 cm"),
        "{}",
        String::from_utf8_lossy(&data)
    );
}

#[test]
fn images() {
    let dir = project("images");
    let c = Client::start(&pdf::plugin());
    let image = |file: &str, width: f64, layer: &str| {
        let out = at(&dir, &format!("{file}.pdf"));
        let got = call(
            &c,
            json!({"path": "testdata/helvetica.pdf", "image": format!("testdata/{file}"), "width": width,
                   "layer": layer, "position": "bottom-right", "output": out, "ifExists": "replace"}),
        )
        .unwrap();
        assert_eq!(got["stamped"], 1);
        let doc = Document::load(&out).unwrap();
        let id = page(&doc, 1);
        let res = doc
            .get_dictionary(id)
            .unwrap()
            .get(b"Resources")
            .unwrap()
            .as_dict()
            .unwrap();
        let x = res.get(b"XObject").unwrap().as_dict().unwrap().get(b"RnStamp").unwrap();
        let x = doc
            .get_object(x.as_reference().unwrap())
            .unwrap()
            .as_stream()
            .unwrap()
            .clone();
        let streams = contents(&doc, id);
        (doc, x, streams)
    };
    for (file, filter, smask) in [
        ("stamp-rgba.png", "FlateDecode", true),
        ("stamp-palette.png", "FlateDecode", true),
        ("stamp.jpg", "DCTDecode", false),
        ("stamp-cmyk.jpg", "DCTDecode", false),
    ] {
        let (doc, x, streams) = image(file, 90.0, "over");
        assert_eq!(x.dict.get(b"Width").unwrap().as_i64().unwrap(), 120, "{file}");
        assert_eq!(
            x.dict.get(b"Filter").unwrap().as_name().unwrap(),
            filter.as_bytes(),
            "{file}"
        );
        assert_eq!(x.dict.has(b"SMask"), smask, "{file}");
        if smask {
            let m = doc
                .get_object(x.dict.get(b"SMask").unwrap().as_reference().unwrap())
                .unwrap()
                .as_stream()
                .unwrap();
            let alpha = m.decompressed_content().unwrap();
            assert_eq!(alpha.len(), 120 * 60, "{file}");
            assert_eq!(alpha[0], 0, "{file}: transparent corner");
            assert_eq!(alpha[120 * 30 + 3], 255, "{file}: opaque frame");
        }
        if file == "stamp-cmyk.jpg" {
            assert_eq!(x.dict.get(b"ColorSpace").unwrap().as_name().unwrap(), b"DeviceCMYK");
        }
        // width 90 pt, height from the aspect 2:1, 36 pt from the bottom right of A4
        let (cx, cy) = centre(&doc, *streams.last().unwrap());
        assert!(
            (cx - (595.28 - 36.0 - 45.0)).abs() < 0.1 && (cy - (36.0 + 22.5)).abs() < 0.1,
            "{cx} {cy}"
        );
    }
    // under: the stamp comes first, the old content after it
    let (doc, _, streams) = image("stamp-rgba.png", 0.0, "under");
    let first = doc.get_object(streams[0]).unwrap().as_stream().unwrap();
    assert!(
        first.content.ends_with(b"Q"),
        "{:?}",
        String::from_utf8_lossy(&first.content)
    );
    assert!(
        String::from_utf8_lossy(&first.content).contains("90 0 0 45 -45 -22.5 cm"),
        "96 dpi: 120 px = 90 pt"
    );
}

#[test]
fn encrypted_stays_encrypted() {
    let dir = project("crypt");
    let c = Client::start(&pdf::plugin());
    let out = at(&dir, "out.pdf");
    call(
        &c,
        json!({"path": "testdata/user-password.pdf", "password": "geheim", "text": "KOPIE", "output": out}),
    )
    .unwrap();
    let e = call_type(&c, "pdf.info", json!({"path": out})).unwrap_err();
    assert!(e.contains("is protected by a password"), "{e}");
    assert!(page_texts(&c, &out, "geheim")[0].contains("KOPIE"));
}

#[test]
fn stamps_the_file_itself() {
    let dir = project("self");
    let c = Client::start(&pdf::plugin());
    let file = at(&dir, "in.pdf");
    std::fs::copy("testdata/helvetica.pdf", &file).unwrap();
    let e = call(&c, json!({"path": file, "text": "A", "output": file})).unwrap_err();
    assert!(e.contains("exists"), "{e}");
    call(
        &c,
        json!({"path": file, "text": "A", "output": file, "ifExists": "replace"}),
    )
    .unwrap();
    call(
        &c,
        json!({"path": file, "text": "B", "output": file, "ifExists": "replace"}),
    )
    .unwrap();
    let doc = Document::load(&file).unwrap();
    let res = doc
        .get_dictionary(page(&doc, 1))
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_dict()
        .unwrap();
    let fonts = res.get(b"Font").unwrap().as_dict().unwrap();
    assert!(
        fonts.has(b"RnStamp") && fonts.has(b"RnStamp1"),
        "a second stamp gets its own name"
    );
    let text = &page_texts(&c, &file, "")[0];
    assert!(text.contains('A') && text.contains('B'));
}

#[test]
fn refusals() {
    let dir = project("refuse");
    let c = Client::start(&pdf::plugin());
    let out = at(&dir, "out.pdf");
    let bad_png = at(&dir, "bad.png");
    let mut interlaced = std::fs::read("testdata/stamp-rgba.png").unwrap();
    interlaced[8 + 8 + 12] = 1; // interlace method in IHDR (the CRC is not checked)
    std::fs::write(&bad_png, &interlaced).unwrap();
    let huge = at(&dir, "huge.png");
    let mut big = std::fs::read("testdata/stamp-rgba.png").unwrap();
    big[16..24].copy_from_slice(&[0, 0, 0x27, 0x10, 0, 0, 0x27, 0x11]); // 10000 × 10001
    std::fs::write(&huge, &big).unwrap();
    let text = at(&dir, "text.png");
    std::fs::write(&text, "not an image").unwrap();
    let base = json!({"path": "testdata/helvetica.pdf", "output": out});
    let with = |more: Value| {
        let mut v = base.clone();
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        v
    };
    for (config, want) in [
        (json!({}), "set text or image"),
        (json!({"text": "A", "image": "testdata/stamp.jpg"}), "not both"),
        (json!({"text": "A", "color": "red"}), "color must be like #c00000"),
        (json!({"text": "Ж"}), "the standard fonts do not have the character 'Ж'"),
        (json!({"text": "A", "font": "arial"}), "font \"arial\""),
        (json!({"text": "A", "size": 0}), "size must be between 1 and 1000"),
        (json!({"text": "A", "opacity": 2}), "opacity must be between 0 and 1"),
        (json!({"text": "A", "position": "middle"}), "position \"middle\""),
        (json!({"text": "A", "layer": "top"}), "layer must be over or under"),
        (json!({"text": "A", "pages": "2"}), "page 2 does not exist"),
        (json!({"image": "testdata/missing.png"}), "file not found"),
        (json!({"image": bad_png}), "interlaced"),
        (json!({"image": huge}), "too many pixels"),
        (json!({"image": text}), "not a PNG or JPEG image"),
    ] {
        let e = call(&c, with(config.clone())).unwrap_err();
        assert!(e.contains(want), "{config}: {e}");
    }
    assert!(!Path::new(&out).exists(), "nothing is written");
}

#[test]
fn own_fonts() {
    let dir = project("fonts");
    let c = Client::start(&pdf::plugin());
    for (file, subtype, key) in [
        ("runnel-test-sans.ttf", "CIDFontType2", "FontFile2"),
        ("runnel-test-sans.otf", "CIDFontType0", "FontFile3"),
    ] {
        let out = at(&dir, &format!("{file}.pdf"));
        let got = call(
            &c,
            json!({"path": "testdata/helvetica.pdf", "text": "Łódź ő → Ж\nKOPIE", "fontFile": format!("testdata/{file}"),
                   "size": 12, "position": "bottom", "margin": 4, "output": out}),
        )
        .unwrap();
        assert_eq!(got["stamped"], 1);
        let text = &page_texts(&c, &out, "")[0];
        assert!(text.contains("Łódź ő → Ж") && text.contains("KOPIE"), "{file}: {text}");
        let doc = Document::load(&out).unwrap();
        let res = doc
            .get_dictionary(page(&doc, 1))
            .unwrap()
            .get(b"Resources")
            .unwrap()
            .as_dict()
            .unwrap();
        let font = res.get(b"Font").unwrap().as_dict().unwrap().get(b"RnStamp").unwrap();
        let font = doc.get_dictionary(font.as_reference().unwrap()).unwrap();
        assert_eq!(font.get(b"Subtype").unwrap().as_name().unwrap(), b"Type0");
        assert_eq!(font.get(b"Encoding").unwrap().as_name().unwrap(), b"Identity-H");
        let cid = font.get(b"DescendantFonts").unwrap().as_array().unwrap()[0]
            .as_reference()
            .unwrap();
        let cid = doc.get_dictionary(cid).unwrap();
        assert_eq!(
            cid.get(b"Subtype").unwrap().as_name().unwrap(),
            subtype.as_bytes(),
            "{file}"
        );
        let descriptor = doc
            .get_dictionary(cid.get(b"FontDescriptor").unwrap().as_reference().unwrap())
            .unwrap();
        let embedded = doc
            .get_object(descriptor.get(key.as_bytes()).unwrap().as_reference().unwrap())
            .unwrap();
        let embedded = embedded.as_stream().unwrap().decompressed_content().unwrap();
        assert_eq!(
            embedded,
            std::fs::read(format!("testdata/{file}")).unwrap(),
            "{file}: embedded whole"
        );
        // widths only of the glyphs used: Ł ó d ź space ő → Ж K O P I E
        assert_eq!(cid.get(b"W").unwrap().as_array().unwrap().len(), 2 * 13, "{file}");
    }
    // PDF/A: an embedded font gives no warning
    let out = at(&dir, "pdfa.pdf");
    call(
        &c,
        json!({"path": "testdata/pdfa-3.pdf", "text": "ő", "fontFile": "testdata/runnel-test-sans.ttf", "output": out}),
    )
    .unwrap();
    assert!(!c.log_contains("PDF/A"), "no warning with an embedded font");

    let broken = at(&dir, "broken.ttf");
    let mut data = std::fs::read("testdata/runnel-test-sans.ttf").unwrap();
    data.truncate(200);
    std::fs::write(&broken, &data).unwrap();
    let restricted = at(&dir, "restricted.ttf");
    let mut data = std::fs::read("testdata/runnel-test-sans.ttf").unwrap();
    let os2 = table_offset(&data, b"OS/2");
    data[os2 + 8..os2 + 10].copy_from_slice(&[0, 2]); // fsType: restricted licence
    std::fs::write(&restricted, &data).unwrap();
    for (config, want) in [
        (json!({"text": "€", "fontFile": "testdata/runnel-test-sans.ttf"}), ""),
        (
            json!({"text": "中", "fontFile": "testdata/runnel-test-sans.ttf"}),
            "does not have the character '中'",
        ),
        (
            json!({"text": "A", "fontFile": "testdata/missing.ttf"}),
            "file not found",
        ),
        (
            json!({"text": "A", "fontFile": "testdata/stamp.jpg"}),
            "is not a TrueType or OpenType font",
        ),
        (json!({"text": "A", "fontFile": broken}), "broken.ttf"),
        (json!({"text": "A", "fontFile": restricted}), "does not allow embedding"),
        (json!({"text": "ő"}), "set fontFile"),
    ] {
        let mut v = config.clone();
        v["path"] = json!("testdata/helvetica.pdf");
        v["output"] = json!(at(&dir, "refused.pdf"));
        v["ifExists"] = json!("replace");
        match call(&c, v) {
            Ok(_) => assert!(want.is_empty(), "{config}"),
            Err(e) => assert!(!want.is_empty() && e.contains(want), "{config}: {e}"),
        }
    }
}

/// Where a table of a TrueType font starts.
fn table_offset(font: &[u8], tag: &[u8; 4]) -> usize {
    let n = u16::from_be_bytes([font[4], font[5]]) as usize;
    (0..n)
        .map(|i| 12 + 16 * i)
        .find(|&r| &font[r..r + 4] == tag)
        .map(|r| u32::from_be_bytes(font[r + 8..r + 12].try_into().unwrap()) as usize)
        .unwrap()
}
