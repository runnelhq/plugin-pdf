//! A new document from pages of checked documents (pdf.merge, pdf.split, pdf.pages): the
//! pages in the chosen order with their inherited attributes, the form fields of these pages
//! (top-level names made unique), bookmarks if wanted, the document information of the first
//! source. Everything else of the catalog (bookmarks, named destinations, JavaScript,
//! structure) is not taken over.

use std::collections::{HashMap, HashSet};

use lopdf::{Bookmark, Dictionary, Document, Object, ObjectId};

use crate::info::{dict_at, refs};
use crate::limits::{MAX_OBJECTS, MAX_PAGES};

/// Attributes a page inherits from the page tree.
const INHERITED: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// A page of the result: source, page number from 1, degrees to turn clockwise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pick {
    pub source: usize,
    pub page: usize,
    pub rotate: i64,
}

/// The result and the form fields renamed because of a name already used.
pub struct Assembled {
    pub doc: Document,
    pub renamed: Vec<String>,
}

/// One source after moving its objects into the result.
struct Moved {
    name: String,
    pages: Vec<Option<ObjectId>>,
    acroform: Option<Dictionary>,
}

/// Builds the result; `bookmarks` are titles for picks (index into picks).
pub fn assemble(
    sources: Vec<(String, Document)>,
    picks: &[Pick],
    bookmarks: &[(usize, String)],
) -> Result<Assembled, String> {
    if picks.len() > MAX_PAGES {
        return Err(format!("the result would have more than {MAX_PAGES} pages"));
    }
    if sources.iter().map(|(_, d)| d.objects.len()).sum::<usize>() > MAX_OBJECTS {
        return Err(format!("the files have more than {MAX_OBJECTS} objects together"));
    }
    let version = sources
        .iter()
        .map(|(_, d)| d.version.clone())
        .max()
        .unwrap_or_else(|| "1.7".into());
    let mut out = Document::with_version(version);
    let mut info = None;
    let mut moved = Vec::new();
    let mut tree_nodes = Vec::new();
    for (name, mut src) in sources {
        let before: Vec<ObjectId> = src.get_pages().into_values().collect();
        let map = renumber(&mut src, out.max_id + 1);
        let pages: Vec<Option<ObjectId>> = before.iter().map(|id| map.get(id).copied()).collect();
        let catalog = src.catalog().ok();
        let acroform = catalog.and_then(|c| dict_at(&src, c, b"AcroForm")).cloned();
        if info.is_none() {
            info = src.trailer.get(b"Info").ok().cloned();
        }
        // The page objects, resolved with what they inherit, replace the originals.
        let resolved: Vec<(ObjectId, Dictionary)> =
            pages.iter().flatten().map(|id| (*id, inherit(&src, *id))).collect();
        for (id, obj) in &src.objects {
            if type_is(obj, b"Pages") || type_is(obj, b"Catalog") {
                tree_nodes.push(*id);
            }
        }
        for (id, d) in resolved {
            src.objects.insert(id, Object::Dictionary(d));
        }
        out.max_id = out.max_id.max(src.max_id);
        out.objects.append(&mut src.objects);
        moved.push(Moved { name, pages, acroform });
    }
    let root_pages = out.new_object_id();
    let mut kids = Vec::with_capacity(picks.len());
    let mut originals: HashMap<ObjectId, Dictionary> = HashMap::new();
    for p in picks {
        let id = moved[p.source]
            .pages
            .get(p.page.wrapping_sub(1))
            .copied()
            .flatten()
            .filter(|id| out.get_dictionary(*id).is_ok())
            .ok_or_else(|| {
                format!(
                    "{}: page {} cannot be read; the file is damaged",
                    moved[p.source].name, p.page
                )
            })?;
        let first = !originals.contains_key(&id);
        if first {
            originals.insert(id, out.get_dictionary(id).cloned().unwrap_or_default());
        }
        let mut page = originals[&id].clone();
        page.set("Parent", root_pages);
        let turned = page.get(b"Rotate").and_then(Object::as_i64).unwrap_or(0) + p.rotate;
        if turned.rem_euclid(360) == 0 {
            page.remove(b"Rotate");
        } else {
            page.set("Rotate", turned.rem_euclid(360));
        }
        // A page used twice becomes a copy; its content streams are shared.
        let target = if first { id } else { out.new_object_id() };
        out.objects.insert(target, Object::Dictionary(page));
        kids.push(target);
    }
    // Pages not taken, the old page trees and catalogs go; links to them go nowhere.
    let kept: HashSet<ObjectId> = kids.iter().copied().collect();
    for m in &moved {
        for id in m.pages.iter().flatten() {
            if !kept.contains(id) {
                out.objects.remove(id);
            }
        }
    }
    for id in tree_nodes {
        out.objects.remove(&id);
    }
    let count = kids.len() as i64;
    out.objects.insert(
        root_pages,
        Object::Dictionary(Dictionary::from_iter([
            ("Type", Object::Name(b"Pages".to_vec())),
            (
                "Kids",
                Object::Array(kids.iter().map(|k| Object::Reference(*k)).collect()),
            ),
            ("Count", Object::Integer(count)),
        ])),
    );
    let mut catalog = Dictionary::from_iter([
        ("Type", Object::Name(b"Catalog".to_vec())),
        ("Pages", Object::Reference(root_pages)),
    ]);
    let (acroform, renamed) = forms(&mut out, &moved, picks, &kids);
    if let Some(a) = acroform {
        catalog.set("AcroForm", Object::Dictionary(a));
    }
    for (i, title) in bookmarks {
        if let Some(k) = kids.get(*i) {
            out.add_bookmark(Bookmark::new(title.clone(), [0.0; 3], 0, *k), None);
        }
    }
    if let Some(outline) = out.build_outline() {
        catalog.set("Outlines", outline);
        catalog.set("PageMode", Object::Name(b"UseOutlines".to_vec()));
    }
    let catalog = out.add_object(catalog);
    out.trailer.set("Root", catalog);
    if let Some(i) = info.filter(|i| i.as_reference().map_or(true, |r| out.objects.contains_key(&r))) {
        out.trailer.set("Info", i);
    }
    out.prune_objects();
    Ok(Assembled { doc: out, renamed })
}

