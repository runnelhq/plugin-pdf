//! pdf.merge: pages of several PDFs, or ranges of them, in one new file.

use std::path::Path;

use runnel_plugin::{Action, Call, Config, Error, OutputField, Reference, category};
use serde::{Deserialize, Serialize};

use crate::assemble::{self, Pick};
use crate::limits::{self, MAX_FILE, size};
use crate::output;
use crate::pages::Pages;

/// Most files of one merge.
const MAX_FILES: usize = 1000;
/// Most bytes of all files of one merge together.
const MAX_TOTAL: u64 = 2 * MAX_FILE;

#[derive(Debug, Clone, Default, Deserialize, Config)]
#[serde(default)]
pub struct MergeFile {
    /// PDF file, relative to the project folder or absolute
    #[runnel(path, required, example = "in/cover.pdf")]
    pub path: String,
    /// Pages of this file in the order given, e.g. 1-3,7 or 2-; empty: all
    #[runnel(example = "1-3")]
    pub pages: String,
    /// Password to open the file; empty for files without one
    #[runnel(format = "runnel-secret")]
    pub password: String,
}

#[derive(Debug, Clone, Deserialize, Config)]
#[serde(default, rename_all = "camelCase")]
pub struct MergeConfig {
    /// The files to merge, in order
    #[runnel(required)]
    pub files: Vec<MergeFile>,
    /// The new PDF file, relative to the project folder or absolute; its folder is created if missing
    #[runnel(path, required, example = "out/merged.pdf")]
    pub output: String,
    /// If output exists: replace it, or fail before anything is written
    #[runnel(values = "replace|fail", default = "fail")]
    pub if_exists: String,
    /// Bookmarks of the new file: one per file with its name, or none
    #[runnel(values = "files|none", default = "files")]
    pub bookmarks: String,
}

impl Default for MergeConfig {
    fn default() -> Self {
        MergeConfig {
            files: Vec::new(),
            output: String::new(),
            if_exists: "fail".into(),
            bookmarks: "files".into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WrittenOutput {
    pub path: String,
    pub page_count: usize,
}

/// Limits and what is taken over, the same for pdf.merge, pdf.split and pdf.pages.
pub fn editing_limits(r: Reference) -> Reference {
    r.limit("Files up to 200 MB, checked like in pdf.info; the result has at most 10,000 pages and 2,000,000 objects.")
        .limit("Taken over: the pages with their content, links and annotations, form fields with a widget on a page taken, and the document information of the first file. Not taken over: bookmarks, named destinations, JavaScript of the document, XFA data and the structure of tagged PDFs; links to pages left out go nowhere.")
        .limit("The new file is not encrypted, also when a file needed a password; it is written through a temporary file in the same folder.")
}

pub fn action() -> Action<MergeConfig> {
    let out = |path: &str, typ: &str, doc: &str| OutputField::new(path, typ, doc);
    Action::new("pdf.merge", "Merge PDFs", "Merges PDF files, or pages of them, into one new PDF", run)
        .category(category::FILES)
        .example("type: pdf.merge\nwith:\n  files:\n    - path: in/cover.pdf\n    - path: in/report.pdf\n      pages: 2-\n  output: out/report.pdf\n")
        .reference(editing_limits(
            Reference::new()
                .output(out("output.path", "string", "Path of the new file as given in output"))
                .output(out("output.pageCount", "integer", "Number of pages of the new file"))
                .errors("Fails when files is empty, a file does not exist, is not a PDF, is damaged, needs a password that is missing or wrong, or exceeds a limit, when pages names a page a file does not have, and with ifExists: fail (the default) when output exists. Nothing is written then.")
                .limit("At most 1,000 files and 400 MB together. Form fields of a later file whose name is already used get the number of the file, e.g. customer_2; the log names them."),
        ))
}

fn run(call: &Call, c: MergeConfig) -> Result<WrittenOutput, Error> {
    output::check_if_exists(&c.if_exists)?;
    if !matches!(c.bookmarks.as_str(), "files" | "none") {
        return Err(format!("bookmarks must be files or none, not {:?}", c.bookmarks).into());
    }
    if c.files.is_empty() {
        return Err("files is empty; name at least one PDF file".into());
    }
    if c.files.len() > MAX_FILES {
        return Err(format!("files has {} entries, at most {MAX_FILES}", c.files.len()).into());
    }
    let target = limits::resolve(&call.project_dir, &c.output)?;
    output::check_target(&target, &c.output, &c.if_exists)?;
    let mut inputs = Vec::new();
    let mut total = 0;
    for (i, f) in c.files.iter().enumerate() {
        let selection = Pages::parse(&f.pages).map_err(|e| format!("files[{i}]: {e}"))?;
        let path = limits::resolve(&call.project_dir, &f.path).map_err(|e| format!("files[{i}]: {e}"))?;
        total += std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if total > MAX_TOTAL {
            return Err(format!("the files are larger than {} together", size(MAX_TOTAL)).into());
        }
        inputs.push((path, f.path.clone(), f.password.clone(), selection));
    }
    let cancel = call.cancel().clone();
    let bookmarks = c.bookmarks == "files";
    let (data, pages, renamed) = limits::with_stack(move || {
        let mut docs = Vec::new();
        let mut picks = Vec::new();
        let mut marks = Vec::new();
        for (s, (path, name, password, selection)) in inputs.iter().enumerate() {
            let doc = assemble::open_file(path, name, password, &cancel)?;
            let list = selection
                .list(doc.get_pages().len())
                .map_err(|e| format!("{name}: {e}"))?;
            if bookmarks && !list.is_empty() {
                marks.push((picks.len(), title(name)));
            }
            picks.extend(list.into_iter().map(|page| Pick {
                source: s,
                page,
                rotate: 0,
            }));
            docs.push((name.clone(), doc));
        }
        let mut done = assemble::assemble(docs, &picks, &marks)?;
        Ok((assemble::save(&mut done.doc)?, picks.len(), done.renamed))
    })?;
    if !renamed.is_empty() {
        call.log.warn(format_args!(
            "form fields renamed because the name was used: {}",
            renamed.join(", ")
        ));
    }
    output::write(&target, &c.output, &data)?;
    Ok(WrittenOutput {
        path: c.output,
        page_count: pages,
    })
}

/// The name of a file without folder and extension, for its bookmark.
fn title(path: &str) -> String {
    let last = path.rsplit(['/', '\\']).next().unwrap_or(path);
    Path::new(last)
        .file_stem()
        .map_or_else(|| last.to_string(), |s| s.to_string_lossy().into_owned())
}
