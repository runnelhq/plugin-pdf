//! pdf.metadata: title, author, subject, keywords and creator in the document information and,
//! if the file has them, in the XMP metadata, so that both say the same (as PDF/A requires).

use lopdf::{Dictionary, Document, Object, Stream};
use runnel_plugin::{Action, Call, Config, Error, OutputField, Reference, category};
use serde::Deserialize;

use crate::limits::MAX_STREAM;
use crate::merge::WrittenOutput;
use crate::protect::rewrite;

#[derive(Debug, Clone, Deserialize, Config)]
#[serde(default, rename_all = "camelCase")]
pub struct MetadataConfig {
    /// PDF file, relative to the project folder or absolute
    #[runnel(path, required, example = "out/invoice.pdf")]
    pub path: String,
    /// Password to open the file; empty for files without one. The new file keeps the encryption
    #[runnel(format = "runnel-secret")]
    pub password: String,
    /// Title; not set: unchanged, empty: removed
    #[runnel(example = "Invoice RE-2026-0815")]
    pub title: Option<String>,
    /// Author; not set: unchanged, empty: removed
    pub author: Option<String>,
    /// Subject; not set: unchanged, empty: removed
    pub subject: Option<String>,
    /// Keywords, e.g. separated by commas; not set: unchanged, empty: removed
    pub keywords: Option<String>,
    /// Program that created the original document; not set: unchanged, empty: removed
    pub creator: Option<String>,
    /// The new PDF file, relative to the project folder or absolute; may be path to change the file itself
    #[runnel(path, required, example = "out/invoice.pdf")]
    pub output: String,
    /// If output exists: replace it, or fail before anything is written
    #[runnel(values = "replace|fail", default = "fail")]
    pub if_exists: String,
}

impl Default for MetadataConfig {
    fn default() -> Self {
        MetadataConfig {
            path: String::new(),
            password: String::new(),
            title: None,
            author: None,
            subject: None,
            keywords: None,
            creator: None,
            output: String::new(),
            if_exists: "fail".into(),
        }
    }
}

pub fn action() -> Action<MetadataConfig> {
    Action::new("pdf.metadata", "PDF metadata", "Sets title, author, subject, keywords and creator of a PDF", run)
        .category(category::FILES)
        .example("type: pdf.metadata\nwith:\n  path: out/invoice.pdf\n  title: Invoice RE-2026-0815\n  author: Müller & Söhne GmbH\n  output: out/invoice.pdf\n  ifExists: replace\n")
        .reference(
            Reference::new()
                .output(OutputField::new("output.path", "string", "Path of the new file as given in output"))
                .output(OutputField::new("output.pageCount", "integer", "Number of pages of the new file"))
                .errors("Fails when the file does not exist, is not a PDF, is damaged, needs a password that is missing or wrong, or exceeds a limit, and with ifExists: fail (the default) when output exists. Nothing is written then.")
                .limit("Files up to 200 MB, checked like in pdf.info; the rest of the file is kept, an encrypted file stays encrypted with the same passwords.")
                .limit("The time of the change (ModDate) is set to now. XMP metadata are changed only if the file has them; the properties use the usual prefixes dc, pdf and xmp. For PDF/A the log warns when the XMP metadata cannot be changed."),
        )
}

/// The fields of the document information with their XMP property.
const FIELDS: [(&str, Xmp); 5] = [
    ("Title", Xmp::Alt("dc:title")),
    ("Author", Xmp::Seq("dc:creator")),
    ("Subject", Xmp::Alt("dc:description")),
    ("Keywords", Xmp::Simple("pdf:Keywords")),
    ("Creator", Xmp::Simple("xmp:CreatorTool")),
];

