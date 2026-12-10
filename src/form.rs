//! pdf.form-read: the fields of an AcroForm with their values, as an action (one file) and as
//! a transform (one record per file named in a field of the incoming records). XFA forms are
//! only recognized.

use std::collections::HashSet;

use lopdf::{Dictionary, Document, Object, ObjectId};
use runnel_plugin::{
    Action, Call, Cancel, Config, Context, Error, Field, InitInput, InitResult, OutputField, Problem, RecordSchema,
    Reference, Row, Stream, TO_ERROR, TO_MAIN, Transform, Value, category, error_fields, error_row, field_index, types,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

use crate::guard;
use crate::info::dict_at;
use crate::limits::{self, MAX_STREAM};
use crate::pages::is_variable;

#[derive(Debug, Clone, Default, Deserialize, Config)]
#[serde(default)]
pub struct FormConfig {
    /// PDF file, relative to the project folder or absolute
    #[runnel(required, example = "in/application.pdf")]
    pub path: String,
    /// Password to open the file; empty for files without one
    #[runnel(format = "runnel-secret")]
    pub password: String,
}

#[derive(Debug, Clone, Deserialize, Config)]
#[serde(default)]
pub struct FormRecordsConfig {
    /// Field of the incoming records with the path of the PDF file, relative to the project folder or absolute
    #[runnel(format = "runnel-field", default = "path")]
    pub field: String,
    /// Password to open the files; empty for files without one
    #[runnel(format = "runnel-secret")]
    pub password: String,
}

impl Default for FormRecordsConfig {
    fn default() -> Self {
        FormRecordsConfig {
            field: "path".into(),
            password: String::new(),
        }
    }
}

/// A field of the form with its value.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FormField {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub value: Json,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FormOutput {
    pub fields: Vec<FormField>,
    pub values: Map<String, Json>,
    pub xfa: bool,
}

const TYPES_DOC: &str = "text (text or null), checkbox (true or false), radio (the chosen option or null), choice (the chosen option or null) or list (the chosen options)";

fn limits_of(r: Reference) -> Reference {
    r.limit("Files up to 200 MB; the form is checked like in pdf.info, and fields are nested at most 32 deep.")
        .limit("Only AcroForm fields: an XFA form without them is an error; push buttons and signatures are left out.")
}

pub fn action() -> Action<FormConfig> {
    let out = |path: &str, typ: &str, doc: &str| OutputField::new(path, typ, doc);
    Action::new("pdf.form-read", "Read PDF form", "Reads the fields of a PDF form with their values", run)
        .category(category::FILES)
        .example("type: pdf.form-read\nwith:\n  path: in/application.pdf\n")
        .reference(limits_of(
            Reference::new()
                .output(out("output.values", "object", "The value of each field by its full name, e.g. customer.name"))
                .output(out("output.fields", "list", "The fields in the order of the form"))
                .output(out("output.fields[].name", "string", "Full name of the field, the names of its parents separated by dots"))
                .output(out("output.fields[].type", "string", &format!("Type of the field: {TYPES_DOC}")))
                .output(out("output.fields[].value", "any", "Value of the field, by its type"))
                .output(out("output.xfa", "boolean", "Whether the form also has XFA data, which is not read"))
                .errors("Fails when the file does not exist, is not a PDF, is damaged, needs a password that is missing or wrong, exceeds a limit, or is an XFA form without AcroForm fields. A file without a form gives no fields, not an error."),
        ))
}

pub fn transform() -> Transform<FormRecordsConfig> {
    Transform::new(
        "pdf.form-read",
        "Read PDF form",
        "Reads the forms of the PDF files named in a field: one record per file, a field per form field",
        run_records,
    )
    .example("type: pdf.form-read\nwith:\n  field: path\n")
    .record_errors()
    .parallel()
    .init(init)
    .reference(limits_of(
        Reference::new()
            .output(OutputField::new("*", "any", "Each field of the form by its full name: string for text, radio and choice, bool for a checkbox, json (a list) for a list"))
            .records("Creates one record per incoming record, with its fields and the fields of the form; a form field replaces an incoming field of the same name. Files differ in their fields, so the fields after this transform are not known before the run.")
            .errors("A file that cannot be read (missing, not a PDF, damaged, wrong password, beyond a limit, XFA only) goes with its record to the error link; without one the pipeline stops. Fails when field is not in the input."),
    ))
}

/// The fields of the form of a checked document, and whether it has XFA data.
pub fn read_form(doc: &Document, name: &str) -> Result<(Vec<FormField>, bool), String> {
    let Some(form) = doc.catalog().ok().and_then(|c| dict_at(doc, c, b"AcroForm")) else {
        return Ok((Vec::new(), false));
    };
    let xfa = form.has(b"XFA");
    let fields = collect(doc, form);
    if xfa && fields.is_empty() {
        return Err(format!(
            "{name} is an XFA form; pdf.form-read reads only AcroForm fields"
        ));
    }
    Ok((fields, xfa))
}

