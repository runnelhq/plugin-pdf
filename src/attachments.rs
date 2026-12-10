//! pdf.attachments: lists the embedded files of a PDF (of the document and attached to pages)
//! and writes them to a folder. Names come from the file and are cleaned before writing.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use lopdf::{Dictionary, Document, Object, ObjectId};
use runnel_plugin::{Action, Call, Cancel, Config, Error, OutputField, Reference, category};
use serde::{Deserialize, Serialize};

use crate::guard;
use crate::info::{dict_at, pdf_date, refs};
use crate::limits::{self, MAX_STREAM};

#[derive(Debug, Clone, Deserialize, Config)]
#[serde(default, rename_all = "camelCase")]
pub struct AttachmentsConfig {
    /// PDF file, relative to the project folder or absolute
    #[runnel(required, example = "in/invoice.pdf")]
    pub path: String,
    /// Password to open the file; empty for files without one
    #[runnel(format = "runnel-secret")]
    pub password: String,
    /// Only attachments whose name matches, regardless of case, e.g. *.xml; empty: all
    #[runnel(example = "*.xml")]
    pub pattern: String,
    /// Folder to write the attachments to, relative to the project folder or absolute; it is created if missing. Empty: only list them
    #[runnel(example = "out/attachments")]
    pub folder: String,
    /// If a file exists in the folder: replace it, skip it (path is null), or fail before anything is written
    #[runnel(values = "replace|skip|fail", default = "fail")]
    pub if_exists: String,
}

impl Default for AttachmentsConfig {
    fn default() -> Self {
        AttachmentsConfig {
            path: String::new(),
            password: String::new(),
            pattern: String::new(),
            folder: String::new(),
            if_exists: "fail".into(),
        }
    }
}

/// One embedded file as pdf.attachments returns it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub name: String,
    pub description: Option<String>,
    pub mime_type: Option<String>,
    pub size: usize,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub relationship: Option<String>,
    pub associated: bool,
    pub page: Option<usize>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct AttachmentsOutput {
    pub attachments: Vec<Attachment>,
}

pub fn action() -> Action<AttachmentsConfig> {
    let out = |path: &str, typ: &str, doc: &str| OutputField::new(path, typ, doc);
    Action::new(
        "pdf.attachments",
        "PDF attachments",
        "Lists the files embedded in a PDF and writes them to a folder",
        run,
    )
    .category(category::FILES)
    .example("type: pdf.attachments\nwith:\n  path: in/invoice.pdf\n  pattern: \"*.xml\"\n  folder: out/xml\n")
    .reference(
        Reference::new()
            .output(out("output.attachments", "list", "The embedded files that match pattern, in the order of the file"))
            .output(out("output.attachments[].name", "string", "Name of the file as the PDF gives it"))
            .output(out("output.attachments[].description", "string", "Description, null if not set"))
            .output(out("output.attachments[].mimeType", "string", "Type of the content, e.g. text/xml; null if not set"))
            .output(out("output.attachments[].size", "integer", "Size in bytes"))
            .output(out("output.attachments[].created", "datetime", "Time of creation, null if not set"))
            .output(out("output.attachments[].modified", "datetime", "Time of the last change, null if not set"))
            .output(out("output.attachments[].relationship", "string", "Relationship to the document (AFRelationship), e.g. Alternative, Data or Source; null if not set"))
            .output(out("output.attachments[].associated", "boolean", "Whether the document lists the file as associated (AF), as e-invoices do"))
            .output(out("output.attachments[].page", "integer", "Page of an attachment annotation, null for files of the document"))
            .output(out("output.attachments[].path", "string", "Path of the written file; null without folder or when skipped"))
            .errors("Fails when the file does not exist, is not a PDF, is damaged, needs a password that is missing or wrong, or exceeds a limit; with ifExists: fail (the default) when a file exists in the folder, checked before anything is written. No attachments is no error.")
            .limit("Files up to 200 MB; an attachment unpacks to at most 64 MB, all streams together to at most 512 MB.")
            .limit("Names are cleaned for writing: only the last part of a path, characters not allowed on Windows and control characters as _, reserved names like CON with _ in front, at most 200 characters; the same name twice gets (2), (3) and so on.")
            .limit("Attachments of attachments (a PDF inside the PDF) are not unpacked."),
    )
}

