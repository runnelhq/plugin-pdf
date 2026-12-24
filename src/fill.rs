//! pdf.form-fill: sets the values of AcroForm fields and draws their appearance, so every
//! viewer shows them, also those that ignore NeedAppearances.

use std::collections::{BTreeMap, HashMap, HashSet};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use runnel_plugin::{Action, Call, Config, Error, OutputField, Reference, category};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::fontfile::{self, FontFile};
use crate::fonts::{self, Standard};
use crate::limits;
use crate::protect::rewrite;

#[derive(Debug, Clone, Deserialize, Config)]
#[serde(default, rename_all = "camelCase")]
pub struct FillConfig {
    /// PDF file with a form, relative to the project folder or absolute
    #[runnel(path, required, example = "in/order.pdf")]
    pub path: String,
    /// Password to open the file; empty for files without one. The new file keeps the encryption
    #[runnel(format = "runnel-secret")]
    pub password: String,
    /// Values by the full name of the field, as pdf.form-read gives them: text, true/false for check
    /// boxes, the option for radio buttons and choices, a list of options for lists; an empty text,
    /// an empty list or null clears
    #[runnel(required)]
    pub values: BTreeMap<String, Json>,
    /// TrueType or OpenType font for the text of all filled fields, relative to the project folder or
    /// absolute; embedded. Empty: the font of each field, with the characters of Windows-1252
    #[runnel(path, example = "assets/NotoSans-Regular.ttf")]
    pub font_file: String,
    /// Turn the form into fixed content after filling: the values stay visible, the fields are gone
    pub flatten: bool,
    /// The new PDF file, relative to the project folder or absolute; may be path to change the file itself
    #[runnel(path, required, example = "out/order.pdf")]
    pub output: String,
    /// If output exists: replace it, or fail before anything is written
    #[runnel(values = "replace|fail", default = "fail")]
    pub if_exists: String,
}

