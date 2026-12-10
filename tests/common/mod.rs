//! Shared by the tests: crafted PDFs from outside that must not crash the plugin, and a PDF
//! with attachments of every kind.

#![allow(dead_code)]

use lopdf::{Dictionary, Document, Object, Stream, dictionary};

/// A PDF with the given objects (1 is the catalog) and a correct cross-reference table.
pub fn pdf(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend(o);
        out.extend(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// Catalog, page tree and one page with content object 4 and the resources given.
pub fn one_page(resources: &str, more: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << {resources} >> >>")
            .into_bytes(),
    ];
    objects.extend(more);
    objects
}

/// A stream object with its raw bytes.
pub fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut s = format!("<< /Length {} {dict} >>\nstream\n", data.len()).into_bytes();
    s.extend(data);
    s.extend(b"\nendstream");
    s
}

/// A stream of n zero bytes, compressed with Flate (dictionary entries without Length).
pub fn zeros(dict: &str, n: usize) -> Vec<u8> {
    let mut s = Stream::new(dictionary! {}, vec![0u8; n]);
    s.compress().unwrap();
    stream(&format!("/Filter /FlateDecode {dict}"), &s.content)
}

const HELVETICA: &str = "/Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >>";

/// Crafted files with what must happen: Some(text of the error) or None (reads without error).
pub fn crafted() -> Vec<(&'static str, Vec<u8>, Option<&'static str>)> {
    let deep = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
    let text = b"BT /F1 12 Tf 72 700 Td (Hallo) Tj ET".to_vec();
    vec![
        (
            "content unpacks to 100 MB",
            pdf(&one_page(HELVETICA, vec![zeros("", 100 << 20)])),
            Some("a stream unpacks to more than 64.0 MB"),
        ),
        (
            "font program unpacks to 100 MB",
            pdf(&one_page(
                "/Font << /F1 << /Type /Font /Subtype /TrueType /BaseFont /X /FontDescriptor 6 0 R >> >>",
                vec![
                    stream("", &text),
                    zeros("", 100 << 20),
                    b"<< /Type /FontDescriptor /FontName /X /Flags 32 /FontFile2 5 0 R >>".to_vec(),
                ],
            )),
            Some("a stream unpacks to more than 64.0 MB"),
        ),
        (
            "200,000 nested arrays in the content",
            pdf(&one_page(HELVETICA, vec![stream("", format!("BT {} TJ ET", deep(200_000)).as_bytes())])),
            Some("a content stream cannot be read"),
        ),
        (
            "200,000 nested arrays in a form",
            pdf(&one_page(
                "/XObject << /X 5 0 R >>",
                vec![
                    stream("", b"/X Do"),
                    stream("/Type /XObject /Subtype /Form /BBox [0 0 10 10]", deep(200_000).as_bytes()),
                ],
            )),
            Some("a content stream cannot be read"),
        ),
        (
            "200,000 nested arrays in the page",
            pdf(&[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
                format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /X {} >>", deep(200_000)).into_bytes(),
            ]),
            None,
        ),
        (
            "q nested 100,000 deep",
            pdf(&one_page(HELVETICA, vec![compressed(&"q ".repeat(100_000))])),
            Some("nests q deeper than 64"),
        ),
        (
            "form that draws itself",
            pdf(&one_page(
                "/XObject << /X 5 0 R >>",
                vec![
                    stream("", b"/X Do"),
                    stream("/Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /X 5 0 R >> >>", b"/X Do"),
                ],
            )),
            None,
        ),
        (
            "page tree with a loop",
            pdf(&[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Kids [2 0 R 3 0 R] /Count 2 >>".to_vec(),
                format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << {HELVETICA} >> >>")
                    .into_bytes(),
                stream("", &text),
            ]),
            None,
        ),
    ]
}

/// A stream with text, compressed.
fn compressed(content: &str) -> Vec<u8> {
    let mut s = Stream::new(dictionary! {}, content.as_bytes().to_vec());
    s.compress().unwrap();
    stream("/Filter /FlateDecode", &s.content)
}

/// Path of a file in testdata/.
pub fn testdata(name: &str) -> String {
    format!("{}/testdata/{name}", env!("CARGO_MANIFEST_DIR"))
}

/// A file specification with its embedded file.
fn spec(doc: &mut Document, name: &str, content: &[u8], extra: Dictionary, params: Dictionary) -> Object {
    let mut file = Stream::new(
        dictionary! {"Type" => "EmbeddedFile", "Params" => params},
        content.to_vec(),
    );
    file.compress().unwrap();
    let file = doc.add_object(file);
    let mut d = dictionary! {
        "Type" => "Filespec",
        "F" => Object::string_literal(name),
        "UF" => Object::string_literal(name),
        "EF" => dictionary! {"F" => file, "UF" => file},
    };
    d.extend(&extra);
    Object::Reference(doc.add_object(d))
}