/// An embedded file found in the document, with the object of its file specification.
struct Found {
    spec: Option<ObjectId>,
    dict: Dictionary,
    key: Option<String>,
    page: Option<usize>,
}

/// The file specifications of the document (name tree EmbeddedFiles) and of attachment
/// annotations on the pages, each once.
fn find(doc: &Document) -> Vec<Found> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let catalog = doc.catalog().ok();
    if let Some(tree) = catalog
        .and_then(|c| dict_at(doc, c, b"Names"))
        .and_then(|n| dict_at(doc, n, b"EmbeddedFiles"))
    {
        for (key, value) in name_tree(doc, tree) {
            push(doc, &mut found, &mut seen, &value, Some(key), None);
        }
    }
    for (n, page) in doc.get_pages() {
        let Ok(page) = doc.get_dictionary(page) else { continue };
        let annots = page
            .get(b"Annots")
            .and_then(|a| doc.dereference(a))
            .and_then(|(_, a)| a.as_array());
        for a in annots.map(|a| a.as_slice()).unwrap_or_default() {
            let Some(annot) = doc.dereference(a).ok().and_then(|(_, a)| a.as_dict().ok()) else {
                continue;
            };
            if annot.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"FileAttachment".as_slice()) {
                if let Ok(fs) = annot.get(b"FS") {
                    push(doc, &mut found, &mut seen, fs, None, Some(n as usize));
                }
            }
        }
    }
    found
}

fn push(
    doc: &Document,
    found: &mut Vec<Found>,
    seen: &mut HashSet<ObjectId>,
    spec: &Object,
    key: Option<String>,
    page: Option<usize>,
) {
    let Ok((id, o)) = doc.dereference(spec) else { return };
    let Ok(dict) = o.as_dict() else { return };
    if id.is_some_and(|id| !seen.insert(id)) || !dict.has(b"EF") {
        return;
    }
    found.push(Found {
        spec: id,
        dict: dict.clone(),
        key,
        page,
    });
}

/// The entries of a name tree (key and value), at most 32 levels deep, each node once.
fn name_tree(doc: &Document, root: &Dictionary) -> Vec<(String, Object)> {
    let mut out = Vec::new();
    let mut stack = vec![(root.clone(), 0u32)];
    let mut seen = HashSet::new();
    while let Some((node, depth)) = stack.pop() {
        if let Ok(names) = node.get(b"Names").and_then(Object::as_array) {
            for pair in names.chunks(2) {
                if let [k, v] = pair {
                    out.push((lopdf::decode_text_string(k).unwrap_or_default(), v.clone()));
                }
            }
        }
        if depth >= 32 {
            continue;
        }
        // Kids in reverse so that the stack visits them in order.
        for kid in refs(node.get(b"Kids").ok()).into_iter().rev() {
            if seen.insert(kid) {
                if let Ok(d) = doc.get_dictionary(kid) {
                    stack.push((d.clone(), depth + 1));
                }
            }
        }
    }
    out
}

/// Number of embedded files, as pdf.attachments lists them (for pdf.info).
pub fn count(doc: &Document) -> usize {
    find(doc).len()
}

