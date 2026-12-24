//! pdf.stamp: text in a standard or an embedded font, or a PNG/JPEG image on pages, over or under the content,
//! placed in the reading direction of each page (also when it is rotated).

use std::f64::consts::PI;

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use runnel_plugin::{Action, Call, Config, Error, OutputField, Reference, category};
use serde::{Deserialize, Serialize};

use crate::assemble::inherit;
use crate::fontfile::{self, FontFile};
use crate::fonts::{self, Standard};
use crate::image;
use crate::limits;
use crate::pages::Pages;
use crate::protect::rewrite;

#[derive(Debug, Clone, Deserialize, Config)]
#[serde(default, rename_all = "camelCase")]
pub struct StampConfig {
    /// PDF file, relative to the project folder or absolute
    #[runnel(path, required, example = "in/invoice.pdf")]
    pub path: String,
    /// Password to open the file; empty for files without one. The new file keeps the encryption
    #[runnel(format = "runnel-secret")]
    pub password: String,
    /// Text of the stamp, lines separated by line breaks; or image
    #[runnel(format = "runnel-text", example = "Paid on {{ formatDate(now(), 'dd.MM.yyyy') }}")]
    pub text: String,
    /// PNG or JPEG image as the stamp, relative to the project folder or absolute; or text
    #[runnel(path, example = "assets/logo.png")]
    pub image: String,
    /// Font of the text: one every viewer has, with the characters of Western European languages
    #[runnel(
        values = "helvetica|helvetica-bold|times|times-bold|courier|courier-bold",
        default = "helvetica"
    )]
    pub font: String,
    /// TrueType or OpenType font file instead of font, relative to the project folder or absolute;
    /// embedded, for every character it has
    #[runnel(path, example = "assets/NotoSans-Regular.ttf")]
    pub font_file: String,
    /// Size of the text in points
    #[runnel(default = "24")]
    pub size: f64,
    /// Colour of the text, e.g. #c00000
    #[runnel(default = "#000000")]
    pub color: String,
    /// Opacity from 0 (invisible) to 1
    #[runnel(default = "1")]
    pub opacity: f64,
    /// Degrees to turn the stamp counterclockwise, e.g. 45 for a diagonal from bottom left to top right
    pub rotate: f64,
    /// Where on the page
    #[runnel(
        values = "center|top|bottom|left|right|top-left|top-right|bottom-left|bottom-right",
        default = "center"
    )]
    pub position: String,
    /// Distance to the edge of the page in points (not for center)
    #[runnel(default = "36")]
    pub margin: f64,
    /// Width of the image in points (72 per inch); 0: from height, or 96 pixels per inch
    pub width: f64,
    /// Height of the image in points; 0: from width, or 96 pixels per inch
    pub height: f64,
    /// Pages to stamp, e.g. 1 or 2-; empty: all
    #[runnel(example = "1")]
    pub pages: String,
    /// Over the content, or under it like a watermark (hidden where the page paints a background)
    #[runnel(values = "over|under", default = "over")]
    pub layer: String,
    /// The new PDF file, relative to the project folder or absolute; may be path to change the file itself
    #[runnel(path, required, example = "out/invoice.pdf")]
    pub output: String,
    /// If output exists: replace it, or fail before anything is written
    #[runnel(values = "replace|fail", default = "fail")]
    pub if_exists: String,
}