/// What a field inherits from its parents.
#[derive(Clone, Default)]
struct Inherited {
    name: String,
    ft: Option<Vec<u8>>,
    ff: i64,
    v: Option<Object>,
}

fn collect(doc: &Document, form: &Dictionary) -> Vec<FormField> {
    let mut out = Vec::new();
    let mut seen: HashSet<ObjectId> = HashSet::new();
    let roots: Vec<Object> = form
        .get(b"Fields")
        .and_then(|f| doc.dereference(f))
        .and_then(|(_, f)| f.as_array())
        .cloned()
        .unwrap_or_default();
    // depth first in the order of the form: the stack holds the kids in reverse
    let mut stack: Vec<(Object, Inherited, u32)> =
        roots.into_iter().rev().map(|o| (o, Inherited::default(), 0)).collect();
    while let Some((o, parent, depth)) = stack.pop() {
        let Ok((id, node)) = doc.dereference(&o) else { continue };
        let Ok(node) = node.as_dict() else { continue };
        if id.is_some_and(|id| !seen.insert(id)) || seen.len() > limits::MAX_OBJECTS {
            continue;
        }
        let mut here = parent.clone();
        if let Some(t) = node.get(b"T").ok().and_then(|t| lopdf::decode_text_string(t).ok()) {
            here.name = if parent.name.is_empty() {
                t
            } else {
                format!("{}.{t}", parent.name)
            };
        }
        if let Ok(ft) = node.get(b"FT").and_then(Object::as_name) {
            here.ft = Some(ft.to_vec());
        }
        if let Ok(ff) = node.get(b"Ff").and_then(Object::as_i64) {
            here.ff = ff;
        }
        if let Ok(v) = node.get(b"V") {
            here.v = doc.dereference(v).ok().map(|(_, v)| v.clone());
        }
        let kids: Vec<Object> = node
            .get(b"Kids")
            .and_then(|k| doc.dereference(k))
            .and_then(|(_, k)| k.as_array())
            .cloned()
            .unwrap_or_default();
        let field_kids: Vec<Object> = kids
            .into_iter()
            .filter(|k| {
                doc.dereference(k)
                    .ok()
                    .and_then(|(_, k)| k.as_dict().ok())
                    .is_some_and(|k| k.has(b"T"))
            })
            .collect();
        if !field_kids.is_empty() && depth < 32 {
            stack.extend(field_kids.into_iter().rev().map(|k| (k, here.clone(), depth + 1)));
        } else if !here.name.is_empty() {
            if let Some(f) = field(doc, &here) {
                out.push(f);
            }
        }
    }
    out
}

/// The type and value of a terminal field; None for push buttons, signatures and unknown types.
fn field(doc: &Document, f: &Inherited) -> Option<FormField> {
    const RADIO: i64 = 1 << 15;
    const PUSH: i64 = 1 << 16;
    const COMBO: i64 = 1 << 17;
    let name_of = |v: &Option<Object>| {
        v.as_ref()
            .and_then(|v| v.as_name().ok())
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .filter(|n| n != "Off")
    };
    let (kind, value) = match f.ft.as_deref()? {
        b"Tx" => ("text", text(doc, f.v.as_ref()).map_or(Json::Null, Json::String)),
        b"Btn" if f.ff & PUSH != 0 => return None,
        b"Btn" if f.ff & RADIO != 0 => ("radio", name_of(&f.v).map_or(Json::Null, Json::String)),
        b"Btn" => ("checkbox", Json::Bool(name_of(&f.v).is_some())),
        b"Ch" => {
            let chosen: Vec<String> = match &f.v {
                Some(Object::Array(a)) => a.iter().filter_map(|o| text(doc, Some(o))).collect(),
                v => text(doc, v.as_ref()).into_iter().collect(),
            };
            if f.ff & COMBO != 0 {
                ("choice", chosen.into_iter().next().map_or(Json::Null, Json::String))
            } else {
                ("list", Json::Array(chosen.into_iter().map(Json::String).collect()))
            }
        }
        _ => return None,
    };
    Some(FormField {
        name: f.name.clone(),
        kind,
        value,
    })
}

/// A text value: a string, a name, or a stream of rich text (its content as text).
fn text(doc: &Document, v: Option<&Object>) -> Option<String> {
    let v = doc.dereference(v?).ok()?.1;
    match v {
        Object::String(..) => lopdf::decode_text_string(v).ok(),
        Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
        Object::Stream(s) => {
            let data = if s.dict.has(b"Filter") {
                s.decompressed_content_with_limit(MAX_STREAM).ok()?
            } else {
                s.content.clone()
            };
            Some(String::from_utf8_lossy(&data).into_owned())
        }
        _ => None,
    }
}

