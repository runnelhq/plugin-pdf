//! Flattening a form: the appearance of every widget becomes part of the page content, the
//! widgets and the form are removed. The values stay visible and readable as text.

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::assemble::inherit;
use crate::stamp::add_resource;

const HIDDEN: i64 = 1 << 1;
const NO_VIEW: i64 = 1 << 5;

/// Draws the widgets into their pages and removes them and the AcroForm; returns how many
/// widgets were drawn.
pub fn flatten(doc: &mut Document) -> Result<usize, String> {
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut drawn = 0;
    let mut begin = None;
    for page in pages {
        let annots: Vec<Object> = inherit(doc, page)
            .get(b"Annots")
            .ok()
            .and_then(|a| doc.dereference(a).ok())
            .and_then(|(_, a)| a.as_array().ok().cloned())
            .unwrap_or_default();
        let mut resources = inherit(doc, page)
            .get(b"Resources")
            .ok()
            .and_then(|r| doc.dereference(r).ok())
            .and_then(|(_, r)| r.as_dict().ok().cloned())
            .unwrap_or_default();
        let (mut keep, mut ops) = (Vec::new(), String::new());
        for a in annots {
            let widget = doc
                .dereference(&a)
                .ok()
                .and_then(|(_, w)| w.as_dict().ok())
                .filter(|w| {
                    w.get(b"Subtype")
                        .and_then(Object::as_name)
                        .is_ok_and(|s| s == b"Widget")
                });
            let Some(widget) = widget else {
                keep.push(a);
                continue;
            };
            let flags = widget.get(b"F").and_then(Object::as_i64).unwrap_or(0);
            if flags & (HIDDEN | NO_VIEW) != 0 {
                continue;
            }
            if let Some((ap, cm)) = placement(doc, widget) {
                if let Ok(s) = doc.get_object_mut(ap).and_then(Object::as_stream_mut) {
                    s.dict.set("Type", Object::Name(b"XObject".to_vec()));
                    s.dict.set("Subtype", Object::Name(b"Form".to_vec()));
                }
                let name = add_resource(doc, &mut resources, b"XObject", ap, "RnField");
                let cm: Vec<String> = cm.iter().map(|v| format!("{v:.4}")).collect();
                ops += &format!("q {} cm /{} Do Q\n", cm.join(" "), String::from_utf8_lossy(&name));
                drawn += 1;
            }
        }
        let p = doc
            .get_dictionary_mut(page)
            .map_err(|_| "a page cannot be read".to_string())?;
        if keep.is_empty() {
            p.remove(b"Annots");
        } else {
            p.set("Annots", Object::Array(keep));
        }
        if ops.is_empty() {
            continue;
        }
        let old: Vec<Object> = match p.get(b"Contents") {
            Ok(Object::Array(a)) => a.clone(),
            Ok(o) => vec![o.clone()],
            Err(_) => Vec::new(),
        };
        let begin = *begin.get_or_insert_with(|| doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec())));
        let fields = doc.add_object(Stream::new(Dictionary::new(), format!("Q\n{ops}").into_bytes()));
        let mut contents = vec![Object::Reference(begin)];
        contents.extend(old);
        contents.push(Object::Reference(fields));
        let p = doc
            .get_dictionary_mut(page)
            .map_err(|_| "a page cannot be read".to_string())?;
        p.set("Contents", Object::Array(contents));
        p.set("Resources", Object::Dictionary(resources));
    }
    if let Ok(root) = doc.catalog_mut() {
        root.remove(b"AcroForm");
    }
    doc.prune_objects();
    Ok(drawn)
}

/// The normal appearance of a widget (for its state) and the matrix that puts it on its Rect,
/// as in the PDF specification (12.5.5): the BBox, turned by Matrix, fitted to Rect.
fn placement(doc: &Document, widget: &Dictionary) -> Option<(ObjectId, [f64; 6])> {
    let n = doc
        .dereference(widget.get(b"AP").ok()?)
        .ok()?
        .1
        .as_dict()
        .ok()?
        .get(b"N")
        .ok()?;
    let ap = match n {
        Object::Reference(id) if doc.get_object(*id).ok()?.as_dict().is_err() => *id,
        n => {
            let states = doc.dereference(n).ok()?.1.as_dict().ok()?;
            let state = widget.get(b"AS").and_then(Object::as_name).ok()?;
            states.get(state).ok()?.as_reference().ok()?
        }
    };
    let stream = doc.get_object(ap).ok()?.as_stream().ok()?;
    let numbers = |o: &Object| -> Option<Vec<f64>> {
        let a = doc.dereference(o).ok()?.1.as_array().ok()?;
        Some(a.iter().filter_map(|v| v.as_float().ok()).map(f64::from).collect())
    };
    let rect = numbers(widget.get(b"Rect").ok()?).filter(|r| r.len() == 4)?;
    let bbox = numbers(stream.dict.get(b"BBox").ok()?).filter(|b| b.len() == 4)?;
    let m = stream
        .dict
        .get(b"Matrix")
        .ok()
        .and_then(numbers)
        .filter(|m| m.len() == 6)
        .unwrap_or_else(|| vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let corners = [
        (bbox[0], bbox[1]),
        (bbox[2], bbox[1]),
        (bbox[0], bbox[3]),
        (bbox[2], bbox[3]),
    ];
    let turned: Vec<(f64, f64)> = corners
        .iter()
        .map(|(x, y)| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]))
        .collect();
    let fold =
        |f: fn(f64, f64) -> f64, start: f64, pick: fn(&(f64, f64)) -> f64| turned.iter().map(pick).fold(start, f);
    let (x0, x1) = (fold(f64::min, f64::MAX, |p| p.0), fold(f64::max, f64::MIN, |p| p.0));
    let (y0, y1) = (fold(f64::min, f64::MAX, |p| p.1), fold(f64::max, f64::MIN, |p| p.1));
    let (rx0, ry0) = (rect[0].min(rect[2]), rect[1].min(rect[3]));
    let (rw, rh) = ((rect[2] - rect[0]).abs(), (rect[3] - rect[1]).abs());
    if x1 - x0 < 1e-6 || y1 - y0 < 1e-6 || rw < 1e-6 || rh < 1e-6 {
        return None;
    }
    let (sx, sy) = (rw / (x1 - x0), rh / (y1 - y0));
    Some((ap, [sx, 0.0, 0.0, sy, rx0 - x0 * sx, ry0 - y0 * sy]))
}