impl Default for FillConfig {
    fn default() -> Self {
        FillConfig {
            path: String::new(),
            password: String::new(),
            values: BTreeMap::new(),
            font_file: String::new(),
            flatten: false,
            output: String::new(),
            if_exists: "fail".into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FillOutput {
    pub path: String,
    pub page_count: usize,
    pub filled: usize,
}

pub fn action() -> Action<FillConfig> {
    let out = |path: &str, typ: &str, doc: &str| OutputField::new(path, typ, doc);
    Action::new("pdf.form-fill", "Fill PDF form", "Sets the fields of a PDF form and draws their values", run)
        .category(category::FILES)
        .example("type: pdf.form-fill\nwith:\n  path: in/order.pdf\n  values:\n    name: \"{{ results.customer.output.name }}\"\n    paid: true\n    shipping: Post\n  output: out/order.pdf\n")
        .reference(
            Reference::new()
                .output(out("output.path", "string", "Path of the new file as given in output"))
                .output(out("output.pageCount", "integer", "Number of pages of the new file"))
                .output(out("output.filled", "integer", "Number of fields set"))
                .errors("Fails when the file or the font file does not exist, is not a PDF, is damaged, needs a password that is missing or wrong, or exceeds a limit; when it has no AcroForm fields (also for forms only in XFA), values names a field the form does not have, a value has the wrong type or is not one of the options of the field, a text is longer than the field allows or has a character the font does not have; and with ifExists: fail (the default) when output exists. Nothing is written then.")
                .limit("Files up to 200 MB, checked like in pdf.info; the rest of the file is kept, an encrypted file stays encrypted with the same passwords.")
                .limit("The appearance of text and choice fields is drawn anew (font, size 0 as auto, alignment, several lines, comb, border and background); check boxes and radio buttons switch to the appearances they have.")
                .limit("Fonts of fields other than Helvetica, Times and Courier are shown in Helvetica, with a warning; for other characters than those of Windows-1252 set fontFile. Signatures in the file are no longer valid, with a warning.")
                .limit("Texts up to 10,000 characters per field.")
                .limit("flatten draws every visible field as it appears and removes all fields; fields a viewer would draw itself (NeedAppearances) are drawn by the plugin first."),
        )
}

fn run(call: &Call, c: FillConfig) -> Result<FillOutput, Error> {
    if c.values.is_empty() && !c.flatten {
        return Err("values is empty; set the fields to fill, or flatten".into());
    }
    let (dir, config) = (call.project_dir.clone(), c.clone());
    let font = limits::with_stack(move || match config.font_file.trim() {
        "" => Ok(None),
        f => {
            let path = limits::resolve(&dir, f)?;
            let data = limits::read(&path, f)?;
            if data.len() as u64 > fontfile::MAX_BYTES {
                return Err(format!("{f} is too large (at most 20 MB)"));
            }
            FontFile::read(data, f).map(Some)
        }
    })?;
    let (name, values, flat) = (c.path.clone(), c.values.clone(), c.flatten);
    let (written, (filled, warnings)) =
        rewrite(call, (&c.path, &c.password, &c.output, &c.if_exists), move |doc, _| {
            let state = doc.encryption_state.clone();
            let result = fill(doc, &values, font, &name, flat)?;
            if let Some(state) = state {
                doc.encrypt(&state)
                    .map_err(|_| "cannot encrypt the file again".to_string())?;
            }
            Ok(result)
        })?;
    for w in warnings {
        call.log.warn(format_args!("{w}"));
    }
    Ok(FillOutput {
        path: written.path,
        page_count: written.page_count,
        filled,
    })
}

const MULTILINE: i64 = 1 << 12;
const PASSWORD: i64 = 1 << 13;
const RADIO: i64 = 1 << 15;
const PUSH: i64 = 1 << 16;
const COMBO: i64 = 1 << 17;
const EDIT: i64 = 1 << 18;
const MULTISELECT: i64 = 1 << 21;
const COMB: i64 = 1 << 24;

/// A terminal field with what it inherits and its widgets.
#[derive(Clone)]
struct Field {
    id: ObjectId,
    ft: Vec<u8>,
    ff: i64,
    da: String,
    q: i64,
    max_len: i64,
    widgets: Vec<ObjectId>,
}

/// Sets the values; returns the number of fields set and the warnings.
pub fn fill(
    doc: &mut Document,
    values: &BTreeMap<String, Json>,
    font: Option<FontFile>,
    name: &str,
    flatten: bool,
) -> Result<(usize, Vec<String>), String> {
    let root = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|_| format!("{name} is damaged"))?;
    let form_ref = doc
        .get_dictionary(root)
        .ok()
        .and_then(|r| r.get(b"AcroForm").ok().cloned());
    let form = form_ref
        .as_ref()
        .and_then(|f| doc.dereference(f).ok())
        .and_then(|(_, f)| f.as_dict().ok().cloned());
    let Some(mut form) = form else {
        return Err(format!("{name} has no form"));
    };
    let fields = collect(doc, &form);
    let mut warnings = Vec::new();
    if fields.is_empty() {
        return Err(if form.has(b"XFA") {
            format!("{name} is an XFA form; pdf.form-fill fills only AcroForm fields")
        } else {
            format!("{name} has no form fields")
        });
    }
    if form.remove(b"XFA").is_some() {
        warnings.push(format!(
            "{name} also has an XFA form, which is removed so viewers show the filled fields"
        ));
    }
    if fields
        .values()
        .any(|f| f.ft == b"Sig" && doc.get_dictionary(f.id).is_ok_and(|d| d.has(b"V")))
    {
        warnings.push(format!("{name} is signed; the signatures are no longer valid"));
    }
    let resources = sub(doc, &form, b"DR").cloned();
    let mut look = Fonts {
        file: font,
        file_id: None,
        standard: HashMap::new(),
        resources: resources.unwrap_or_default(),
        warned: HashSet::new(),
    };
    for (key, value) in values {
        let field = fields.get(key).ok_or_else(|| unknown(key, &fields))?;
        set(doc, key, field, value, &mut look, &mut warnings)?;
    }
    if flatten {
        // fields a viewer would draw itself (NeedAppearances, or no appearance) get one now
        let viewer = form.get(b"NeedAppearances").and_then(Object::as_bool).unwrap_or(false);
        let current: BTreeMap<String, Json> = crate::form::read_form(doc, name)?
            .0
            .into_iter()
            .map(|f| (f.name, f.value))
            .collect();
        for (key, field) in &fields {
            let missing = field
                .widgets
                .iter()
                .any(|w| doc.get_dictionary(*w).is_ok_and(|w| !w.has(b"AP")));
            if matches!(field.ft.as_slice(), b"Tx" | b"Ch") && !values.contains_key(key) && (viewer || missing) {
                let value = current.get(key).cloned().unwrap_or_default();
                set(doc, key, field, &value, &mut look, &mut warnings)?;
            }
        }
    }
    if let (Some(file), Some(id)) = (&look.file, look.file_id) {
        file.add_to(doc, id)?;
    }
    form.set("NeedAppearances", false);
    match form_ref {
        Some(Object::Reference(id)) => {
            doc.objects.insert(id, Object::Dictionary(form));
        }
        _ => doc
            .get_dictionary_mut(root)
            .map_err(|_| format!("{name} is damaged"))?
            .set("AcroForm", form),
    }
    if flatten {
        crate::flatten::flatten(doc)?;
    }
    Ok((values.len(), warnings))
}

fn unknown(key: &str, fields: &BTreeMap<String, Field>) -> String {
    let mut names: Vec<&str> = fields.keys().map(String::as_str).take(20).collect();
    if fields.len() > 20 {
        names.push("…");
    }
    format!("values: the form has no field {key:?}; it has {}", names.join(", "))
}

/// The terminal fields by full name, with inherited FT, Ff, DA, Q and MaxLen.
fn collect(doc: &Document, form: &Dictionary) -> BTreeMap<String, Field> {
    let da = form
        .get(b"DA")
        .ok()
        .and_then(|d| lopdf::decode_text_string(d).ok())
        .unwrap_or_default();
    let q = form.get(b"Q").and_then(Object::as_i64).unwrap_or(0);
    let start = Field {
        id: (0, 0),
        ft: Vec::new(),
        ff: 0,
        da,
        q,
        max_len: 0,
        widgets: Vec::new(),
    };
    let roots = array(doc, form, b"Fields").cloned().unwrap_or_default();
    let mut stack: Vec<(Object, String, Field, u32)> = roots
        .into_iter()
        .map(|o| (o, String::new(), start.clone(), 0))
        .collect();
    let (mut out, mut seen) = (BTreeMap::new(), HashSet::new());
    while let Some((o, parent, inherited, depth)) = stack.pop() {
        let Ok(id) = o.as_reference() else { continue };
        let Ok(node) = doc.get_dictionary(id) else { continue };
        if !seen.insert(id) || seen.len() > limits::MAX_OBJECTS || depth > 32 {
            continue;
        }
        let mut here = inherited.clone();
        here.id = id;
        let name = match node.get(b"T").ok().and_then(|t| lopdf::decode_text_string(t).ok()) {
            Some(t) if parent.is_empty() => t,
            Some(t) => format!("{parent}.{t}"),
            None => parent,
        };
        if let Ok(ft) = node.get(b"FT").and_then(Object::as_name) {
            here.ft = ft.to_vec();
        }
        here.ff = node.get(b"Ff").and_then(Object::as_i64).unwrap_or(here.ff);
        here.q = node.get(b"Q").and_then(Object::as_i64).unwrap_or(here.q);
        here.max_len = node.get(b"MaxLen").and_then(Object::as_i64).unwrap_or(here.max_len);
        if let Some(da) = node.get(b"DA").ok().and_then(|d| lopdf::decode_text_string(d).ok()) {
            here.da = da;
        }
        let kids: Vec<Object> = array(doc, node, b"Kids").cloned().unwrap_or_default();
        let is_field = |k: &Object| {
            k.as_reference()
                .ok()
                .and_then(|k| doc.get_dictionary(k).ok())
                .is_some_and(|k| k.has(b"T"))
        };
        if kids.iter().any(is_field) {
            stack.extend(
                kids.into_iter()
                    .filter(is_field)
                    .map(|k| (k, name.clone(), here.clone(), depth + 1)),
            );
        } else if !name.is_empty() {
            here.widgets = if kids.is_empty() {
                vec![id]
            } else {
                kids.iter().filter_map(|k| k.as_reference().ok()).collect()
            };
            out.insert(name, here);
        }
    }
    out
}

fn set(
    doc: &mut Document,
    key: &str,
    f: &Field,
    value: &Json,
    look: &mut Fonts,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let wrong = |want: &str| format!("values: {key} is {want}, not {value}");
    match f.ft.as_slice() {
        b"Tx" => {
            let text = match value {
                Json::Null => String::new(),
                Json::String(s) => s.clone(),
                Json::Number(n) => n.to_string(),
                _ => return Err(wrong("a text field and needs a text")),
            };
            if text.chars().count() > 10_000 {
                return Err(format!("values: {key} is longer than 10,000 characters"));
            }
            if f.max_len > 0 && text.chars().count() as i64 > f.max_len {
                return Err(format!("values: {key} allows at most {} characters", f.max_len));
            }
            set_value(doc, f.id, (!text.is_empty()).then(|| lopdf::text_string(&text)));
            for w in &f.widgets {
                appearance(doc, *w, f, Content::Text(&text), key, look, warnings)?;
            }
        }
        b"Btn" if f.ff & PUSH != 0 => return Err(format!("values: {key} is a push button and has no value")),
        b"Btn" => {
            let want: Option<String> = match value {
                Json::Null | Json::Bool(false) => None,
                Json::String(s) if s.is_empty() => None,
                Json::Bool(true) if f.ff & RADIO == 0 => Some(String::new()),
                Json::String(s) if f.ff & RADIO != 0 => Some(s.clone()),
                _ if f.ff & RADIO != 0 => return Err(wrong("a radio button and needs one of its options")),
                _ => return Err(wrong("a check box and needs true or false")),
            };
            let opt = options(doc, f.id);
            let mut on = None;
            for (i, w) in f.widgets.iter().enumerate() {
                let states = states(doc, *w);
                // check box: its on state; radio: the state named like the option, or by the option list
                let pick = match &want {
                    None => None,
                    Some(s) if s.is_empty() => states.first().cloned(),
                    Some(s) => states.iter().find(|n| *n == s).cloned().or_else(|| {
                        (opt.get(i).map(|o| &o.0) == Some(s))
                            .then(|| states.first().cloned())
                            .flatten()
                    }),
                };
                // the first widget with the state is on; for a radio group with the same state in
                // several widgets, they all are (like viewers do)
                let state = match pick {
                    Some(p) if on.get_or_insert_with(|| p.clone()) == &p => p,
                    _ => "Off".into(),
                };
                if let Ok(d) = doc.get_dictionary_mut(*w) {
                    d.set("AS", Object::Name(state.into_bytes()));
                }
            }
            if want.is_some() && on.is_none() {
                let mut all: Vec<String> = f.widgets.iter().flat_map(|w| states(doc, *w)).collect();
                all.extend(opt.into_iter().map(|o| o.0));
                all.dedup();
                if all.is_empty() {
                    return Err(format!(
                        "values: {key} has no appearances for its states and cannot be set"
                    ));
                }
                return Err(format!(
                    "values: {key} has no option {value}; it has {}",
                    all.join(", ")
                ));
            }
            set_value(
                doc,
                f.id,
                Some(Object::Name(on.unwrap_or_else(|| "Off".into()).into_bytes())),
            );
        }
        b"Ch" => {
            let chosen: Vec<String> = match value {
                Json::Null => Vec::new(),
                Json::String(s) if s.is_empty() => Vec::new(),
                Json::String(s) => vec![s.clone()],
                Json::Array(a) if f.ff & COMBO == 0 => a
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .map(str::to_string)
                            .ok_or_else(|| wrong("a list and needs options as texts"))
                    })
                    .collect::<Result<_, _>>()?,
                _ => return Err(wrong("a choice and needs one of its options")),
            };
            if chosen.len() > 1 && f.ff & MULTISELECT == 0 {
                return Err(format!("values: {key} allows only one option"));
            }
            let opt = options(doc, f.id);
            let mut indices = Vec::new();
            let mut shown = Vec::new();
            for c in &chosen {
                match opt.iter().position(|o| &o.0 == c || &o.1 == c) {
                    Some(i) => {
                        indices.push(i as i64);
                        shown.push(opt[i].1.clone());
                    }
                    None if f.ff & COMBO != 0 && f.ff & EDIT != 0 => shown.push(c.clone()),
                    None => {
                        let all: Vec<&str> = opt.iter().map(|o| o.0.as_str()).collect();
                        return Err(format!("values: {key} has no option {c:?}; it has {}", all.join(", ")));
                    }
                }
            }
            let exported: Vec<Object> = chosen
                .iter()
                .map(|c| lopdf::text_string(opt.iter().find(|o| &o.1 == c).map_or(c, |o| &o.0)))
                .collect();
            set_value(
                doc,
                f.id,
                match exported.len() {
                    0 => None,
                    1 => exported.into_iter().next(),
                    _ => Some(Object::Array(exported)),
                },
            );
            if let Ok(d) = doc.get_dictionary_mut(f.id) {
                d.set(
                    "I",
                    Object::Array(indices.iter().map(|i| Object::Integer(*i)).collect()),
                );
            }
            let content = if f.ff & COMBO != 0 {
                Content::Text(shown.first().map_or("", String::as_str))
            } else {
                Content::List(opt.iter().map(|o| o.1.clone()).collect(), indices)
            };
            for w in &f.widgets {
                appearance(doc, *w, f, content.clone(), key, look, warnings)?;
            }
        }
        b"Sig" => return Err(format!("values: {key} is a signature field and cannot be filled")),
        _ => return Err(format!("values: {key} has a type pdf.form-fill does not know")),
    }
    Ok(())
}

