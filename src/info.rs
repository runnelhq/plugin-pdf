//! pdf.info: pages, metadata, encryption, PDF/A, text, form fields, attachments and JavaScript
//! of a PDF.

use std::collections::HashSet;

use lopdf::{Dictionary, Document, Object, ObjectId};
use runnel_plugin::{Action, Call, Cancel, Config, Error, OutputField, Reference, category};
use serde::{Deserialize, Serialize};

use crate::guard::{self, Checked};
use crate::limits::{self, MAX_STREAM};
use crate::text;

#[derive(Debug, Clone, Default, Deserialize, Config)]
#[serde(default)]
pub struct InfoConfig {
    /// PDF file, relative to the project folder or absolute
    #[runnel(required, example = "in/invoice.pdf")]
    pub path: String,
    /// Password to open the file; empty for files without one
    #[runnel(format = "runnel-secret")]
    pub password: String,
}

/// The output of pdf.info.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub pages: usize,
    pub version: String,
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub encrypted: bool,
    pub pdfa: Option<String>,
    pub has_text: bool,
    pub text_pages: usize,
    pub form_fields: usize,
    pub xfa: bool,
    pub attachments: usize,
    pub javascript: bool,
}

pub fn action() -> Action<InfoConfig> {
    let out = |path: &str, typ: &str, doc: &str| OutputField::new(path, typ, doc);
    Action::new("pdf.info", "PDF info", "Returns pages, metadata and contents of a PDF file", run)
        .category(category::FILES)
        .example("type: pdf.info\nwith:\n  path: in/invoice.pdf\n")
        .reference(
            Reference::new()
                .output(out("output.pages", "integer", "Number of pages"))
                .output(out("output.version", "string", "PDF version, e.g. 1.7"))
                .output(out("output.title", "string", "Title from the metadata, null if not set"))
                .output(out("output.author", "string", "Author, null if not set"))
                .output(out("output.subject", "string", "Subject, null if not set"))
                .output(out("output.keywords", "string", "Keywords, null if not set"))
                .output(out("output.creator", "string", "Program that created the original document, null if not set"))
                .output(out("output.producer", "string", "Program that wrote the PDF, null if not set"))
                .output(out("output.created", "datetime", "Time of creation, null if not set"))
                .output(out("output.modified", "datetime", "Time of the last change, null if not set"))
                .output(out("output.encrypted", "boolean", "Whether the file is encrypted, also without a password to open it"))
                .output(out("output.pdfa", "string", "PDF/A part and conformance, e.g. 3B, null for other files"))
                .output(out("output.hasText", "boolean", "Whether any page has text one can read; false for scans and fonts without a text mapping"))
                .output(out("output.textPages", "integer", "Number of pages with such text"))
                .output(out("output.formFields", "integer", "Number of form fields"))
                .output(out("output.xfa", "boolean", "Whether the form is an XFA form, which pdf.form-read cannot read"))
                .output(out("output.attachments", "integer", "Number of embedded files"))
                .output(out("output.javascript", "boolean", "Whether the file contains JavaScript; it is never run"))
                .errors("Fails when the file does not exist, is not a PDF, is damaged, needs a password that is missing or wrong, or exceeds a limit.")
                .limit("Files up to 200 MB with at most 10,000 pages and 2,000,000 objects.")
                .limit("Each stream unpacks to at most 64 MB, all streams but images together to at most 512 MB.")
                .limit("A content stream has at most 1,000,000 operators and nests q at most 64 deep."),
        )
}

fn run(call: &Call, c: InfoConfig) -> Result<Info, Error> {
    let path = limits::resolve(&call.project_dir, &c.path)?;
    let cancel = call.cancel().clone();
    let name = c.path.clone();
    Ok(limits::with_stack(move || {
        let data = limits::read(&path, &name)?;
        inspect(&data, &c.password, &name, &cancel)
    })?)
}

/// Everything pdf.info returns, from the bytes of a file.
pub fn inspect(data: &[u8], password: &str, name: &str, cancel: &Cancel) -> Result<Info, String> {
    let mut checked = guard::open(data, password, name, cancel)?;
    let mut info = describe(&checked);
    let (_, pages) = text::pages(checked.clean_bytes()?, cancel, |_| true)?;
    info.text_pages = pages.iter().filter(|(_, p)| p.has_text()).count();
    info.has_text = info.text_pages > 0;
    Ok(info)
}