/// Numbers the objects from start on, in their order, generation 0; references to objects
/// that do not exist become null. Returns the new id of each old one.
fn renumber(doc: &mut Document, start: u32) -> HashMap<ObjectId, ObjectId> {
    let map: HashMap<ObjectId, ObjectId> = doc.objects.keys().zip(start..).map(|(old, n)| (*old, (n, 0))).collect();
    let objects = std::mem::take(&mut doc.objects);
    for (id, mut obj) in objects {
        remap(&mut obj, &map);
        doc.objects.insert(map[&id], obj);
    }
    for (_, v) in doc.trailer.iter_mut() {
        remap(v, &map);
    }
    doc.max_id = start - 1 + map.len() as u32;
    map
}

fn remap(o: &mut Object, map: &HashMap<ObjectId, ObjectId>) {
    match o {
        Object::Reference(r) => *o = map.get(r).map_or(Object::Null, |n| Object::Reference(*n)),
        Object::Array(a) => a.iter_mut().for_each(|x| remap(x, map)),
        Object::Dictionary(d) => d.iter_mut().for_each(|(_, x)| remap(x, map)),
        Object::Stream(s) => s.dict.iter_mut().for_each(|(_, x)| remap(x, map)),
        _ => {}
    }
}

fn type_is(o: &Object, t: &[u8]) -> bool {
    o.as_dict().and_then(|d| d.get(b"Type")).and_then(Object::as_name).ok() == Some(t)
}

/// The page with the attributes it inherits from its parents (at most 32 levels).
pub fn inherit(doc: &Document, id: ObjectId) -> Dictionary {
    let mut page = doc.get_dictionary(id).cloned().unwrap_or_default();
    let mut parent = page.get(b"Parent").and_then(Object::as_reference).ok();
    let mut seen = HashSet::new();
    while let Some(pid) = parent.filter(|p| seen.len() < 32 && seen.insert(*p)) {
        let Ok(node) = doc.get_dictionary(pid) else { break };
        for key in INHERITED {
            if !page.has(key) {
                if let Ok(v) = node.get(key) {
                    page.set(key.to_vec(), v.clone());
                }
            }
        }
        parent = node.get(b"Parent").and_then(Object::as_reference).ok();
    }
    page.remove(b"Parent");
    page
}