fn set_value(doc: &mut Document, id: ObjectId, v: Option<Object>) {
    if let Ok(d) = doc.get_dictionary_mut(id) {
        match v {
            Some(v) => d.set("V", v),
            None => {
                d.remove(b"V");
            }
        }
    }
}

/// The options of a choice or radio field: (export value, shown text).
fn options(doc: &Document, id: ObjectId) -> Vec<(String, String)> {
    let text = |o: &Object| {
        doc.dereference(o)
            .ok()
            .and_then(|(_, o)| lopdf::decode_text_string(o).ok())
    };
    let opt = doc
        .get_dictionary(id)
        .ok()
        .and_then(|d| array(doc, d, b"Opt"))
        .cloned()
        .unwrap_or_default();
    opt.iter()
        .filter_map(|o| match doc.dereference(o).ok()?.1 {
            Object::Array(pair) if pair.len() == 2 => Some((text(&pair[0])?, text(&pair[1])?)),
            o => text(o).map(|t| (t.clone(), t)),
        })
        .collect()
}

/// The on states of a check box or radio widget (names in AP/N other than Off).
fn states(doc: &Document, widget: ObjectId) -> Vec<String> {
    let n = doc
        .get_dictionary(widget)
        .ok()
        .and_then(|w| sub(doc, w, b"AP"))
        .and_then(|a| sub(doc, a, b"N"));
    n.map(|n| {
        n.iter()
            .map(|(k, _)| String::from_utf8_lossy(k).into_owned())
            .filter(|k| k != "Off")
            .collect()
    })
    .unwrap_or_default()
}