impl Default for StampConfig {
    fn default() -> Self {
        StampConfig {
            path: String::new(),
            password: String::new(),
            text: String::new(),
            image: String::new(),
            font: "helvetica".into(),
            font_file: String::new(),
            size: 24.0,
            color: "#000000".into(),
            opacity: 1.0,
            rotate: 0.0,
            position: "center".into(),
            margin: 36.0,
            width: 0.0,
            height: 0.0,
            pages: String::new(),
            layer: "over".into(),
            output: String::new(),
            if_exists: "fail".into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StampOutput {
    pub path: String,
    pub page_count: usize,
    pub stamped: usize,
}

pub fn action() -> Action<StampConfig> {
    let out = |path: &str, typ: &str, doc: &str| OutputField::new(path, typ, doc);
    Action::new("pdf.stamp", "Stamp PDF", "Puts a text or an image on the pages of a PDF, as a stamp or watermark", run)
        .category(category::FILES)
        .example("type: pdf.stamp\nwith:\n  path: in/invoice.pdf\n  text: \"PAID {{ formatDate(now(), 'dd.MM.yyyy') }}\"\n  font: helvetica-bold\n  color: \"#c00000\"\n  rotate: 15\n  position: top-right\n  pages: \"1\"\n  output: out/invoice.pdf\n")
        .reference(
            Reference::new()
                .output(out("output.path", "string", "Path of the new file as given in output"))
                .output(out("output.pageCount", "integer", "Number of pages of the new file"))
                .output(out("output.stamped", "integer", "Number of pages stamped"))
                .errors("Fails when the file, the image or the font file does not exist, is not a PDF, not a PNG or JPEG image or not a TrueType or OpenType font that may be embedded, is damaged, needs a password that is missing or wrong, or exceeds a limit; when not exactly one of text and image is set, the text has a character the font does not have, a value is out of range or pages names a page the file does not have; and with ifExists: fail (the default) when output exists. Nothing is written then.")
                .limit("Files up to 200 MB, checked like in pdf.info; the rest of the file is kept, an encrypted file stays encrypted with the same passwords.")
                .limit("The standard fonts have the characters of Windows-1252 (Western European languages, € and –); for others set fontFile. Size between 1 and 1,000 points.")
                .limit("Font files up to 20 MB, embedded whole; no font collections (.ttc) and no variable fonts with CFF2 outlines.")
                .limit("Images up to 50 MB and 25,000,000 pixels (e.g. 5000 × 5000); PNG without interlacing, JPEG in grey, RGB or CMYK."),
        )
}

/// What is drawn: lines of text (the codes of the font and the width per 1000 of the size), or an
/// image with its size in points.
enum Mark {
    Text {
        lines: Vec<(Vec<u8>, f64)>,
        font: TextFont,
    },
    Image {
        img: Box<image::Image>,
        width: f64,
        height: f64,
    },
}

enum TextFont {
    Standard(Standard),
    File(Box<FontFile>),
}

fn run(call: &Call, c: StampConfig) -> Result<StampOutput, Error> {
    // fonts and images from outside are read in the thread that catches panics
    let (dir, config) = (call.project_dir.clone(), c.clone());
    let stamp = limits::with_stack(move || prepare(&dir, &config))?;
    let standard = matches!(
        stamp.mark,
        Mark::Text {
            font: TextFont::Standard(_),
            ..
        }
    );
    let (written, (stamped, pdfa)) = rewrite(call, (&c.path, &c.password, &c.output, &c.if_exists), move |doc, _| {
        let pdfa = crate::info::is_pdfa(doc);
        let state = doc.encryption_state.clone();
        let stamped = stamp.apply(doc)?;
        if let Some(state) = state {
            doc.encrypt(&state)
                .map_err(|_| "cannot encrypt the file again".to_string())?;
        }
        Ok((stamped, pdfa))
    })?;
    if pdfa && standard && stamped > 0 {
        call.log.warn(format_args!(
            "{} is PDF/A, which needs embedded fonts; the standard font of the stamp is not embedded, so {} is no longer PDF/A",
            c.path, c.output
        ));
    }
    Ok(StampOutput {
        path: written.path,
        page_count: written.page_count,
        stamped,
    })
}

/// A checked stamp, ready to put on documents.
pub struct Stamp {
    mark: Mark,
    style: Style,
    selection: Pages,
}

impl Stamp {
    /// Puts the stamp on the selected pages and returns how many pages got it.
    pub fn apply(&self, doc: &mut Document) -> Result<usize, String> {
        stamp(doc, &self.mark, &self.style, &self.selection)
    }
}

/// Checks the configuration and reads the image, if any (relative to the project folder).
pub fn prepare(project_dir: &str, c: &StampConfig) -> Result<Stamp, String> {
    let mark = mark(project_dir, c)?;
    let color = parse_color(&c.color)?;
    if !(0.0..=1.0).contains(&c.opacity) {
        return Err(format!("opacity must be between 0 and 1, not {}", c.opacity));
    }
    if !matches!(c.layer.as_str(), "over" | "under") {
        return Err(format!("layer must be over or under, not {:?}", c.layer));
    }
    let style = Style {
        color,
        opacity: c.opacity,
        rotate: c.rotate,
        anchor: anchor(&c.position)?,
        margin: c.margin.max(0.0),
        size: c.size,
        under: c.layer == "under",
    };
    Ok(Stamp {
        mark,
        style,
        selection: Pages::parse(&c.pages)?,
    })
}

fn mark(project_dir: &str, c: &StampConfig) -> Result<Mark, String> {
    match (c.text.trim().is_empty(), c.image.trim().is_empty()) {
        (false, true) => {
            if !(1.0..=1000.0).contains(&c.size) {
                return Err(format!("size must be between 1 and 1000, not {}", c.size));
            }
            if !c.font_file.trim().is_empty() {
                let path = limits::resolve(project_dir, &c.font_file)?;
                let data = read_file(&path, &c.font_file, fontfile::MAX_BYTES)?;
                let mut font = FontFile::read(data, &c.font_file)?;
                let lines = c.text.lines().map(|l| font.encode(l)).collect::<Result<_, _>>()?;
                return Ok(Mark::Text {
                    lines,
                    font: TextFont::File(Box::new(font)),
                });
            }
            let font = fonts::standard(&c.font)
                .ok_or_else(|| format!("font {:?} is not one of the standard fonts", c.font))?;
            let lines = c
                .text
                .lines()
                .map(|l| {
                    let codes = l
                        .chars()
                        .map(|ch| {
                            fonts::win_ansi(ch).ok_or_else(|| {
                                format!("text: the standard fonts do not have the character {ch:?}; set fontFile")
                            })
                        })
                        .collect::<Result<Vec<u8>, String>>()?;
                    let width = codes.iter().map(|c| f64::from(font.width(*c))).sum();
                    Ok((codes, width))
                })
                .collect::<Result<_, String>>()?;
            Ok(Mark::Text {
                lines,
                font: TextFont::Standard(font),
            })
        }
        (true, false) => {
            let path = limits::resolve(project_dir, &c.image)?;
            let data = read_file(&path, &c.image, 50 * 1024 * 1024)?;
            let img = image::read(&data, &c.image)?;
            let (pw, ph) = (f64::from(img.width) * 0.75, f64::from(img.height) * 0.75);
            let (width, height) = match (c.width > 0.0, c.height > 0.0) {
                (true, true) => (c.width, c.height),
                (true, false) => (c.width, c.width * ph / pw),
                (false, true) => (c.height * pw / ph, c.height),
                _ => (pw, ph),
            };
            Ok(Mark::Image {
                img: Box::new(img),
                width,
                height,
            })
        }
        (false, false) => Err("set text or image, not both".into()),
        (true, true) => Err("set text or image".into()),
    }
}

/// Reads a file of the project of at most `max` bytes.
fn read_file(path: &std::path::Path, name: &str, max: u64) -> Result<Vec<u8>, String> {
    let len = std::fs::metadata(path)
        .map_err(|_| format!("cannot read {name}: file not found"))?
        .len();
    if len > max {
        return Err(format!(
            "{name} is too large ({}, at most {})",
            limits::size(len),
            limits::size(max)
        ));
    }
    std::fs::read(path).map_err(|_| format!("cannot read {name}"))
}

fn parse_color(s: &str) -> Result<[f64; 3], String> {
    let hex = s.trim().trim_start_matches('#');
    let channel = |i: usize| u8::from_str_radix(hex.get(i..i + 2).unwrap_or("x"), 16).ok();
    match (hex.len(), channel(0), channel(2), channel(4)) {
        (6, Some(r), Some(g), Some(b)) => Ok([r, g, b].map(|v| f64::from(v) / 255.0)),
        _ => Err(format!("color must be like #c00000, not {s:?}")),
    }
}

/// Horizontal and vertical place: -1 left/bottom, 0 middle, 1 right/top.
fn anchor(position: &str) -> Result<(i8, i8), String> {
    Ok(match position {
        "center" => (0, 0),
        "top" => (0, 1),
        "bottom" => (0, -1),
        "left" => (-1, 0),
        "right" => (1, 0),
        "top-left" => (-1, 1),
        "top-right" => (1, 1),
        "bottom-left" => (-1, -1),
        "bottom-right" => (1, -1),
        p => {
            return Err(format!(
                "position {p:?} is not one of center, top, bottom, left, right, top-left, top-right, bottom-left, bottom-right"
            ));
        }
    })
}

struct Style {
    color: [f64; 3],
    opacity: f64,
    rotate: f64,
    anchor: (i8, i8),
    margin: f64,
    size: f64,
    under: bool,
}

/// The shared objects of the stamp: font or image, and the graphics state for the opacity.
struct Shared {
    font: Option<ObjectId>,
    image: Option<ObjectId>,
    state: ObjectId,
}

fn stamp(doc: &mut Document, mark: &Mark, style: &Style, selection: &Pages) -> Result<usize, String> {
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let wanted = selection.list(pages.len())?;
    let state = doc.add_object(Dictionary::from_iter([
        ("Type", Object::Name(b"ExtGState".to_vec())),
        ("ca", Object::Real(style.opacity)),
        ("CA", Object::Real(style.opacity)),
    ]));
    let mut shared = Shared {
        font: None,
        image: None,
        state,
    };
    match mark {
        Mark::Text {
            font: TextFont::Standard(font),
            ..
        } => {
            shared.font = Some(doc.add_object(Dictionary::from_iter([
                ("Type", Object::Name(b"Font".to_vec())),
                ("Subtype", Object::Name(b"Type1".to_vec())),
                ("BaseFont", Object::Name(font.base.as_bytes().to_vec())),
                ("Encoding", Object::Name(b"WinAnsiEncoding".to_vec())),
            ])));
        }
        Mark::Text {
            font: TextFont::File(font),
            ..
        } => {
            let id = doc.new_object_id();
            font.add_to(doc, id)?;
            shared.font = Some(id);
        }
        Mark::Image { img, .. } => {
            let mut image = img.image.clone();
            if let Some(alpha) = &img.alpha {
                let mask = doc.add_object(alpha.clone());
                image.dict.set("SMask", mask);
            }
            shared.image = Some(doc.add_object(image));
        }
    }
    let begin = doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let mut done = std::collections::HashSet::new();
    for n in wanted {
        let id = pages[n - 1];
        if !done.insert(id) {
            continue;
        }
        stamp_page(doc, id, mark, style, &shared, begin)?;
    }
    Ok(done.len())
}

fn stamp_page(
    doc: &mut Document,
    id: ObjectId,
    mark: &Mark,
    style: &Style,
    shared: &Shared,
    begin: ObjectId,
) -> Result<(), String> {
    let full = inherit(doc, id);
    let page_box = full
        .get(b"CropBox")
        .or_else(|_| full.get(b"MediaBox"))
        .ok()
        .and_then(|b| doc.dereference(b).ok())
        .and_then(|(_, b)| b.as_array().ok())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_float().ok())
                .map(f64::from)
                .collect::<Vec<_>>()
        })
        .filter(|a| a.len() == 4)
        .unwrap_or_else(|| vec![0.0, 0.0, 612.0, 792.0]);
    let (x0, y0) = (page_box[0].min(page_box[2]), page_box[1].min(page_box[3]));
    let (w, h) = ((page_box[2] - page_box[0]).abs(), (page_box[3] - page_box[1]).abs());
    let turn = full
        .get(b"Rotate")
        .and_then(Object::as_i64)
        .unwrap_or(0)
        .rem_euclid(360);
    // from the page as it is shown to the coordinates of the page
    let (vw, vh, m) = match turn {
        90 => (h, w, [0.0, 1.0, -1.0, 0.0, x0 + w, y0]),
        180 => (w, h, [-1.0, 0.0, 0.0, -1.0, x0 + w, y0 + h]),
        270 => (h, w, [0.0, -1.0, 1.0, 0.0, x0, y0 + h]),
        _ => (w, h, [1.0, 0.0, 0.0, 1.0, x0, y0]),
    };
    let ops = draw(doc, id, mark, style, shared, (vw, vh), m)?;
    let content = Content { operations: ops }
        .encode()
        .map_err(|_| "cannot write the stamp".to_string())?;
    let stream = doc.add_object(Stream::new(Dictionary::new(), content));
    let page = doc
        .get_dictionary_mut(id)
        .map_err(|_| "a page cannot be read".to_string())?;
    let old: Vec<Object> = match page.get(b"Contents") {
        Ok(Object::Array(a)) => a.clone(),
        Ok(o) => vec![o.clone()],
        Err(_) => Vec::new(),
    };
    let mut contents = Vec::with_capacity(old.len() + 2);
    if style.under {
        contents.push(Object::Reference(stream));
        contents.extend(old);
    } else {
        contents.push(Object::Reference(begin));
        contents.extend(old);
        contents.push(Object::Reference(stream));
    }
    page.set("Contents", Object::Array(contents));
    Ok(())
}

