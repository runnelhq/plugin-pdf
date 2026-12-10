//! Shared by the tests: crafted PDFs from outside that must not crash the plugin.

#![allow(dead_code)]

use lopdf::{Stream, dictionary};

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