#[derive(Clone)]
enum Content<'a> {
    Text(&'a str),
    /// The options and the indices chosen.
    List(Vec<String>, Vec<i64>),
}

/// The fonts of the appearances: the font file, or a standard font per family of the field font.
struct Fonts {
    file: Option<FontFile>,
    file_id: Option<ObjectId>,
    standard: HashMap<&'static str, ObjectId>,
    resources: Dictionary,
    warned: HashSet<String>,
}

enum Font<'a> {
    File(&'a mut FontFile),
    Standard(Standard),
}

impl Font<'_> {
    /// Codes of the text and its width per 1000 of the size.
    fn encode(&mut self, text: &str, key: &str) -> Result<(Vec<u8>, f64), String> {
        match self {
            Font::File(f) => f.encode(text),
            Font::Standard(s) => {
                let codes = text
                    .chars()
                    .map(|ch| {
                        fonts::win_ansi(ch).ok_or_else(|| {
                            format!(
                                "values: {key}: the font of the field does not have the character {ch:?}; set fontFile"
                            )
                        })
                    })
                    .collect::<Result<Vec<u8>, String>>()?;
                let width = codes.iter().map(|c| f64::from(s.width(*c))).sum();
                Ok((codes, width))
            }
        }
    }

    fn string(&self, codes: &[u8]) -> String {
        match self {
            Font::File(_) => format!("<{}>", codes.iter().map(|b| format!("{b:02X}")).collect::<String>()),
            Font::Standard(_) => {
                let mut s = String::from("(");
                for &b in codes {
                    match b {
                        b'(' | b')' | b'\\' => s.extend(['\\', b as char]),
                        0x20..=0x7e => s.push(b as char),
                        _ => s.push_str(&format!("\\{b:03o}")),
                    }
                }
                s.push(')');
                s
            }
        }
    }
}