/// The AcroForm of the result: the fields of each source that have a widget on a page taken,
/// top-level names made unique across sources (name_2 and so on), the resources of the forms
/// joined; XFA data is left out.
fn forms(out: &mut Document, moved: &[Moved], picks: &[Pick], kids: &[ObjectId]) -> (Option<Dictionary>, Vec<String>) {
    let mut acro: Option<Dictionary> = None;
    let mut fields = Vec::new();
    let mut names: HashSet<String> = HashSet::new();
    let mut renamed = Vec::new();
    for (s, m) in moved.iter().enumerate() {
        let Some(form) = &m.acroform else { continue };
        let pages: HashSet<ObjectId> = picks
            .iter()
            .zip(kids)
            .filter(|(p, _)| p.source == s)
            .map(|(_, k)| *k)
            .collect();
        let mut widgets: HashSet<ObjectId> = pages.iter().flat_map(|k| annots(out, *k)).collect();
        // widgets that name a page taken with /P but are not in its Annots
        widgets.extend(out.objects.iter().filter_map(|(id, o)| {
            let p = o.as_dict().ok()?.get(b"P").ok()?.as_reference().ok()?;
            pages.contains(&p).then_some(*id)
        }));
        let mut seen = HashSet::new();
        let mine: Vec<ObjectId> = refs(form.get(b"Fields").ok())
            .into_iter()
            .filter(|f| keep_field(out, *f, &widgets, &mut seen, 0))
            .collect();
        if mine.is_empty() {
            continue;
        }
        let mut taken_here = HashSet::new();
        for f in &mine {
            rename(out, *f, s + 1, &names, &mut taken_here, &mut renamed);
        }
        names.extend(taken_here);
        fields.extend(mine);
        let resources = dict_at(out, form, b"DR").cloned();
        match &mut acro {
            None => {
                let mut a = form.clone();
                a.remove(b"XFA");
                a.remove(b"SigFlags");
                if let Some(dr) = resources {
                    a.set("DR", Object::Dictionary(dr));
                }
                acro = Some(a);
            }
            Some(a) => join_fonts(out, a, resources),
        }
    }
    let acro = acro.map(|mut a| {
        a.set(
            "Fields",
            Object::Array(fields.into_iter().map(Object::Reference).collect()),
        );
        a
    });
    (acro, renamed)
}

fn annots(doc: &Document, page: ObjectId) -> Vec<ObjectId> {
    let page = doc.get_dictionary(page).ok();
    let list = page
        .and_then(|p| p.get(b"Annots").ok())
        .and_then(|a| doc.dereference(a).ok())
        .map(|(_, a)| a.clone());
    refs(list.as_ref())
}

/// Whether a field has a widget among `widgets`; kids without one are taken out of Kids.
fn keep_field(
    doc: &mut Document,
    id: ObjectId,
    widgets: &HashSet<ObjectId>,
    seen: &mut HashSet<ObjectId>,
    depth: u32,
) -> bool {
    if depth > 32 || !seen.insert(id) {
        return false;
    }
    let Ok(field) = doc.get_dictionary(id) else {
        return false;
    };
    if !field.has(b"Kids") {
        return widgets.contains(&id);
    }
    let kids = refs(field.get(b"Kids").ok());
    let kept: Vec<ObjectId> = kids
        .into_iter()
        .filter(|k| keep_field(doc, *k, widgets, seen, depth + 1))
        .collect();
    let any = !kept.is_empty() || widgets.contains(&id);
    if let Ok(field) = doc.get_dictionary_mut(id) {
        field.set("Kids", Object::Array(kept.into_iter().map(Object::Reference).collect()));
    }
    any
}

/// Gives a top-level field a name not used by earlier sources: name_<number of the source>,
/// then name_<number>_2 and so on.
fn rename(
    doc: &mut Document,
    id: ObjectId,
    source: usize,
    used: &HashSet<String>,
    here: &mut HashSet<String>,
    renamed: &mut Vec<String>,
) {
    let Ok(field) = doc.get_dictionary_mut(id) else { return };
    let Some(name) = field.get(b"T").ok().and_then(|t| lopdf::decode_text_string(t).ok()) else {
        return;
    };
    let mut new = name.clone();
    let mut i = 1;
    while used.contains(&new) {
        new = if i == 1 {
            format!("{name}_{source}")
        } else {
            format!("{name}_{source}_{i}")
        };
        i += 1;
    }
    if new != name {
        field.set("T", lopdf::text_string(&new));
        renamed.push(format!("{name} → {new}"));
    }
    here.insert(new);
}