/// One page; the document has factur-x.xml (Alternative, in AF) and evil names in its name
/// tree, the page two attachment annotations, one of them the XML again.
pub fn attachments() -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let xml = spec(
        &mut doc,
        "factur-x.xml",
        b"<?xml version='1.0'?><rsm:CrossIndustryInvoice/>",
        dictionary! {"AFRelationship" => "Alternative", "Desc" => Object::string_literal("Factur-X invoice")},
        dictionary! {"CreationDate" => Object::string_literal("D:20261210143005+01'00'"), "ModDate" => Object::string_literal("D:20261211080000Z"), "Size" => 46},
    );
    if let Object::Reference(id) = xml {
        let ef = doc
            .get_dictionary(id)
            .unwrap()
            .get(b"EF")
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"F")
            .unwrap()
            .as_reference()
            .unwrap();
        doc.get_object_mut(ef)
            .unwrap()
            .as_stream_mut()
            .unwrap()
            .dict
            .set("Subtype", Object::Name(b"text/xml".to_vec()));
    }
    let evil = spec(&mut doc, "../../evil.txt", b"x", dictionary! {}, dictionary! {});
    let con = spec(&mut doc, "CON", b"con", dictionary! {}, dictionary! {});
    let twice = spec(&mut doc, "factur-x.XML", b"<other/>", dictionary! {}, dictionary! {});
    let on_page = spec(
        &mut doc,
        "Notiz:1.txt",
        "Prüfvermerk".as_bytes(),
        dictionary! {},
        dictionary! {},
    );
    let annot = |fs: Object| {
        Object::Dictionary(
            dictionary! {"Type" => "Annot", "Subtype" => "FileAttachment", "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()], "FS" => fs},
        )
    };
    let pages_id = doc.new_object_id();
    let content = doc.add_object(Stream::new(dictionary! {}, b"BT ET".to_vec()));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Contents" => content, "Annots" => vec![annot(on_page), annot(xml.clone())],
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1}),
    );
    // a name tree with a kid, as larger files have
    let kid = doc.add_object(dictionary! {"Names" => vec![
        Object::string_literal("3"), con, Object::string_literal("4"), twice,
    ]});
    let tree = dictionary! {"Kids" => vec![
        Object::Reference(doc.add_object(dictionary! {"Names" => vec![
            Object::string_literal("1"), xml.clone(), Object::string_literal("2"), evil,
        ]})),
        Object::Reference(kid),
    ]};
    let catalog = doc.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => pages_id,
        "Names" => dictionary! {"EmbeddedFiles" => tree},
        "AF" => vec![xml],
    });
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

/// A form with nested names, a filled text, a checked box, radio buttons with widgets, a list
/// with two chosen options, a push button and a signature; with xfa also XFA data, and with
/// only_xfa no AcroForm fields at all.
pub fn form(xfa: bool, only_xfa: bool) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1}),
    );
    let widget = |doc: &mut Document, parent: Option<lopdf::ObjectId>, extra: Dictionary| {
        let mut d = dictionary! {"Type" => "Annot", "Subtype" => "Widget", "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()], "P" => page};
        if let Some(p) = parent {
            d.set("Parent", p);
        }
        d.extend(&extra);
        doc.add_object(d)
    };
    // kunde.name and kunde.nr below a node without a type
    let kunde = doc.new_object_id();
    let name = widget(
        &mut doc,
        Some(kunde),
        dictionary! {"T" => Object::string_literal("name"), "FT" => "Tx", "V" => lopdf::text_string("Müller & Söhne")},
    );
    let nr = widget(
        &mut doc,
        Some(kunde),
        dictionary! {"T" => Object::string_literal("nr"), "FT" => "Tx"},
    );
    doc.objects.insert(
        kunde,
        Object::Dictionary(
            dictionary! {"T" => Object::string_literal("kunde"), "Kids" => vec![name.into(), nr.into()]},
        ),
    );
    let bezahlt = widget(
        &mut doc,
        None,
        dictionary! {"T" => Object::string_literal("bezahlt"), "FT" => "Btn", "V" => "Yes"},
    );
    // radio buttons: the field has the value, its widgets have no name
    let zahlart = doc.new_object_id();
    let w1 = widget(&mut doc, Some(zahlart), dictionary! {"AS" => "Off"});
    let w2 = widget(&mut doc, Some(zahlart), dictionary! {"AS" => "Lastschrift"});
    doc.objects.insert(zahlart, Object::Dictionary(dictionary! {"T" => Object::string_literal("zahlart"), "FT" => "Btn", "Ff" => 1 << 15, "V" => "Lastschrift", "Kids" => vec![w1.into(), w2.into()]}));
    let artikel = widget(
        &mut doc,
        None,
        dictionary! {"T" => Object::string_literal("artikel"), "FT" => "Ch", "Ff" => 1 << 21, "Opt" => vec![Object::string_literal("Schraube"), Object::string_literal("Mutter"), Object::string_literal("Dübel")], "V" => vec![Object::string_literal("Schraube"), lopdf::text_string("Dübel")]},
    );
    let senden = widget(
        &mut doc,
        None,
        dictionary! {"T" => Object::string_literal("senden"), "FT" => "Btn", "Ff" => 1 << 16},
    );
    let signatur = widget(
        &mut doc,
        None,
        dictionary! {"T" => Object::string_literal("signatur"), "FT" => "Sig"},
    );
    let fields: Vec<Object> = if only_xfa {
        vec![]
    } else {
        vec![
            kunde.into(),
            bezahlt.into(),
            zahlart.into(),
            artikel.into(),
            senden.into(),
            signatur.into(),
        ]
    };
    let mut acro = dictionary! {"Fields" => fields};
    if xfa {
        let x = doc.add_object(Stream::new(
            dictionary! {},
            b"<xdp:xdp xmlns:xdp=\"http://ns.adobe.com/xdp/\"/>".to_vec(),
        ));
        acro.set("XFA", x);
    }
    let catalog = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id, "AcroForm" => acro});
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}