#[derive(Clone, Copy, Debug)]
pub enum Xmp {
    Simple(&'static str),
    Alt(&'static str),
    Seq(&'static str),
}

impl Xmp {
    fn name(self) -> &'static str {
        match self {
            Xmp::Simple(n) | Xmp::Alt(n) | Xmp::Seq(n) => n,
        }
    }

    fn element(self, value: &str) -> String {
        let v = escape(value);
        match self {
            Xmp::Simple(n) => format!("<{n}>{v}</{n}>"),
            Xmp::Alt(n) => format!("<{n}><rdf:Alt><rdf:li xml:lang=\"x-default\">{v}</rdf:li></rdf:Alt></{n}>"),
            Xmp::Seq(n) => format!("<{n}><rdf:Seq><rdf:li>{v}</rdf:li></rdf:Seq></{n}>"),
        }
    }
}

fn run(call: &Call, c: MetadataConfig) -> Result<WrittenOutput, Error> {
    let values = values([c.title, c.author, c.subject, c.keywords, c.creator]);
    let (written, problem) = rewrite(call, (&c.path, &c.password, &c.output, &c.if_exists), move |doc, _| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        set(doc, &values, now)
    })?;
    if let Some(p) = problem {
        call.log.warn(format_args!("{}: {p}", c.path));
    }
    Ok(written)
}

/// The values of pdf.metadata for title, author, subject, keywords and creator, in this order.
pub fn values(v: [Option<String>; 5]) -> Vec<(&'static str, Xmp, Option<String>)> {
    FIELDS
        .iter()
        .zip(v)
        .map(|((key, xmp), v)| (*key, *xmp, v.map(|s| s.trim().to_string())))
        .collect()
}

/// Sets the values in the information and the XMP metadata; an encrypted document is encrypted
/// again the same way. Returns a warning for PDF/A.
pub fn set(doc: &mut Document, values: &[(&str, Xmp, Option<String>)], now: u64) -> Result<Option<String>, String> {
    let state = doc.encryption_state.clone();
    set_info(doc, values, now);
    let problem = set_xmp(doc, values, now);
    if let Some(state) = state {
        doc.encrypt(&state)
            .map_err(|_| "cannot encrypt the file again".to_string())?;
    }
    Ok(problem)
}

/// Sets the values in the document information (a new one if missing) and ModDate.
fn set_info(doc: &mut Document, values: &[(&str, Xmp, Option<String>)], now: u64) {
    let existing = doc.trailer.get(b"Info").and_then(Object::as_reference).ok();
    let mut info = match existing.and_then(|id| doc.get_dictionary(id).ok()) {
        Some(d) => d.clone(),
        None => doc
            .trailer
            .get(b"Info")
            .and_then(Object::as_dict)
            .cloned()
            .unwrap_or_default(),
    };
    for (key, _, value) in values {
        match value {
            None => {}
            Some(v) if v.is_empty() => {
                info.remove(key.as_bytes());
            }
            Some(v) => info.set(*key, lopdf::text_string(v)),
        }
    }
    info.set("ModDate", Object::string_literal(pdf_date(now)));
    match existing.filter(|id| doc.objects.contains_key(id)) {
        Some(id) => {
            doc.objects.insert(id, Object::Dictionary(info));
        }
        None => {
            let id = doc.add_object(info);
            doc.trailer.set("Info", id);
        }
    }
}

/// Changes the XMP metadata of the catalog the same way; what went wrong if the file is
/// PDF/A and they could not be changed.
fn set_xmp(doc: &mut Document, values: &[(&str, Xmp, Option<String>)], now: u64) -> Option<String> {
    let pdfa = crate::info::is_pdfa(doc);
    let id = doc
        .catalog()
        .ok()
        .and_then(|c| c.get(b"Metadata").ok())
        .and_then(|m| m.as_reference().ok())?;
    let Some(Object::Stream(stream)) = doc.objects.get(&id) else {
        return pdfa.then(|| "the XMP metadata cannot be read; the file may no longer be PDF/A".into());
    };
    let xml = stream
        .decompressed_content_with_limit(MAX_STREAM)
        .ok()
        .and_then(|x| String::from_utf8(x).ok());
    let Some(xml) = xml.and_then(|x| change_xmp(&x, values, now)) else {
        return pdfa.then(|| "the XMP metadata cannot be changed; the file may no longer be PDF/A".into());
    };
    let mut dict: Dictionary = stream.dict.clone();
    dict.remove(b"DecodeParms");
    dict.remove(b"Filter");
    // uncompressed, as PDF/A-1 requires for metadata
    doc.objects
        .insert(id, Object::Stream(Stream::new(dict, xml.into_bytes())));
    None
}

/// The XMP with the properties of `values` replaced (or removed for empty values) and the
/// times of the change set; None if it has no rdf:RDF.
fn change_xmp(xml: &str, values: &[(&str, Xmp, Option<String>)], now: u64) -> Option<String> {
    let end = xml.rfind("</rdf:RDF>")?;
    let date = xmp_date(now);
    let mut changed: Vec<(&str, String)> = values
        .iter()
        .filter_map(|(_, xmp, v)| {
            v.as_ref()
                .map(|v| (xmp.name(), if v.is_empty() { String::new() } else { xmp.element(v) }))
        })
        .collect();
    changed.push(("xmp:ModifyDate", Xmp::Simple("xmp:ModifyDate").element(&date)));
    changed.push(("xmp:MetadataDate", Xmp::Simple("xmp:MetadataDate").element(&date)));
    let mut head = xml[..end].to_string();
    for (name, _) in &changed {
        head = remove_property(&head, name);
    }
    let body: String = changed.iter().map(|(_, e)| e.as_str()).collect();
    Some(format!(
        "{head}<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">{body}</rdf:Description>\n{}",
        &xml[end..]
    ))
}

/// Removes a property as element (<name …>…</name> or <name/>) and as attribute (name="…").
fn remove_property(xml: &str, name: &str) -> String {
    let mut s = xml.to_string();
    let open = format!("<{name}");
    let mut from = 0;
    while let Some(i) = s[from..].find(&open).map(|i| i + from) {
        let after = &s[i + open.len()..];
        // <dc:titleX is another name
        if !after.starts_with(['>', ' ', '/', '\t', '\r', '\n']) {
            from = i + open.len();
            continue;
        }
        let close = format!("</{name}>");
        let end = match (after.find('>'), after.find(&close)) {
            (Some(gt), _) if after[..gt].ends_with('/') => i + open.len() + gt + 1,
            (_, Some(c)) => i + open.len() + c + close.len(),
            _ => break,
        };
        s.replace_range(i..end, "");
        from = i;
    }
    for quote in ['"', '\''] {
        let attr = format!(" {name}={quote}");
        while let Some(i) = s.find(&attr) {
            let rest = &s[i + attr.len()..];
            let Some(j) = rest.find(quote) else { break };
            s.replace_range(i..i + attr.len() + j + 1, "");
        }
    }
    s
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Date and time (UTC) of seconds since 1970.
fn civil(secs: u64) -> (i64, u32, u32, u64, u64, u64) {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    // Howard Hinnant's days_from_civil, inverted
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, rest / 3600, rest % 3600 / 60, rest % 60)
}

fn pdf_date(secs: u64) -> String {
    let (y, mo, d, h, mi, s) = civil(secs);
    format!("D:{y:04}{mo:02}{d:02}{h:02}{mi:02}{s:02}Z")
}

fn xmp_date(secs: u64) -> String {
    let (y, mo, d, h, mi, s) = civil(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(pdf_date(0), "D:19700101000000Z");
        assert_eq!(xmp_date(1_798_208_705), "2026-12-25T14:25:05Z");
        assert_eq!(xmp_date(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn xmp() {
        let xml = r#"<x:xmpmeta><rdf:RDF><rdf:Description rdf:about="" xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/" pdf:Keywords="old"><pdfaid:part>3</pdfaid:part></rdf:Description><rdf:Description><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Alt</rdf:li></rdf:Alt></dc:title><dc:titles>x</dc:titles><dc:creator/><xmp:ModifyDate>2013-12-23T23:15:00Z</xmp:ModifyDate></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let values = [
            ("Title", Xmp::Alt("dc:title"), Some("Neu <&> \"x\"".to_string())),
            ("Author", Xmp::Seq("dc:creator"), Some(String::new())),
            ("Keywords", Xmp::Simple("pdf:Keywords"), Some("a, b".to_string())),
            ("Subject", Xmp::Alt("dc:description"), None),
        ];
        let out = change_xmp(xml, &values, 0).unwrap();
        assert!(
            out.contains("<pdfaid:part>3</pdfaid:part>") && out.contains("<dc:titles>x</dc:titles>"),
            "{out}"
        );
        assert!(
            !out.contains("Alt</rdf:li>") && !out.contains("old") && !out.contains("2013"),
            "{out}"
        );
        assert!(!out.contains("<dc:creator"), "an empty value removes it: {out}");
        assert!(
            out.contains("<rdf:li xml:lang=\"x-default\">Neu &lt;&amp;&gt; &quot;x&quot;</rdf:li>"),
            "{out}"
        );
        assert!(
            out.contains("<pdf:Keywords>a, b</pdf:Keywords><xmp:ModifyDate>1970-01-01T00:00:00Z</xmp:ModifyDate>"),
            "{out}"
        );
        assert!(out.ends_with("</rdf:Description>\n</rdf:RDF></x:xmpmeta>"), "{out}");
        assert!(change_xmp("<x/>", &values, 0).is_none());
    }
}