/// Adds the resources of the stamp to the page (as its own copy) and returns the operators.
fn draw(
    doc: &mut Document,
    id: ObjectId,
    mark: &Mark,
    style: &Style,
    shared: &Shared,
    (vw, vh): (f64, f64),
    m: [f64; 6],
) -> Result<Vec<Operation>, String> {
    let mut resources = inherit(doc, id)
        .get(b"Resources")
        .ok()
        .and_then(|r| doc.dereference(r).ok())
        .and_then(|(_, r)| r.as_dict().ok().cloned())
        .unwrap_or_default();
    let gs = add_resource(doc, &mut resources, b"ExtGState", shared.state, "RnStamp");
    let (bw, bh) = match mark {
        Mark::Text { lines, .. } => {
            let widest = lines.iter().map(|l| l.1 * style.size / 1000.0).fold(0.0, f64::max);
            (widest, style.size * (1.2 * (lines.len().max(1) as f64 - 1.0) + 1.0))
        }
        Mark::Image { width, height, .. } => (*width, *height),
    };
    // the box around the turned stamp decides how far it is from the edges
    let (sin, cos) = (style.rotate * PI / 180.0).sin_cos();
    let (rw, rh) = (bw * cos.abs() + bh * sin.abs(), bw * sin.abs() + bh * cos.abs());
    let place = |a: i8, extent: f64, own: f64| match a {
        -1 => style.margin + own / 2.0,
        1 => extent - style.margin - own / 2.0,
        _ => extent / 2.0,
    };
    let (cx, cy) = (place(style.anchor.0, vw, rw), place(style.anchor.1, vh, rh));
    let real = number;
    let mut ops = vec![
        Operation::new("q", vec![]),
        Operation::new("cm", m.iter().map(|v| real(*v)).collect()),
        Operation::new(
            "cm",
            vec![real(cos), real(sin), real(-sin), real(cos), real(cx), real(cy)],
        ),
        Operation::new("gs", vec![Object::Name(gs)]),
    ];
    match mark {
        Mark::Text { lines, font } => {
            let format = match font {
                TextFont::Standard(_) => StringFormat::Literal,
                TextFont::File(_) => StringFormat::Hexadecimal,
            };
            let f = add_resource(doc, &mut resources, b"Font", shared.font.unwrap_or_default(), "RnStamp");
            let [r, g, b] = style.color;
            ops.push(Operation::new("rg", vec![real(r), real(g), real(b)]));
            ops.push(Operation::new("BT", vec![]));
            ops.push(Operation::new("Tf", vec![Object::Name(f), real(style.size)]));
            for (i, (line, width)) in lines.iter().enumerate() {
                let lw = width * style.size / 1000.0;
                let x = match style.anchor.0 {
                    -1 => -bw / 2.0,
                    1 => bw / 2.0 - lw,
                    _ => -lw / 2.0,
                };
                let y = bh / 2.0 - style.size * 0.75 - i as f64 * style.size * 1.2;
                ops.push(Operation::new(
                    "Tm",
                    vec![real(1.0), real(0.0), real(0.0), real(1.0), real(x), real(y)],
                ));
                ops.push(Operation::new("Tj", vec![Object::String(line.clone(), format)]));
            }
            ops.push(Operation::new("ET", vec![]));
        }
        Mark::Image { width, height, .. } => {
            let x = add_resource(
                doc,
                &mut resources,
                b"XObject",
                shared.image.unwrap_or_default(),
                "RnStamp",
            );
            ops.push(Operation::new(
                "cm",
                vec![
                    real(*width),
                    real(0.0),
                    real(0.0),
                    real(*height),
                    real(-width / 2.0),
                    real(-height / 2.0),
                ],
            ));
            ops.push(Operation::new("Do", vec![Object::Name(x)]));
        }
    }
    ops.push(Operation::new("Q", vec![]));
    let page = doc
        .get_dictionary_mut(id)
        .map_err(|_| "a page cannot be read".to_string())?;
    page.set("Resources", Object::Dictionary(resources));
    Ok(ops)
}

