//! pdf.split: one PDF into several, by ranges or every n pages, with names from a pattern.

use std::collections::HashSet;
use std::path::Path;

use runnel_plugin::{Action, Call, Config, Error, OutputField, Reference, category};
use serde::{Deserialize, Serialize};

use crate::assemble::{self, Pick};
use crate::attachments::clean_name;
use crate::limits::{self, MAX_PAGES};
use crate::merge::editing_limits;
use crate::output;
use crate::pages::Pages;

#[derive(Debug, Clone, Deserialize, Config)]
#[serde(default, rename_all = "camelCase")]
pub struct SplitConfig {
    /// PDF file, relative to the project folder or absolute
    #[runnel(path, required, example = "in/scans.pdf")]
    pub path: String,
    /// Password to open the file; empty for files without one
    #[runnel(format = "runnel-secret")]
    pub password: String,
    /// One file per part, the parts separated by commas, e.g. 1-2,3,4-; empty: every pages
    #[runnel(example = "1-2,3-")]
    pub ranges: String,
    /// Without ranges: a new file every this many pages
    #[runnel(default = "1")]
    pub every: i64,
    /// Folder for the new files, relative to the project folder or absolute; it is created if missing
    #[runnel(path, required, example = "out/parts")]
    pub folder: String,
    /// Names of the new files: {name} is the name of the file without .pdf, {n} the number of the part (with zeros in front so that the names sort), {from} and {to} its first and last page
    #[runnel(default = "{name}-{n}.pdf")]
    pub name: String,
    /// If a file exists in the folder: replace it, or fail before anything is written
    #[runnel(values = "replace|fail", default = "fail")]
    pub if_exists: String,
}