/// What the document says about itself, without its text.
fn describe(checked: &Checked) -> Info {
    let doc = &checked.doc;
    let meta = doc
        .trailer
        .get(b"Info")
        .and_then(|i| doc.dereference(i))
        .and_then(|(_, i)| i.as_dict())
        .ok();
    let text = |key: &[u8]| {
        meta.and_then(|m| m.get(key).ok())
            .and_then(|o| lopdf::decode_text_string(o).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let catalog = doc.catalog().ok();
    let form = catalog.and_then(|c| dict_at(doc, c, b"AcroForm"));
    Info {
        pages: doc.get_pages().len(),
        version: doc.version.clone(),
        title: text(b"Title"),
        author: text(b"Author"),
        subject: text(b"Subject"),
        keywords: text(b"Keywords"),
        creator: text(b"Creator"),
        producer: text(b"Producer"),
        created: text(b"CreationDate").and_then(|d| pdf_date(&d)),
        modified: text(b"ModDate").and_then(|d| pdf_date(&d)),
        encrypted: checked.encrypted,
        pdfa: catalog.and_then(|c| pdfa(doc, c)),
        form_fields: form.map_or(0, |f| form_fields(doc, f)),
        xfa: form.is_some_and(|f| f.has(b"XFA")),
        attachments: catalog
            .and_then(|c| dict_at(doc, c, b"Names"))
            .and_then(|n| dict_at(doc, n, b"EmbeddedFiles"))
            .map_or(0, |t| name_tree_len(doc, t)),
        javascript: doc.objects.values().any(|o| has_javascript(o, 0)),
        ..Info::default()
    }
}

/// The dictionary under key, direct or referenced.
fn dict_at<'a>(doc: &'a Document, d: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
    d.get(key)
        .and_then(|o| doc.dereference(o))
        .and_then(|(_, o)| o.as_dict())
        .ok()
}

/// A PDF date (D:YYYYMMDDHHmmSSOHH'mm', parts from the month on optional) as RFC 3339.
pub fn pdf_date(s: &str) -> Option<String> {
    let s = s.trim().strip_prefix("D:").unwrap_or(s.trim());
    let digits: String = s.chars().take_while(char::is_ascii_digit).take(14).collect();
    if digits.len() < 4 || !digits.len().is_multiple_of(2) {
        return None;
    }
    let part = |i: usize, default: u32| digits.get(i..i + 2).map_or(Some(default), |p| p.parse().ok());
    let (mo, d, h, mi, se) = (part(4, 1)?, part(6, 1)?, part(8, 0)?, part(10, 0)?, part(12, 0)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 59 {
        return None;
    }
    let rest = &s[digits.len()..];
    let zone = match rest.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let z: String = rest[1..].chars().filter(char::is_ascii_digit).take(4).collect();
            let (zh, zm) = (
                z.get(0..2)?.parse::<u32>().ok()?,
                z.get(2..4).map_or(Some(0), |m| m.parse().ok())?,
            );
            if zh > 23 || zm > 59 {
                return None;
            }
            format!("{sign}{zh:02}:{zm:02}")
        }
        _ => "Z".into(), // Z or without zone: taken as UTC
    };
    Some(format!("{}-{mo:02}-{d:02}T{h:02}:{mi:02}:{se:02}{zone}", &digits[0..4]))
}

/// Part and conformance of PDF/A from the XMP metadata, e.g. 3B.
fn pdfa(doc: &Document, catalog: &Dictionary) -> Option<String> {
    let id = catalog.get(b"Metadata").and_then(Object::as_reference).ok()?;
    let xmp = doc.get_object(id).ok()?.as_stream().ok()?;
    let xml = xmp.decompressed_content_with_limit(MAX_STREAM).ok()?;
    let xml = String::from_utf8_lossy(&xml);
    let part = xmp_value(&xml, "pdfaid:part")?;
    Some(format!(
        "{part}{}",
        xmp_value(&xml, "pdfaid:conformance").unwrap_or_default()
    ))
}