/// A number for the content stream: whole numbers without a decimal point, the rest to 4 places.
fn number(v: f64) -> Object {
    let v = (v * 10000.0).round() / 10000.0;
    if v.fract() == 0.0 && v.abs() < 1e9 {
        Object::Integer(v as i64)
    } else {
        Object::Real(v)
    }
}

/// Adds the object under a free name to a kind of resources (Font, XObject …) and returns the name.
pub(crate) fn add_resource(
    doc: &Document,
    resources: &mut Dictionary,
    kind: &[u8],
    id: ObjectId,
    prefix: &str,
) -> Vec<u8> {
    let mut sub = resources
        .get(kind)
        .ok()
        .and_then(|o| doc.dereference(o).ok())
        .and_then(|(_, o)| o.as_dict().ok().cloned())
        .unwrap_or_default();
    let mut name = prefix.as_bytes().to_vec();
    let mut i = 1;
    while sub.has(&name) && sub.get(&name).and_then(Object::as_reference).ok() != Some(id) {
        name = format!("{prefix}{i}").into_bytes();
        i += 1;
    }
    sub.set(name.clone(), Object::Reference(id));
    resources.set(kind.to_vec(), Object::Dictionary(sub));
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_and_widths() {
        assert_eq!(parse_color("#FF0080").unwrap(), [1.0, 0.0, 128.0 / 255.0]);
        assert_eq!(parse_color("000000").unwrap(), [0.0; 3]);
        for bad in ["red", "#fff", "#gg0000", "#c000000"] {
            assert!(parse_color(bad).is_err(), "{bad}");
        }
        let width = |font: &str, text: &str| {
            let font = fonts::standard(font).unwrap();
            text.chars()
                .map(|c| f64::from(font.width(fonts::win_ansi(c).unwrap())))
                .sum::<f64>()
                / 100.0
        };
        // values from reportlab
        assert!((width("helvetica", "Bezahlt €") - 41.69).abs() < 0.001);
        assert!((width("times", "Bezahlt €") - 38.05).abs() < 0.001);
        assert_eq!(fonts::standard("courier").unwrap().width(b'i'), 600);
        assert_eq!(fonts::win_ansi('ő'), None);
        assert_eq!(fonts::win_ansi('–'), Some(0x96));
    }
}