impl Default for SplitConfig {
    fn default() -> Self {
        SplitConfig {
            path: String::new(),
            password: String::new(),
            ranges: String::new(),
            every: 1,
            folder: String::new(),
            name: "{name}-{n}.pdf".into(),
            if_exists: "fail".into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    pub path: String,
    pub first_page: usize,
    pub last_page: usize,
    pub page_count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SplitOutput {
    pub files: Vec<Part>,
}

pub fn action() -> Action<SplitConfig> {
    let out = |path: &str, typ: &str, doc: &str| OutputField::new(path, typ, doc);
    Action::new("pdf.split", "Split PDF", "Splits a PDF into several files, by ranges or every n pages", run)
        .category(category::FILES)
        .example("type: pdf.split\nwith:\n  path: in/scans.pdf\n  every: 2\n  folder: out/letters\n")
        .reference(editing_limits(
            Reference::new()
                .output(out("output.files", "list", "The new files in the order of the parts"))
                .output(out("output.files[].path", "string", "Path of the file, folder as given and the name"))
                .output(out("output.files[].firstPage", "integer", "First page of the part in the file"))
                .output(out("output.files[].lastPage", "integer", "Last page of the part in the file"))
                .output(out("output.files[].pageCount", "integer", "Number of pages of the part"))
                .errors("Fails when the file does not exist, is not a PDF, is damaged, needs a password that is missing or wrong, or exceeds a limit, when a part of ranges is not one page or range or names a page the file does not have, when name gives a name twice or is not a file name, and with ifExists: fail (the default) when a file exists in the folder. All of it is checked before the first file is written.")
                .limit("A part of ranges is one page or one range like 3-5; every is between 1 and 10,000. Names are cleaned like the names of pdf.attachments."),
        ))
}

fn run(call: &Call, c: SplitConfig) -> Result<SplitOutput, Error> {
    output::check_if_exists(&c.if_exists)?;
    if !(1..=MAX_PAGES as i64).contains(&c.every) {
        return Err(format!("every must be between 1 and {MAX_PAGES}, not {}", c.every).into());
    }
    let ranges = parse_ranges(&c.ranges)?;
    let path = limits::resolve(&call.project_dir, &c.path)?;
    let folder = limits::resolve(&call.project_dir, &c.folder)?;
    let cancel = call.cancel().clone();
    let (name, password, every) = (c.path.clone(), c.password.clone(), c.every as usize);
    let doc = limits::with_stack(move || assemble::open_file(&path, &name, &password, &cancel))?;
    let count = doc.get_pages().len();
    let parts = parts(&ranges, every, count)?;
    let names = file_names(&c.name, &c.path, &parts)?;
    let targets: Vec<_> = names
        .iter()
        .map(|n| (folder.join(n), output::shown_path(&c.folder, n)))
        .collect();
    for (t, shown) in &targets {
        output::check_target(t, shown, &c.if_exists)?;
    }
    let cancel = call.cancel().clone();
    let (jobs, source) = (parts.clone(), c.path.clone());
    let files = limits::with_stack(move || {
        let ids = assemble::page_ids(&doc);
        let mut out = Vec::new();
        for part in &jobs {
            if cancel.is_cancelled() {
                return Err("cancelled".to_string());
            }
            // the part has its pages as 1 to n
            let picks: Vec<Pick> = (1..=part.len())
                .map(|page| Pick {
                    source: 0,
                    page,
                    rotate: 0,
                })
                .collect();
            let slim = assemble::slim(&doc, &ids, part, &source)?;
            let mut done = assemble::assemble(vec![(source.clone(), slim)], &picks, &[])?;
            out.push(assemble::save(&mut done.doc)?);
        }
        Ok(out)
    })?;
    let mut result = Vec::new();
    for ((data, (t, shown)), part) in files.iter().zip(&targets).zip(&parts) {
        output::write(t, shown, data)?;
        result.push(Part {
            path: shown.clone(),
            first_page: part[0],
            last_page: part[part.len() - 1],
            page_count: part.len(),
        });
    }
    Ok(SplitOutput { files: result })
}

/// The parts of ranges, each one page or range.
fn parse_ranges(s: &str) -> Result<Vec<Pages>, String> {
    if s.trim().is_empty() {
        return Ok(Vec::new());
    }
    s.split(',')
        .map(|part| {
            if part.trim().is_empty() {
                return Err(format!("ranges: {s:?} has an empty part"));
            }
            Pages::parse(part).map_err(|e| e.replacen("pages:", "ranges:", 1))
        })
        .collect()
}

/// The pages of each part.
fn parts(ranges: &[Pages], every: usize, count: usize) -> Result<Vec<Vec<usize>>, String> {
    if ranges.is_empty() {
        let all: Vec<usize> = (1..=count).collect();
        return Ok(all.chunks(every).map(<[usize]>::to_vec).collect());
    }
    ranges
        .iter()
        .map(|r| r.list(count).map_err(|e| e.replacen("pages:", "ranges:", 1)))
        .collect()
}

/// The file names of the parts from the pattern; each must be a plain, new name.
fn file_names(pattern: &str, path: &str, parts: &[Vec<usize>]) -> Result<Vec<String>, String> {
    let last = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = Path::new(last)
        .file_stem()
        .map_or_else(|| last.to_string(), |s| s.to_string_lossy().into_owned());
    let width = parts.len().to_string().len();
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let name = fill(
            pattern,
            &[
                ("name", stem.clone()),
                ("n", format!("{:0width$}", i + 1)),
                ("from", part[0].to_string()),
                ("to", part[part.len() - 1].to_string()),
            ],
        )?;
        if name.contains(['/', '\\']) {
            return Err(format!("name must be a file name, not a path: {name:?}"));
        }
        let name = clean_name(&name);
        if !seen.insert(name.to_lowercase()) {
            return Err(format!("name gives {name} twice; use {{n}} in name"));
        }
        names.push(name);
    }
    Ok(names)
}

/// Replaces {key} by its value; another {…} is an error.
fn fill(pattern: &str, values: &[(&str, String)]) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('}') else {
            return Err(format!("name: {{ without }} in {pattern:?}"));
        };
        let key = &rest[i + 1..i + j];
        let value = values
            .iter()
            .find(|(k, _)| *k == key)
            .ok_or_else(|| format!("name: {{{key}}} is unknown; use {{name}}, {{n}}, {{from}} or {{to}}"))?;
        out.push_str(&value.1);
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_and_names() {
        let p = parts(&[], 2, 5).unwrap();
        assert_eq!(p, vec![vec![1, 2], vec![3, 4], vec![5]]);
        let r = parse_ranges("1-2, 4-").unwrap();
        assert_eq!(parts(&r, 1, 5).unwrap(), vec![vec![1, 2], vec![4, 5]]);
        assert!(parse_ranges("1,,2").unwrap_err().contains("empty part"));
        assert!(parse_ranges("3-1").unwrap_err().starts_with("ranges:"));
        assert!(
            parts(&parse_ranges("7").unwrap(), 1, 5)
                .unwrap_err()
                .contains("page 7 does not exist")
        );
        let many: Vec<Vec<usize>> = (1..=10).map(|i| vec![i]).collect();
        let names = file_names("{name}-{n}.pdf", "in/Scan 1.pdf", &many).unwrap();
        assert_eq!(names[0], "Scan 1-01.pdf");
        assert_eq!(
            file_names("p{from}-{to}.pdf", "a.pdf", &[vec![3, 4, 5]]).unwrap(),
            ["p3-5.pdf"]
        );
        assert!(file_names("x.pdf", "a.pdf", &many).unwrap_err().contains("twice"));
        assert!(
            file_names("{x}.pdf", "a.pdf", &many)
                .unwrap_err()
                .contains("{x} is unknown")
        );
        assert!(
            file_names("a/{n}.pdf", "a.pdf", &many)
                .unwrap_err()
                .contains("not a path")
        );
        assert!(file_names("{n.pdf", "a.pdf", &many).unwrap_err().contains("without }"));
    }
}