/// Reads the form of a file like the other actions: in a thread with its own stack, after
/// guard::open.
pub fn read_file(
    path: std::path::PathBuf,
    name: String,
    password: String,
    cancel: Cancel,
) -> Result<(Vec<FormField>, bool), String> {
    limits::with_stack(move || {
        let data = limits::read(&path, &name)?;
        let checked = guard::open(&data, &password, &name, &cancel)?;
        read_form(&checked.doc, &name)
    })
}

fn run(call: &Call, c: FormConfig) -> Result<FormOutput, Error> {
    let path = limits::resolve(&call.project_dir, &c.path)?;
    let (fields, xfa) = read_file(path, c.path.clone(), c.password, call.cancel().clone())?;
    if xfa {
        call.log.warn(format_args!(
            "{} also has XFA data; only the AcroForm fields are read",
            c.path
        ));
    }
    let values = fields.iter().map(|f| (f.name.clone(), f.value.clone())).collect();
    Ok(FormOutput { fields, values, xfa })
}

fn init(_ctx: &Context, input: &InitInput, c: FormRecordsConfig) -> InitResult {
    let mut problems = Vec::new();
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
            fields: input.input.fields.clone(),
            open: true,
        }),
        problems,
    }
}

fn run_records(s: &mut Stream, c: FormRecordsConfig) -> Result<(), Error> {
    while let Some(b) = s.next()? {
        let Some(from) = field_index(&b.fields, &c.field) else {
            return Err(format!("field {:?} is not in the incoming records", c.field).into());
        };
        let errors = error_fields(&b.fields);
        for row in b.rows {
            if s.is_cancelled() {
                return Err("the stream was cancelled".into());
            }
            let read = match &row[from] {
                Value::String(p) if !p.is_empty() => limits::resolve(&s.project_dir, p)
                    .and_then(|path| read_file(path, p.clone(), c.password.clone(), s.cancel().clone())),
                Value::Null | Value::String(_) => Err(format!("{} is empty", c.field)),
                _ => Err(format!("{} is not a text with a path", c.field)),
            };
            match read {
                Ok((form, _)) => {
                    let (fields, out) = record(&b.fields, &row, &form);
                    s.emit(TO_MAIN, &fields, &[out])?;
                }
                Err(e) => s.emit(TO_ERROR, &errors, &[error_row(&row, &e, &c.field)])?,
            }
        }
    }
    Ok(())
}

/// The incoming record with a field per form field (replacing one of the same name).
fn record(input: &[Field], row: &[Value], form: &[FormField]) -> (Vec<Field>, Row) {
    let mut fields = input.to_vec();
    let mut out = row.to_vec();
    for f in form {
        let (typ, value) = match &f.value {
            Json::Null => (
                if f.kind == "checkbox" {
                    types::BOOL
                } else {
                    types::STRING
                },
                Value::Null,
            ),
            Json::Bool(b) => (types::BOOL, Value::Bool(*b)),
            Json::String(t) => (types::STRING, Value::String(t.clone())),
            v => (types::JSON, Value::Json(v.clone())),
        };
        match field_index(&fields, &f.name) {
            Some(i) => {
                fields[i].type_ = typ.to_string();
                out[i] = value;
            }
            None => {
                fields.push(Field::new(&f.name, typ));
                out.push(value);
            }
        }
    }
    (fields, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_replace_and_add() {
        let input = [Field::new("path", "string"), Field::new("name", "int")];
        let row = vec![Value::String("a.pdf".into()), Value::Int(1)];
        let form = [
            FormField {
                name: "name".into(),
                kind: "text",
                value: Json::String("Ada".into()),
            },
            FormField {
                name: "paid".into(),
                kind: "checkbox",
                value: Json::Bool(true),
            },
            FormField {
                name: "items".into(),
                kind: "list",
                value: serde_json::json!(["a"]),
            },
            FormField {
                name: "way".into(),
                kind: "radio",
                value: Json::Null,
            },
        ];
        let (fields, out) = record(&input, &row, &form);
        let names: Vec<(&str, &str)> = fields.iter().map(|f| (f.name.as_str(), f.type_.as_str())).collect();
        assert_eq!(
            names,
            [
                ("path", "string"),
                ("name", "string"),
                ("paid", "bool"),
                ("items", "json"),
                ("way", "string")
            ]
        );
        assert_eq!(out[1], Value::String("Ada".into()));
        assert_eq!(out[4], Value::Null);
    }
}
