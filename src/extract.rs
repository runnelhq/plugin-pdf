//! pdf.text: the text of the pages, as an action (one file) and as a transform (a record per
//! page of every file named in a field of the incoming records).

use runnel_plugin::{
    Action, Call, Cancel, Config, Context, Error, Field, InitInput, InitResult, OutputField, Problem, RecordSchema,
    Reference, Row, Stream, TO_ERROR, TO_MAIN, Transform, Value, category, error_row, field_index, types,
};
use serde::{Deserialize, Serialize};

use crate::guard;
use crate::limits;
use crate::pages::{Pages, is_variable};
use crate::text;

/// Most characters of text in one answer: with the list of pages the text comes twice, and a
/// character takes at most 6 bytes in JSON, which keeps the answer below 16 MiB.
pub const MAX_CHARS: usize = 1_000_000;

const PAGES_DOC: &str = "Pages are numbers from 1 and ranges like 1-3 or 10- (to the end), separated by commas; pages beyond the end are left out.";

#[derive(Debug, Clone, Deserialize, Config)]
#[serde(default, rename_all = "camelCase")]
pub struct TextConfig {
    /// PDF file, relative to the project folder or absolute
    #[runnel(path, required, example = "in/invoice.pdf")]
    pub path: String,
    /// Password to open the file; empty for files without one
    #[runnel(format = "runnel-secret")]
    pub password: String,
    /// Pages to read, e.g. 1-3,7 or 2-; empty for all
    #[runnel(example = "1-3,7")]
    pub pages: String,
    /// Most characters of text; the rest is cut off and truncated is true (at most 1000000)
    #[runnel(default = "1000000")]
    pub max_chars: usize,
}

