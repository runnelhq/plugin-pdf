//! Opening a PDF from outside: lopdf loads it with limits (decompressed streams, nesting of
//! objects), the check below limits the content streams, and the document written anew by
//! lopdf is what other libraries such as hayro read (README, Befund P13-0). Without it, a
//! crafted file can overflow the stack of hayro or let it decompress gigabytes.

use std::collections::BTreeSet;

use lopdf::content::Content;
use lopdf::{DecompressError, Document, Error as PdfError, LoadOptions, Object, ObjectId};
use runnel_plugin::Cancel;

use crate::limits::{MAX_OBJECTS, MAX_OPERATORS, MAX_PAGES, MAX_SAVE_DEPTH, MAX_STREAM, MAX_STREAMS_TOTAL, size};

/// A document that passed the check.
pub struct Checked {
    pub doc: Document,
    /// Whether the file is encrypted (also when it opens without a password).
    pub encrypted: bool,
}

impl Checked {
    /// The document written anew, decrypted, for libraries without limits of their own.
    pub fn clean_bytes(&mut self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        self.doc
            .save_to(&mut out)
            .map_err(|e| format!("cannot prepare the PDF: {e}"))?;
        Ok(out)
    }
}

/// Opens and checks a PDF; `password` may be empty. Messages name the file as `name`.
pub fn open(data: &[u8], password: &str, name: &str, cancel: &Cancel) -> Result<Checked, String> {
    if !data[..data.len().min(1024)].windows(5).any(|w| w == b"%PDF-") {
        return Err(format!("{name} is not a PDF"));
    }
    let options = LoadOptions {
        password: (!password.is_empty()).then(|| password.to_string()),
        max_decompressed_size: Some(MAX_STREAM),
        ..LoadOptions::default()
    };
    let doc = Document::load_mem_with_options(data, options).map_err(|e| match e {
        PdfError::InvalidPassword => format!("wrong password for {name}"),
        e => format!("cannot read {name}: {}", pdf_error(&e)),
    })?;
    if doc.is_encrypted() {
        return Err(format!("{name} is protected by a password; set password"));
    }
    let encrypted = doc.was_encrypted();
    if doc.objects.len() > MAX_OBJECTS {
        return Err(format!("{name} has more than {MAX_OBJECTS} objects"));
    }
    let pages = doc.get_pages();
    if pages.len() > MAX_PAGES {
        return Err(format!("{name} has {} pages, at most {MAX_PAGES}", pages.len()));
    }
    check_streams(&doc, name, cancel)?;
    Ok(Checked { doc, encrypted })
}

/// Decompresses every stream but images within the limits, and checks the content streams:
/// those of the pages, forms, tiling patterns and glyphs of Type 3 fonts.
fn check_streams(doc: &Document, name: &str, cancel: &Cancel) -> Result<(), String> {
    let mut contents: BTreeSet<ObjectId> = doc
        .get_pages()
        .values()
        .flat_map(|p| doc.get_page_contents(*p))
        .collect();
    for (id, obj) in &doc.objects {
        let Object::Stream(s) = obj else {
            if let Ok(procs) = obj
                .as_dict()
                .and_then(|d| d.get(b"CharProcs"))
                .and_then(|c| doc.dereference(c))
            {
                if let Ok(procs) = procs.1.as_dict() {
                    contents.extend(procs.iter().filter_map(|(_, v)| v.as_reference().ok()));
                }
            }
            continue;
        };
        let sub = s.dict.get(b"Subtype").and_then(|x| x.as_name()).ok();
        if sub == Some(b"Form".as_slice()) || s.dict.get(b"PatternType").and_then(|x| x.as_i64()).ok() == Some(1) {
            contents.insert(*id);
        }
    }
    let mut total = 0usize;
    for (id, obj) in &doc.objects {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let Object::Stream(s) = obj else { continue };
        if s.dict.get(b"Subtype").and_then(|x| x.as_name()).ok() == Some(b"Image".as_slice()) {
            continue; // decoded only to show them, never for text
        }
        let data = match s.decompressed_content_with_limit(MAX_STREAM) {
            Ok(d) => d,
            Err(PdfError::Decompress(DecompressError::MemoryLimitExceeded { .. })) => {
                return Err(format!(
                    "{name}: a stream unpacks to more than {}",
                    size(MAX_STREAM as u64)
                ));
            }
            // A filter lopdf cannot decode (e.g. for images); the content is not used for text.
            Err(_) if !contents.contains(id) => continue,
            Err(e) => return Err(format!("{name}: {}", pdf_error(&e))),
        };
        total += data.len();
        if total > MAX_STREAMS_TOTAL {
            return Err(format!(
                "{name}: the streams unpack to more than {}",
                size(MAX_STREAMS_TOTAL as u64)
            ));
        }
        if contents.contains(id) {
            check_content(&data).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    Ok(())
}

/// Limits of one content stream: it parses (nesting at most 100), has at most MAX_OPERATORS
/// operators and saves the graphics state at most MAX_SAVE_DEPTH deep.
pub fn check_content(data: &[u8]) -> Result<(), String> {
    let ops = Content::decode(data)
        .map_err(|_| "a content stream cannot be read".to_string())?
        .operations;
    if ops.len() > MAX_OPERATORS {
        return Err(format!("a content stream has more than {MAX_OPERATORS} operators"));
    }
    let mut depth = 0usize;
    for op in &ops {
        match op.operator.as_str() {
            "q" => {
                depth += 1;
                if depth > MAX_SAVE_DEPTH {
                    return Err(format!("a content stream nests q deeper than {MAX_SAVE_DEPTH}"));
                }
            }
            "Q" => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

/// An error of lopdf in words for users.
fn pdf_error(e: &PdfError) -> String {
    match e {
        PdfError::Decompress(DecompressError::MemoryLimitExceeded { .. }) => {
            format!("a stream unpacks to more than {}", size(MAX_STREAM as u64))
        }
        PdfError::Decryption(_) => "the encryption is not supported".into(),
        _ => "the file is damaged or not a valid PDF".into(),
    }
}