/// The name, description and content of a file specification.
fn read(doc: &Document, f: &Found, associated: &HashSet<ObjectId>) -> Result<(Attachment, Vec<u8>), String> {
    let text = |key: &[u8]| {
        f.dict
            .get(key)
            .and_then(|o| doc.dereference(o))
            .ok()
            .and_then(|(_, o)| lopdf::decode_text_string(o).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let name = text(b"UF")
        .or_else(|| text(b"F"))
        .or_else(|| f.key.clone().filter(|k| !k.trim().is_empty()))
        .unwrap_or_else(|| "attachment".into());
    let ef = dict_at(doc, &f.dict, b"EF").ok_or("an attachment has no content")?;
    let stream = ef
        .get(b"UF")
        .or_else(|_| ef.get(b"F"))
        .and_then(|o| doc.dereference(o))
        .and_then(|(_, o)| o.as_stream())
        .map_err(|_| format!("the attachment {name} has no content"))?;
    let data = if stream.dict.has(b"Filter") {
        stream
            .decompressed_content_with_limit(MAX_STREAM)
            .map_err(|_| format!("the attachment {name} cannot be unpacked"))?
    } else {
        stream.content.clone()
    };
    let params = dict_at(doc, &stream.dict, b"Params");
    let date = |key: &[u8]| {
        params
            .and_then(|p| p.get(key).ok())
            .and_then(|o| lopdf::decode_text_string(o).ok())
            .and_then(|d| pdf_date(&d))
    };
    let name_of = |d: &Dictionary, key: &[u8]| {
        d.get(key)
            .and_then(Object::as_name)
            .ok()
            .map(|n| String::from_utf8_lossy(n).into_owned())
    };
    let a = Attachment {
        description: text(b"Desc"),
        mime_type: name_of(&stream.dict, b"Subtype"),
        size: data.len(),
        created: date(b"CreationDate"),
        modified: date(b"ModDate"),
        relationship: name_of(&f.dict, b"AFRelationship"),
        associated: f.spec.is_some_and(|id| associated.contains(&id)),
        page: f.page,
        path: None,
        name,
    };
    Ok((a, data))
}

/// The file specifications the document lists as associated files (/AF of the catalog).
fn associated(doc: &Document) -> HashSet<ObjectId> {
    let af = doc
        .catalog()
        .ok()
        .and_then(|c| c.get(b"AF").ok())
        .and_then(|a| doc.dereference(a).ok())
        .and_then(|(_, a)| a.as_array().ok().cloned());
    refs(af.map(Object::Array).as_ref()).into_iter().collect()
}

/// Whether a name matches a pattern with * and ?, regardless of case; empty matches all.
pub fn matches(pattern: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        // iterative with backtracking to the last *
        let (mut pi, mut ni, mut star, mut mark) = (0, 0, None, 0);
        while ni < n.len() {
            if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
                pi += 1;
                ni += 1;
            } else if pi < p.len() && p[pi] == '*' {
                star = Some(pi);
                pi += 1;
                mark = ni;
            } else if let Some(s) = star {
                pi = s + 1;
                mark += 1;
                ni = mark;
            } else {
                return false;
            }
        }
        p[pi..].iter().all(|c| *c == '*')
    }
    let lower = |s: &str| s.to_lowercase().chars().collect::<Vec<_>>();
    pattern.trim().is_empty() || go(&lower(pattern.trim()), &lower(name))
}

/// A name that is safe as a file name on Windows and Linux.
pub fn clean_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut s: String = last
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    s = s.trim().trim_end_matches(['.', ' ']).to_string();
    if s.chars().count() > 200 {
        s = s
            .chars()
            .take(200)
            .collect::<String>()
            .trim_end_matches(['.', ' '])
            .to_string();
    }
    if s.is_empty() || s == "." || s == ".." {
        return "attachment".into();
    }
    let stem = s.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.chars().count() == 4
            && matches!(stem.chars().nth(3), Some('0'..='9' | '¹' | '²' | '³')));
    if reserved { format!("_{s}") } else { s }
}

/// Names for writing: cleaned, and unique regardless of case (Windows) with (2), (3) ….
fn unique_names(names: &[String]) -> Vec<String> {
    let mut used = HashSet::new();
    names
        .iter()
        .map(|n| {
            let clean = clean_name(n);
            let (stem, ext) = match clean.rfind('.') {
                Some(i) if i > 0 => (&clean[..i], &clean[i..]),
                _ => (clean.as_str(), ""),
            };
            let mut candidate = clean.clone();
            let mut i = 2;
            while !used.insert(candidate.to_lowercase()) {
                candidate = format!("{stem} ({i}){ext}");
                i += 1;
            }
            candidate
        })
        .collect()
}

/// The embedded files of a PDF whose name matches pattern, with their content.
pub fn list(
    data: &[u8],
    password: &str,
    name: &str,
    pattern: &str,
    cancel: &Cancel,
) -> Result<Vec<(Attachment, Vec<u8>)>, String> {
    let checked = guard::open(data, password, name, cancel)?;
    let doc = &checked.doc;
    let associated = associated(doc);
    let mut out = Vec::new();
    for f in find(doc) {
        let (a, content) = read(doc, &f, &associated)?;
        if matches(pattern, &a.name) {
            out.push((a, content));
        }
    }
    Ok(out)
}