impl Default for TextConfig {
    fn default() -> Self {
        TextConfig {
            path: String::new(),
            password: String::new(),
            pages: String::new(),
            max_chars: MAX_CHARS,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Config)]
#[serde(default, rename_all = "camelCase")]
pub struct TextRecordsConfig {
    /// Field of the incoming records with the path of the PDF file, relative to the project folder or absolute
    #[runnel(format = "runnel-field", default = "path")]
    pub field: String,
    /// Password to open the files; empty for files without one
    #[runnel(format = "runnel-secret")]
    pub password: String,
    /// Pages to read of every file, e.g. 1 or 2-; empty for all
    #[runnel(example = "1")]
    pub pages: String,
    /// Most characters of text per page; the rest is cut off (at most 1000000)
    #[runnel(default = "1000000")]
    pub max_chars: usize,
}

impl Default for TextRecordsConfig {
    fn default() -> Self {
        TextRecordsConfig {
            field: "path".into(),
            password: String::new(),
            pages: String::new(),
            max_chars: MAX_CHARS,
        }
    }
}

/// The output of the action.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextOutput {
    pub page_count: usize,
    pub pages: Vec<PageOut>,
    pub text: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PageOut {
    pub page: usize,
    pub text: String,
}

fn limits_of(reference: Reference) -> Reference {
    reference
        .limit("Files up to 200 MB with at most 10,000 pages; streams and content are checked before reading like in pdf.info.")
        .limit("Text in lines from left to right; text in columns far apart is separated by three spaces, cells that wrap stay on several lines.")
}

pub fn action() -> Action<TextConfig> {
    let out = |path: &str, typ: &str, doc: &str| OutputField::new(path, typ, doc);
    Action::new("pdf.text", "PDF text", "Reads the text of the pages of a PDF file", run)
        .category(category::FILES)
        .example("type: pdf.text\nwith:\n  path: in/invoice.pdf\n  pages: \"1\"\n")
        .reference(limits_of(
            Reference::new()
                .output(out("output.pageCount", "integer", "Number of pages of the file"))
                .output(out("output.pages", "list", "The pages read, in order"))
                .output(out("output.pages[].page", "integer", "Number of the page, from 1"))
                .output(out("output.pages[].text", "string", "Text of the page, lines separated by a line break"))
                .output(out("output.text", "string", "Text of all pages read, separated by an empty line"))
                .output(out("output.truncated", "boolean", "Whether the text was cut off at maxChars"))
                .errors("Fails when the file does not exist, is not a PDF, is damaged, needs a password that is missing or wrong, exceeds a limit, or when pages or maxChars is invalid. A scan gives empty text, not an error.")
                .limit(PAGES_DOC)
                .limit("At most 1,000,000 characters of text (maxChars); the text is held in memory."),
        ))
}

pub fn transform() -> Transform<TextRecordsConfig> {
    Transform::new(
        "pdf.text",
        "PDF text",
        "Reads the text of the PDF files named in a field: one record per page",
        run_records,
    )
    .example("type: pdf.text\nwith:\n  field: path\n  pages: \"1\"\n")
    .record_errors()
    .parallel()
    .init(init)
    .reference(limits_of(
        Reference::new()
            .output(OutputField::new("page", "int", "Number of the page, from 1"))
            .output(OutputField::new("text", "string", "Text of the page, lines separated by a line break"))
            .records("Creates one record per page read of every incoming record, with its fields and page and text; a file without the selected pages creates none.")
            .errors("A file that cannot be read (missing, not a PDF, damaged, wrong password, beyond a limit) goes with its record to the error link; without one the pipeline stops. Fails when field is not in the input, or pages or maxChars is invalid.")
            .limit(PAGES_DOC)
            .limit("At most 1,000,000 characters per page (maxChars); the pages of one file are held in memory."),
    ))
}

/// Checks pages and maxChars; variables are checked in the run.
fn options(pages: &str, max_chars: usize) -> (Option<Pages>, Vec<Problem>) {
    let mut problems = Vec::new();
    let parsed = if is_variable(pages) {
        None
    } else {
        Pages::parse(pages)
            .map_err(|e| problems.push(Problem::error("pages", e)))
            .ok()
    };
    if !(1..=MAX_CHARS).contains(&max_chars) {
        problems.push(Problem::error(
            "maxChars",
            format!("maxChars must be between 1 and {MAX_CHARS}"),
        ));
    }
    (parsed, problems)
}

fn first_error(problems: &[Problem]) -> Result<(), String> {
    match problems.iter().find(|p| !p.warning) {
        Some(p) => Err(p.message.clone()),
        None => Ok(()),
    }
}

/// The text of the selected pages of a file, read like in pdf.info (in a thread with its own
/// stack, after guard::open); with the number of pages.
pub fn read(
    path: std::path::PathBuf,
    name: String,
    password: String,
    pages: Pages,
    cancel: Cancel,
) -> Result<(usize, Vec<(usize, text::PageText)>), String> {
    limits::with_stack(move || {
        let data = limits::read(&path, &name)?;
        let mut checked = guard::open(&data, &password, &name, &cancel)?;
        drop(data);
        text::pages(checked.clean_bytes()?, &cancel, |n| pages.contains(n))
    })
}

/// Cuts s after at most max characters; whether it did.
fn cut(s: &mut String, max: usize) -> bool {
    match s.char_indices().nth(max) {
        Some((at, _)) => {
            s.truncate(at);
            true
        }
        None => false,
    }
}

fn run(call: &Call, c: TextConfig) -> Result<TextOutput, Error> {
    let (pages, problems) = options(&c.pages, c.max_chars);
    first_error(&problems)?;
    let Some(pages) = pages else {
        return Err(format!("pages {:?} is still a variable", c.pages).into());
    };
    let path = limits::resolve(&call.project_dir, &c.path)?;
    let (page_count, read) = read(path, c.path.clone(), c.password, pages, call.cancel().clone())?;
    if read.is_empty() {
        call.log.warn(format_args!(
            "no page of {} is in pages {:?}; the file has {page_count}",
            c.path, c.pages
        ));
    }
    let mut out = TextOutput {
        page_count,
        ..TextOutput::default()
    };
    let mut left = c.max_chars;
    for (page, p) in read {
        let mut text = p.text;
        if out.truncated {
            break;
        }
        if cut(&mut text, left) {
            out.truncated = true;
            call.log.warn(format_args!(
                "the text of {} is cut off at page {page} after maxChars ({}) characters",
                c.path, c.max_chars
            ));
        }
        left -= text.chars().count();
        if !out.text.is_empty() || !out.pages.is_empty() {
            out.text.push_str("\n\n");
        }
        out.text.push_str(&text);
        out.pages.push(PageOut { page, text });
    }
    Ok(out)
}

/// The fields of the output: those of the input, with page and text added or replaced.
fn output_fields(input: &[Field]) -> (Vec<Field>, usize, usize) {
    let mut fields = input.to_vec();
    let mut at = |name: &str, typ: &str| match field_index(&fields, name) {
        Some(i) => {
            fields[i].type_ = typ.to_string();
            i
        }
        None => {
            fields.push(Field::new(name, typ));
            fields.len() - 1
        }
    };
    let page = at("page", types::INT);
    let text = at("text", types::STRING);
    (fields, page, text)
}

fn init(_ctx: &Context, input: &InitInput, c: TextRecordsConfig) -> InitResult {
    let (_, mut problems) = options(&c.pages, c.max_chars);
    if c.field.is_empty() {
        problems.push(Problem::error("field", "field is empty; name the field with the path"));
    } else if !is_variable(&c.field) && !input.input.open && field_index(&input.input.fields, &c.field).is_none() {
        problems.push(Problem::error(
            "field",
            format!("field {:?} is not in the incoming records", c.field),
        ));
    }
    InitResult {
        output: Some(RecordSchema {
            fields: output_fields(&input.input.fields).0,
            open: input.input.open,
        }),
        problems,
    }
}

fn run_records(s: &mut Stream, c: TextRecordsConfig) -> Result<(), Error> {
    let (pages, problems) = options(&c.pages, c.max_chars);
    first_error(&problems)?;
    let Some(pages) = pages else {
        return Err(format!("pages {:?} is still a variable", c.pages).into());
    };
    while let Some(b) = s.next()? {
        let Some(from) = field_index(&b.fields, &c.field) else {
            return Err(format!("field {:?} is not in the incoming records", c.field).into());
        };
        let (fields, page_at, text_at) = output_fields(&b.fields);
        let errors = runnel_plugin::error_fields(&b.fields);
        for row in b.rows {
            if s.is_cancelled() {
                return Err("the stream was cancelled".into());
            }
            match file_rows(s, &c, &pages, &row[from], (fields.len(), page_at, text_at), &row) {
                Ok(rows) => s.emit(TO_MAIN, &fields, &rows)?,
                Err(e) => s.emit(TO_ERROR, &errors, &[error_row(&row, &e, &c.field)])?,
            }
        }
    }
    Ok(())
}

/// The records of one file: the incoming record once per page read.
fn file_rows(
    s: &Stream,
    c: &TextRecordsConfig,
    pages: &Pages,
    value: &Value,
    (width, page_at, text_at): (usize, usize, usize),
    row: &[Value],
) -> Result<Vec<Row>, String> {
    let name = match value {
        Value::String(p) if !p.is_empty() => p.clone(),
        Value::Null => return Err(format!("{} is empty", c.field)),
        Value::String(_) => return Err(format!("{} is empty", c.field)),
        _ => return Err(format!("{} is not a text with a path", c.field)),
    };
    let path = limits::resolve(&s.project_dir, &name)?;
    let (page_count, read) = read(
        path,
        name.clone(),
        c.password.clone(),
        pages.clone(),
        s.cancel().clone(),
    )?;
    if read.is_empty() {
        s.log.warn(format_args!(
            "no page of {name} is in pages {:?}; the file has {page_count}",
            c.pages
        ));
    }
    Ok(read
        .into_iter()
        .map(|(page, p)| {
            let mut text = p.text;
            if cut(&mut text, c.max_chars) {
                s.log.warn(format_args!(
                    "the text of page {page} of {name} is cut off after maxChars ({}) characters",
                    c.max_chars
                ));
            }
            let mut out = row.to_vec();
            out.resize(width, Value::Null);
            out[page_at] = Value::Int(page as i64);
            out[text_at] = Value::String(text);
            out
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_at_characters() {
        let mut s = "Müller".to_string();
        assert!(!cut(&mut s, 6));
        assert!(cut(&mut s, 2));
        assert_eq!(s, "Mü");
        assert!(cut(&mut s, 0));
        assert_eq!(s, "");
    }

    #[test]
    fn fields_added_or_replaced() {
        let input = [Field::new("path", "string"), Field::new("text", "int")];
        let (fields, page, text) = output_fields(&input);
        let names: Vec<_> = fields.iter().map(|f| (f.name.as_str(), f.type_.as_str())).collect();
        assert_eq!(names, [("path", "string"), ("text", "string"), ("page", "int")]);
        assert_eq!((page, text), (2, 1));
    }

    #[test]
    fn checked_options() {
        assert!(options("1-3", 10).1.is_empty());
        assert!(options("${PAGES}", 10).0.is_none());
        let (_, p) = options("3-1", 0);
        let paths: Vec<_> = p.iter().map(|p| p.path.as_str()).collect();
        assert_eq!(paths, ["pages", "maxChars"]);
    }
}