impl Fonts {
    /// The font for a field with the font resource `name` of its DA: its id and how to encode.
    fn pick(&mut self, doc: &mut Document, name: &[u8], key: &str, warnings: &mut Vec<String>) -> (ObjectId, Font<'_>) {
        if let Some(file) = self.file.as_mut() {
            let id = *self.file_id.get_or_insert_with(|| doc.new_object_id());
            return (id, Font::File(file));
        }
        let base = sub(doc, &self.resources, b"Font")
            .and_then(|f| sub(doc, f, name))
            .and_then(|f| f.get(b"BaseFont").ok())
            .and_then(|b| b.as_name().ok())
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        let plain = base.rsplit('+').next().unwrap_or_default().to_ascii_lowercase();
        let bold = plain.contains("bold");
        let family =
            if plain.is_empty() || plain.starts_with("helvetica") || plain.starts_with("arial") || plain == "helv" {
                "helvetica"
            } else if plain.starts_with("times") || plain == "tiro" {
                "times"
            } else if plain.starts_with("courier") || plain == "cour" {
                "courier"
            } else {
                if self.warned.insert(base.clone()) {
                    warnings.push(format!(
                    "values: {key}: the font {base:?} of the field is shown in Helvetica; set fontFile for another font"
                ));
                }
                "helvetica"
            };
        let font = fonts::standard(&if bold {
            format!("{family}-bold")
        } else {
            family.to_string()
        })
        .unwrap_or_else(|| fonts::standard("helvetica").unwrap_or_else(|| unreachable!()));
        let id = *self.standard.entry(font.base).or_insert_with(|| {
            doc.add_object(Dictionary::from_iter([
                ("Type", Object::Name(b"Font".to_vec())),
                ("Subtype", Object::Name(b"Type1".to_vec())),
                ("BaseFont", Object::Name(font.base.as_bytes().to_vec())),
                ("Encoding", Object::Name(b"WinAnsiEncoding".to_vec())),
            ]))
        });
        (id, Font::Standard(font))
    }
}