/// Adds the fonts of another form's resources that the first one does not have.
fn join_fonts(doc: &Document, acro: &mut Dictionary, resources: Option<Dictionary>) {
    let Some(fonts) = resources.as_ref().and_then(|r| dict_at(doc, r, b"Font")).cloned() else {
        return;
    };
    let mut dr = dict_at(doc, acro, b"DR").cloned().unwrap_or_default();
    let mut mine = dict_at(doc, &dr, b"Font").cloned().unwrap_or_default();
    for (k, v) in fonts.iter() {
        if !mine.has(k) {
            mine.set(k.clone(), v.clone());
        }
    }
    dr.set("Font", Object::Dictionary(mine));
    acro.set("DR", Object::Dictionary(dr));
}

/// Reads and checks a file for editing (call within limits::with_stack).
pub fn open_file(
    path: &std::path::Path,
    name: &str,
    password: &str,
    cancel: &runnel_plugin::Cancel,
) -> Result<Document, String> {
    let data = crate::limits::read(path, name)?;
    Ok(crate::guard::open(&data, password, name, cancel)?.doc)
}

/// The document as bytes of a PDF file.
pub fn save(doc: &mut Document) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|_| "cannot write the PDF".to_string())?;
    Ok(out)
}

/// The pages of a document in order, and the same as a set, for `slim`.
pub fn page_ids(doc: &Document) -> (Vec<ObjectId>, HashSet<ObjectId>) {
    let list: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let set = list.iter().copied().collect();
    (list, set)
}

/// A document with only the pages `part` (numbers from 1, in order) and what they need: their
/// objects, the form and the document information. Other pages are left out with all that only
/// they use, so that a part of pdf.split does not copy the whole file. Its pages are 1 to
/// part.len().
pub fn slim(
    doc: &Document,
    pages: &(Vec<ObjectId>, HashSet<ObjectId>),
    part: &[usize],
    name: &str,
) -> Result<Document, String> {
    let mut out = Document::with_version(doc.version.clone());
    out.max_id = doc.max_id;
    let root_pages = out.new_object_id();
    let mut stack = Vec::new();
    let mut seen = HashSet::new();
    let mut kids = Vec::new();
    for n in part {
        let id = pages
            .0
            .get(n.wrapping_sub(1))
            .copied()
            .filter(|id| doc.get_dictionary(*id).is_ok())
            .ok_or_else(|| format!("{name}: page {n} cannot be read; the file is damaged"))?;
        let mut page = inherit(doc, id);
        refs_in(&Object::Dictionary(page.clone()), &mut stack);
        page.set("Parent", root_pages);
        out.objects.insert(id, Object::Dictionary(page));
        seen.insert(id);
        kids.push(Object::Reference(id));
    }
    let count = kids.len() as i64;
    out.objects.insert(
        root_pages,
        Object::Dictionary(Dictionary::from_iter([
            ("Type", Object::Name(b"Pages".to_vec())),
            ("Kids", Object::Array(kids)),
            ("Count", Object::Integer(count)),
        ])),
    );
    let mut catalog = Dictionary::from_iter([
        ("Type", Object::Name(b"Catalog".to_vec())),
        ("Pages", Object::Reference(root_pages)),
    ]);
    if let Some(form) = doc.catalog().ok().and_then(|c| c.get(b"AcroForm").ok()) {
        refs_in(form, &mut stack);
        catalog.set("AcroForm", form.clone());
    }
    if let Ok(info) = doc.trailer.get(b"Info") {
        refs_in(info, &mut stack);
        out.trailer.set("Info", info.clone());
    }
    let catalog = out.add_object(catalog);
    out.trailer.set("Root", catalog);
    while let Some(id) = stack.pop() {
        // other pages and the old page tree are left out; references to them become null
        if pages.1.contains(&id) || !seen.insert(id) {
            continue;
        }
        let Some(obj) = doc.objects.get(&id) else { continue };
        if type_is(obj, b"Pages") {
            continue;
        }
        refs_in(obj, &mut stack);
        out.objects.insert(id, obj.clone());
    }
    Ok(out)
}

/// The references in an object, without those to a parent (Parent, P): parents are reached
/// from the top, through the form and the pages taken.
fn refs_in(o: &Object, stack: &mut Vec<ObjectId>) {
    let mut todo = vec![o];
    while let Some(o) = todo.pop() {
        match o {
            Object::Reference(r) => stack.push(*r),
            Object::Array(a) => todo.extend(a.iter()),
            Object::Dictionary(d) => todo.extend(
                d.iter()
                    .filter(|(k, _)| !matches!(k.as_slice(), b"Parent" | b"P"))
                    .map(|(_, v)| v),
            ),
            Object::Stream(s) => todo.extend(s.dict.iter().map(|(_, v)| v)),
            _ => {}
        }
    }
}