fn run(call: &Call, c: AttachmentsConfig) -> Result<AttachmentsOutput, Error> {
    if !matches!(c.if_exists.as_str(), "replace" | "skip" | "fail") {
        return Err(format!("ifExists must be replace, skip or fail, not {:?}", c.if_exists).into());
    }
    let path = limits::resolve(&call.project_dir, &c.path)?;
    let folder = (!c.folder.trim().is_empty())
        .then(|| limits::resolve(&call.project_dir, &c.folder))
        .transpose()?;
    let cancel = call.cancel().clone();
    let (name, password, pattern) = (c.path.clone(), c.password.clone(), c.pattern.clone());
    let mut found = limits::with_stack(move || {
        let data = limits::read(&path, &name)?;
        list(&data, &password, &name, &pattern, &cancel)
    })?;
    if let Some(folder) = folder {
        write(&mut found, &folder, &c.folder, &c.if_exists)?;
    }
    Ok(AttachmentsOutput {
        attachments: found.into_iter().map(|(a, _)| a).collect(),
    })
}

/// Writes the attachments into folder; ifExists is checked for all before the first write.
fn write(found: &mut [(Attachment, Vec<u8>)], folder: &Path, shown: &str, if_exists: &str) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("cannot create the folder {shown}: {}", io_reason(&e)))?;
    let names = unique_names(&found.iter().map(|(a, _)| a.name.clone()).collect::<Vec<_>>());
    let targets: Vec<PathBuf> = names.iter().map(|n| folder.join(n)).collect();
    for (t, n) in targets.iter().zip(&names) {
        if t.is_dir() {
            return Err(format!("{n} is a folder in {shown}"));
        }
        if if_exists == "fail" && t.exists() {
            return Err(format!("{n} exists in {shown}; set ifExists to replace or skip"));
        }
    }
    for (((a, data), t), n) in found.iter_mut().zip(&targets).zip(&names) {
        if if_exists == "skip" && t.exists() {
            continue;
        }
        let tmp = folder.join(format!(".{n}.{}.tmp", std::process::id()));
        std::fs::write(&tmp, data)
            .and_then(|()| std::fs::rename(&tmp, t))
            .map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                format!("cannot write {n} to {shown}: {}", io_reason(&e))
            })?;
        a.path = Some(shown_path(shown, n));
    }
    Ok(())
}

/// The path of a written file as the workflow gave the folder; on Windows with \ only, like
/// the paths of Runnel.
fn shown_path(folder: &str, name: &str) -> String {
    let p = Path::new(folder).join(name).to_string_lossy().into_owned();
    if cfg!(windows) { p.replace('/', "\\") } else { p }
}

fn io_reason(e: &std::io::Error) -> &'static str {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => "access denied",
        std::io::ErrorKind::NotFound => "not found",
        std::io::ErrorKind::StorageFull => "the disk is full",
        _ => "an error of the file system",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        for (p, n, want) in [
            ("", "a.xml", true),
            ("*.xml", "factur-x.XML", true),
            ("*.xml", "a.csv", false),
            ("factur-x.xml", "Factur-X.xml", true),
            ("?.csv", "a.csv", true),
            ("?.csv", "ab.csv", false),
            ("*x*", "Lieferschein Müller.csv", false),
            ("*MÜLLER*", "Lieferschein Müller.csv", true),
            ("a*b*c", "aXbYbc", true),
        ] {
            assert_eq!(matches(p, n), want, "{p} {n}");
        }
    }

    #[test]
    fn clean_names() {
        for (n, want) in [
            ("factur-x.xml", "factur-x.xml"),
            ("../../etc/passwd", "passwd"),
            (r"C:\Windows\system32\evil.dll", "evil.dll"),
            ("a<b>c:d\"e|f?g*h.txt", "a_b_c_d_e_f_g_h.txt"),
            ("tab\tand\u{0}null", "tab_and_null"),
            ("..", "attachment"),
            ("dir/", "attachment"),
            ("name. . ", "name"),
            ("CON", "_CON"),
            ("con.txt", "_con.txt"),
            ("COM1.xml", "_COM1.xml"),
            ("LPT²", "_LPT²"),
            ("COM10.txt", "COM10.txt"),
            ("CONTRACT.pdf", "CONTRACT.pdf"),
            ("Lieferschein Müller.csv", "Lieferschein Müller.csv"),
        ] {
            assert_eq!(clean_name(n), want, "{n:?}");
        }
        assert_eq!(clean_name(&"a".repeat(300)).len(), 200);
    }

    #[test]
    fn names_once() {
        let names = ["a.xml", "A.xml", "a.xml", "../a.xml", "b"].map(String::from);
        assert_eq!(
            unique_names(&names),
            ["a.xml", "A (2).xml", "a (3).xml", "a (4).xml", "b"]
        );
    }
}