/// The dictionary under key, also through a reference.
fn sub<'a>(doc: &'a Document, d: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
    doc.dereference(d.get(key).ok()?).ok()?.1.as_dict().ok()
}

/// The array under key, also through a reference.
fn array<'a>(doc: &'a Document, d: &'a Dictionary, key: &[u8]) -> Option<&'a Vec<Object>> {
    doc.dereference(d.get(key).ok()?).ok()?.1.as_array().ok()
}

/// A number for content streams, at most 3 decimals.
fn n(v: f64) -> String {
    let s = format!("{:.3}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Fill or stroke colour from an array of MK (1, 3 or 4 components).
fn color(doc: &Document, mk: Option<&Dictionary>, key: &[u8], stroke: bool) -> Option<String> {
    let a = array(doc, mk?, key)?;
    let v: Vec<String> = a
        .iter()
        .filter_map(|x| x.as_float().ok())
        .map(|x| n(f64::from(x)))
        .collect();
    let op = match v.len() {
        1 => "g",
        3 => "rg",
        4 => "k",
        _ => return None,
    };
    Some(format!(
        "{} {}",
        v.join(" "),
        if stroke { op.to_uppercase() } else { op.to_string() }
    ))
}

fn appearance(
    doc: &mut Document,
    widget: ObjectId,
    f: &Field,
    content: Content,
    key: &str,
    fonts: &mut Fonts,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let Ok(w) = doc.get_dictionary(widget) else {
        return Ok(());
    };
    let rect: Vec<f64> = array(doc, w, b"Rect")
        .map(|r| r.iter().filter_map(|v| v.as_float().ok()).map(f64::from).collect())
        .unwrap_or_default();
    if rect.len() != 4 {
        return Ok(());
    }
    let mk = sub(doc, w, b"MK");
    let turn = mk
        .and_then(|m| m.get(b"R").ok())
        .and_then(|r| r.as_i64().ok())
        .unwrap_or(0)
        .rem_euclid(360);
    let (rw, rh) = ((rect[2] - rect[0]).abs(), (rect[3] - rect[1]).abs());
    let (width, height, matrix) = match turn {
        90 => (rh, rw, [0.0, 1.0, -1.0, 0.0, rw, 0.0]),
        180 => (rw, rh, [-1.0, 0.0, 0.0, -1.0, rw, rh]),
        270 => (rh, rw, [0.0, -1.0, 1.0, 0.0, 0.0, rh]),
        _ => (rw, rh, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
    };
    let bs = sub(doc, w, b"BS");
    let border = color(doc, mk, b"BC", true);
    let bw = if border.is_some() {
        bs.and_then(|b| b.get(b"W").ok())
            .and_then(|v| v.as_float().ok())
            .map_or(1.0, f64::from)
    } else {
        0.0
    };
    let style = bs
        .and_then(|b| b.get(b"S").ok())
        .and_then(|s| s.as_name().ok())
        .unwrap_or(b"S")
        .to_vec();
    let mut s = String::new();
    if let Some(bg) = color(doc, mk, b"BG", false) {
        s += &format!("{bg} 0 0 {} {} re f\n", n(width), n(height));
    }
    if let (Some(bc), true) = (&border, bw > 0.0) {
        let half = bw / 2.0;
        if style == b"U" {
            s += &format!("{bc} {} w 0 {} m {} {} l S\n", n(bw), n(half), n(width), n(half));
        } else {
            let dash = if style == b"D" { "[3] 0 d " } else { "" };
            s += &format!(
                "{bc} {} w {dash}{} {} {} {} re S\n",
                n(bw),
                n(half),
                n(half),
                n(width - bw),
                n(height - bw)
            );
        }
    }
    // the font and size of DA; the rest of DA (colour) as it is
    let tokens: Vec<&str> = f.da.split_whitespace().collect();
    let tf = tokens.iter().position(|t| *t == "Tf");
    let font_name = tf
        .and_then(|i| tokens.get(i.wrapping_sub(2)))
        .map(|n| n.trim_start_matches('/'))
        .unwrap_or("Helv")
        .as_bytes()
        .to_vec();
    let da_size = tf
        .and_then(|i| tokens.get(i.wrapping_sub(1)))
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(0.0);
    let da_color: String = tf.map_or(&tokens[..], |i| &tokens[i + 1..]).join(" ");
    let (font_id, mut font) = fonts.pick(doc, &font_name, key, warnings);
    let pad = bw + 2.0;
    let (inner_w, inner_h) = ((width - 2.0 * pad).max(1.0), (height - 2.0 * bw).max(1.0));
    let comb = f.ff & COMB != 0 && f.max_len > 0 && f.ff & (MULTILINE | PASSWORD) == 0;
    let multi = matches!(content, Content::List(..)) || f.ff & MULTILINE != 0;
    // lines (codes, width per 1000 of the size); for a comb one line per character
    let mut lines: Vec<(Vec<u8>, f64)> = Vec::new();
    let mut chosen: &[i64] = &[];
    match &content {
        Content::Text(text) => {
            let text: String = if f.ff & PASSWORD != 0 {
                "*".repeat(text.chars().count())
            } else {
                text.to_string()
            };
            if comb {
                for ch in text.chars() {
                    lines.push(font.encode(ch.encode_utf8(&mut [0; 4]), key)?);
                }
            } else if f.ff & MULTILINE != 0 {
                let size = if da_size > 0.0 { da_size } else { 12.0 };
                for para in text.split('\n') {
                    wrap(
                        &mut font,
                        para.trim_end_matches('\r'),
                        key,
                        inner_w * 1000.0 / size,
                        &mut lines,
                    )?;
                }
            } else {
                lines.push(font.encode(&text, key)?);
            }
        }
        Content::List(options, indices) => {
            for o in options {
                lines.push(font.encode(o, key)?);
            }
            chosen = indices;
        }
    }
    let widest = lines.iter().map(|l| l.1).fold(0.0, f64::max);
    let size = if da_size > 0.0 {
        da_size
    } else if multi {
        let mut size: f64 = 12.0;
        while size > 4.0 && (lines.len() as f64 * size * 1.15 > inner_h || widest * size / 1000.0 > inner_w) {
            size -= 0.5;
        }
        size
    } else {
        let by_height = (inner_h * 0.7).min(12.0);
        let by_width = if comb || widest == 0.0 {
            by_height
        } else {
            inner_w * 1000.0 / widest
        };
        by_height.min(by_width).max(4.0)
    };
    let x_of = |lw: f64| match f.q {
        1 => (width - lw) / 2.0,
        2 => width - pad - lw,
        _ => pad,
    };
    let (mut marks, mut text) = (String::new(), String::new());
    let mut show =
        |x: f64, y: f64, codes: &[u8]| text += &format!("1 0 0 1 {} {} Tm {} Tj\n", n(x), n(y), font.string(codes));
    if multi {
        let step = size * 1.15;
        let visible = ((inner_h / step).floor() as usize).max(1);
        // a list starts so that the first chosen option is visible
        let first = chosen.first().map_or(0, |i| (*i).max(0) as usize);
        let top = if first < visible { 0 } else { first };
        for (i, (codes, lw)) in lines.iter().enumerate().skip(top).take(visible + 1) {
            let y = height - bw - 2.0 - size * 0.8 - (i - top) as f64 * step;
            if chosen.contains(&(i as i64)) {
                marks += &format!(
                    "0.6 0.75 0.875 rg {} {} {} {} re f\n",
                    n(bw),
                    n(y - size * 0.3),
                    n(width - 2.0 * bw),
                    n(step)
                );
            }
            show(x_of(lw * size / 1000.0), y, codes);
        }
    } else {
        let y = (height - size * 0.7) / 2.0;
        if comb {
            let cell = width / f.max_len as f64;
            for (i, (codes, cw)) in lines.iter().enumerate() {
                show(i as f64 * cell + (cell - cw * size / 1000.0) / 2.0, y, codes);
            }
        } else if let Some((codes, lw)) = lines.first() {
            show(x_of(lw * size / 1000.0), y, codes);
        }
    }
    let res_name = "F0";
    s += &format!(
        "/Tx BMC\nq\n{} {} {} {} re W n\n{marks}BT\n{da_color}\n/{res_name} {} Tf\n{text}",
        n(bw),
        n(bw),
        n((width - 2.0 * bw).max(0.0)),
        n((height - 2.0 * bw).max(0.0)),
        n(size)
    );
    s += "ET\nQ\nEMC\n";
    let resources = Dictionary::from_iter([(
        "Font",
        Object::Dictionary(Dictionary::from_iter([(res_name, Object::Reference(font_id))])),
    )]);
    let stream = Stream::new(
        Dictionary::from_iter([
            ("Type", Object::Name(b"XObject".to_vec())),
            ("Subtype", Object::Name(b"Form".to_vec())),
            (
                "BBox",
                Object::Array(vec![0.into(), 0.into(), Object::Real(width), Object::Real(height)]),
            ),
            (
                "Matrix",
                Object::Array(matrix.iter().map(|v| Object::Real(*v)).collect()),
            ),
            ("Resources", Object::Dictionary(resources)),
        ]),
        s.into_bytes(),
    );
    let ap = doc.add_object(stream);
    if let Ok(w) = doc.get_dictionary_mut(widget) {
        w.set("AP", Dictionary::from_iter([("N", Object::Reference(ap))]));
    }
    Ok(())
}

/// Breaks a paragraph into lines no wider than `max` (per 1000 of the size), at spaces where it
/// can, else inside a word.
fn wrap(font: &mut Font, para: &str, key: &str, max: f64, lines: &mut Vec<(Vec<u8>, f64)>) -> Result<(), String> {
    let mut line = String::new();
    for word in para.split(' ') {
        let candidate = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if line.is_empty() || font.encode(&candidate, key)?.1 <= max {
            line = candidate;
        } else {
            lines.push(font.encode(&line, key)?);
            line = word.to_string();
        }
        // a word longer than a line is broken where it no longer fits
        while line.chars().count() > 1 && font.encode(&line, key)?.1 > max {
            let mut cut = line.len();
            while cut > 0 && font.encode(&line[..cut], key)?.1 > max {
                cut = line[..cut].char_indices().last().map_or(0, |(i, _)| i);
            }
            let cut = if cut == 0 {
                line.chars().next().map_or(1, char::len_utf8)
            } else {
                cut
            };
            lines.push(font.encode(&line[..cut], key)?);
            line = line[cut..].to_string();
        }
    }
    lines.push(font.encode(&line, key)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_lines() {
        assert_eq!(
            [n(1.0), n(0.5), n(-0.0001), n(10.9219), n(-2.5)],
            ["1", "0.5", "0", "10.922", "-2.5"]
        );
        let mut font = Font::Standard(fonts::standard("courier").unwrap());
        let mut lines = Vec::new();
        // 600 per character: at most 5 characters per line of 3000
        wrap(&mut font, "ab cdefghijkl mn", "x", 3000.0, &mut lines).unwrap();
        let text: Vec<String> = lines.iter().map(|l| String::from_utf8(l.0.clone()).unwrap()).collect();
        assert_eq!(text, ["ab", "cdefg", "hijkl", "mn"]);
        lines.clear();
        wrap(&mut font, "", "x", 3000.0, &mut lines).unwrap();
        assert_eq!(lines.len(), 1, "an empty paragraph is an empty line");
    }
}