/// The value of a simple XMP property, as attribute (name="v") or element (<name>v</name>).
pub fn xmp_value(xml: &str, name: &str) -> Option<String> {
    let value = if let Some(i) = xml.find(&format!("{name}=")) {
        let rest = &xml[i + name.len() + 1..];
        let quote = rest.chars().next().filter(|q| *q == '"' || *q == '\'')?;
        rest[1..].split(quote).next()?
    } else {
        let i = xml.find(&format!("<{name}>"))?;
        xml[i + name.len() + 2..].split('<').next()?
    };
    let value = value.trim();
    (!value.is_empty() && value.len() <= 16).then(|| value.to_string())
}

/// Number of terminal fields of a form (with a name and without kids that have one).
fn form_fields(doc: &Document, form: &Dictionary) -> usize {
    let mut stack: Vec<ObjectId> = refs(form.get(b"Fields").ok());
    let (mut seen, mut count) = (HashSet::new(), 0);
    while let Some(id) = stack.pop() {
        if !seen.insert(id) || seen.len() > limits::MAX_OBJECTS {
            continue;
        }
        let Ok(field) = doc.get_dictionary(id) else { continue };
        let named_kids: Vec<ObjectId> = refs(field.get(b"Kids").ok())
            .into_iter()
            .filter(|k| doc.get_dictionary(*k).is_ok_and(|d| d.has(b"T")))
            .collect();
        if named_kids.is_empty() {
            count += usize::from(field.has(b"T"));
        } else {
            stack.extend(named_kids);
        }
    }
    count
}

fn refs(list: Option<&Object>) -> Vec<ObjectId> {
    list.and_then(|l| l.as_array().ok())
        .map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect())
        .unwrap_or_default()
}

/// Number of entries of a name tree.
fn name_tree_len(doc: &Document, root: &Dictionary) -> usize {
    let mut stack = vec![(root.clone(), 0u32)];
    let (mut seen, mut count) = (HashSet::new(), 0);
    while let Some((node, depth)) = stack.pop() {
        count += node.get(b"Names").and_then(Object::as_array).map_or(0, |n| n.len() / 2);
        if depth >= 32 {
            continue;
        }
        for kid in refs(node.get(b"Kids").ok()) {
            if seen.insert(kid) {
                if let Ok(d) = doc.get_dictionary(kid) {
                    stack.push((d.clone(), depth + 1));
                }
            }
        }
    }
    count
}

/// Whether an object contains a JavaScript action (/S /JavaScript or a /JS entry); nesting is
/// at most 100 deep after loading.
fn has_javascript(o: &Object, depth: u32) -> bool {
    if depth > 128 {
        return false;
    }
    match o {
        Object::Dictionary(d) => {
            d.has(b"JS")
                || d.get(b"S").and_then(Object::as_name).ok() == Some(b"JavaScript".as_slice())
                || d.iter().any(|(_, v)| has_javascript(v, depth + 1))
        }
        Object::Array(a) => a.iter().any(|v| has_javascript(v, depth + 1)),
        Object::Stream(s) => has_javascript(&Object::Dictionary(s.dict.clone()), depth + 1),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(
            pdf_date("D:20261210143005+01'00'").unwrap(),
            "2026-12-10T14:30:05+01:00"
        );
        assert_eq!(pdf_date("D:20261210143005Z").unwrap(), "2026-12-10T14:30:05Z");
        assert_eq!(pdf_date("D:2026").unwrap(), "2026-01-01T00:00:00Z");
        assert_eq!(pdf_date("20261210").unwrap(), "2026-12-10T00:00:00Z");
        assert_eq!(pdf_date("D:20261210143005-05").unwrap(), "2026-12-10T14:30:05-05:00");
        assert_eq!(pdf_date("D:20261310"), None);
        assert_eq!(pdf_date("yesterday"), None);
    }

    #[test]
    fn xmp() {
        let a = r#"<rdf:Description pdfaid:part="3" pdfaid:conformance="B"/>"#;
        assert_eq!(xmp_value(a, "pdfaid:part").unwrap(), "3");
        assert_eq!(xmp_value(a, "pdfaid:conformance").unwrap(), "B");
        let e = "<pdfaid:part>2</pdfaid:part><pdfaid:conformance>U</pdfaid:conformance>";
        assert_eq!(xmp_value(e, "pdfaid:part").unwrap(), "2");
        assert_eq!(xmp_value(e, "pdfaid:conformance").unwrap(), "U");
        assert_eq!(xmp_value("<x/>", "pdfaid:part"), None);
    }
}
