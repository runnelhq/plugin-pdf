//! pdf.pages: selects, orders and turns the pages of a PDF into a new file.

use runnel_plugin::{Action, Call, Config, Error, OutputField, Reference, category};
use serde::Deserialize;

use crate::assemble::{self, Pick};
use crate::limits;
use crate::merge::{WrittenOutput, editing_limits};
use crate::output;
use crate::pages::Pages;

#[derive(Debug, Clone, Deserialize, Config)]
#[serde(default, rename_all = "camelCase")]
pub struct PagesConfig {
    /// PDF file, relative to the project folder or absolute
    #[runnel(path, required, example = "in/scan.pdf")]
    pub path: String,
    /// Password to open the file; empty for files without one
    #[runnel(format = "runnel-secret")]
    pub password: String,
    /// The pages of the new file in this order, e.g. 3,1-2 or 2-; a page may come twice. Empty: all
    #[runnel(example = "3,1-2")]
    pub pages: String,
    /// Turn the order around, after pages
    pub reverse: bool,
    /// Degrees to turn pages clockwise: 0, 90, 180 or 270 (-90 is 270)
    #[runnel(example = "90")]
    pub rotate: i64,
    /// The pages to turn, by their number in the file, e.g. 2,4; empty: all
    #[runnel(example = "2,4")]
    pub rotate_pages: String,
    /// The new PDF file, relative to the project folder or absolute; may be path to change the file itself
    #[runnel(path, required, example = "out/scan.pdf")]
    pub output: String,
    /// If output exists: replace it, or fail before anything is written
    #[runnel(values = "replace|fail", default = "fail")]
    pub if_exists: String,
}

impl Default for PagesConfig {
    fn default() -> Self {
        PagesConfig {
            path: String::new(),
            password: String::new(),
            pages: String::new(),
            reverse: false,
            rotate: 0,
            rotate_pages: String::new(),
            output: String::new(),
            if_exists: "fail".into(),
        }
    }
}

pub fn action() -> Action<PagesConfig> {
    let out = |path: &str, typ: &str, doc: &str| OutputField::new(path, typ, doc);
    Action::new("pdf.pages", "PDF pages", "Selects, orders and turns the pages of a PDF into a new file", run)
        .category(category::FILES)
        .example("type: pdf.pages\nwith:\n  path: in/scan.pdf\n  pages: 1-3\n  rotate: 90\n  rotatePages: \"2\"\n  output: out/scan.pdf\n")
        .reference(editing_limits(
            Reference::new()
                .output(out("output.path", "string", "Path of the new file as given in output"))
                .output(out("output.pageCount", "integer", "Number of pages of the new file"))
                .errors("Fails when the file does not exist, is not a PDF, is damaged, needs a password that is missing or wrong, or exceeds a limit, when pages or rotatePages names a page the file does not have, when rotate is not a multiple of 90, and with ifExists: fail (the default) when output exists. Nothing is written then."),
        ))
}

fn run(call: &Call, c: PagesConfig) -> Result<WrittenOutput, Error> {
    output::check_if_exists(&c.if_exists)?;
    if c.rotate % 90 != 0 {
        return Err(format!("rotate must be 0, 90, 180 or 270, not {}", c.rotate).into());
    }
    let selection = Pages::parse(&c.pages)?;
    let turn = Pages::parse(&c.rotate_pages).map_err(|e| e.replacen("pages:", "rotatePages:", 1))?;
    let path = limits::resolve(&call.project_dir, &c.path)?;
    let target = limits::resolve(&call.project_dir, &c.output)?;
    output::check_target(&target, &c.output, &c.if_exists)?;
    let cancel = call.cancel().clone();
    let (name, password, reverse, rotate) = (c.path.clone(), c.password.clone(), c.reverse, c.rotate);
    let (data, count) = limits::with_stack(move || {
        let doc = assemble::open_file(&path, &name, &password, &cancel)?;
        let count = doc.get_pages().len();
        let mut list = selection.list(count)?;
        // checks rotatePages against the file, also when it names pages not selected
        turn.list(count).map_err(|e| e.replacen("pages:", "rotatePages:", 1))?;
        if reverse {
            list.reverse();
        }
        let picks: Vec<Pick> = list
            .into_iter()
            .map(|page| Pick {
                source: 0,
                page,
                rotate: if turn.contains(page) { rotate } else { 0 },
            })
            .collect();
        let mut done = assemble::assemble(vec![(name, doc)], &picks, &[])?;
        Ok((assemble::save(&mut done.doc)?, picks.len()))
    })?;
    output::write(&target, &c.output, &data)?;
    Ok(WrittenOutput {
        path: c.output,
        page_count: count,
    })
}
