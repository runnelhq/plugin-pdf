//! Own fonts for pdf.stamp: TrueType or OpenType (CFF) read with skrifa and embedded whole as a
//! Type0 font with Identity-H (two bytes per glyph), the widths of the glyphs used and a
//! ToUnicode map, so the text stays readable.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use skrifa::instance::{LocationRef, Size};
use skrifa::raw::TableProvider;
use skrifa::string::StringId;
use skrifa::{FontRef, MetadataProvider};

/// Largest font file that is embedded.
pub const MAX_BYTES: u64 = 20 * 1024 * 1024;

pub struct FontFile {
    data: Vec<u8>,
    shown: String,
    cff: bool,
    base: String,
    units: f64,
    ascent: f64,
    descent: f64,
    cap_height: f64,
    bbox: [f64; 4],
    italic_angle: f64,
    fixed: bool,
    /// Glyphs used: width in 1/1000 of the size and the characters the glyph shows.
    glyphs: BTreeMap<u16, (f64, String)>,
}

impl FontFile {
    /// Checks the font: one font (no collection) with outlines that may be embedded.
    pub fn read(data: Vec<u8>, shown: &str) -> Result<FontFile, String> {
        let font = FontRef::new(&data).map_err(|_| format!("{shown} is not a TrueType or OpenType font"))?;
        let cff = font.cff().is_ok();
        if !cff && font.glyf().is_err() {
            return Err(if font.cff2().is_ok() {
                format!("{shown} is a variable OpenType font with CFF2 outlines, which PDF cannot embed")
            } else {
                format!("{shown} has no outlines (TrueType or CFF)")
            });
        }
        let fs_type = font.os2().map(|o| o.fs_type()).unwrap_or(0);
        if fs_type & 0x000f == 0x0002 || fs_type & 0x0200 != 0 {
            return Err(format!("the licence of {shown} does not allow embedding it"));
        }
        let m = font.metrics(Size::unscaled(), LocationRef::default());
        if m.units_per_em < 16 {
            return Err(format!("{shown} is damaged"));
        }
        let units = f64::from(m.units_per_em);
        let scale = |v: f32| (f64::from(v) * 1000.0 / units).round();
        let bbox = m
            .bounds
            .map(|b| [scale(b.x_min), scale(b.y_min), scale(b.x_max), scale(b.y_max)])
            .unwrap_or([0.0, scale(-m.descent.abs()), 1000.0, scale(m.ascent)]);
        let base = font
            .localized_strings(StringId::POSTSCRIPT_NAME)
            .english_or_first()
            .map(|s| {
                s.chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                    .take(63)
                    .collect()
            })
            .filter(|s: &String| !s.is_empty())
            .unwrap_or_else(|| "RunnelFont".into());
        Ok(FontFile {
            shown: shown.to_string(),
            cff,
            base,
            units,
            ascent: scale(m.ascent),
            descent: scale(m.descent),
            cap_height: scale(m.cap_height.unwrap_or(m.ascent)),
            bbox,
            italic_angle: f64::from(m.italic_angle),
            fixed: m.is_monospace,
            glyphs: BTreeMap::new(),
            data,
        })
    }

    /// Turns a line into glyph codes (two bytes each) and returns them with the width of the
    /// line in 1/1000 of the size. Characters the font does not have are an error.
    pub fn encode(&mut self, line: &str) -> Result<(Vec<u8>, f64), String> {
        let font = FontRef::new(&self.data).map_err(|_| format!("{} is damaged", self.shown))?;
        let charmap = font.charmap();
        let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
        let (mut bytes, mut width) = (Vec::with_capacity(line.len() * 2), 0.0);
        for ch in line.chars() {
            let gid = charmap
                .map(ch)
                .and_then(|g| u16::try_from(g.to_u32()).ok())
                .filter(|g| *g != 0)
                .ok_or_else(|| format!("text: the font {} does not have the character {ch:?}", self.shown))?;
            let advance = metrics
                .advance_width(gid.into())
                .map_or(0.0, |w| f64::from(w) * 1000.0 / self.units);
            let entry = self
                .glyphs
                .entry(gid)
                .or_insert_with(|| (advance.round(), String::new()));
            if entry.1.is_empty() {
                entry.1.push(ch);
            }
            width += entry.0;
            bytes.extend_from_slice(&gid.to_be_bytes());
        }
        Ok((bytes, width))
    }

    /// Adds the font with the glyphs used so far as the Type0 font `id` (from `new_object_id`, so
    /// that content can name the font before all its glyphs are known).
    pub fn add_to(&self, doc: &mut Document, id: ObjectId) -> Result<(), String> {
        let mut file = Dictionary::new();
        if self.cff {
            file.set("Subtype", Object::Name(b"OpenType".to_vec()));
        } else {
            file.set("Length1", Object::Integer(self.data.len() as i64));
        }
        let mut file = Stream::new(file, self.data.clone());
        file.compress().map_err(|_| "cannot write the font".to_string())?;
        let file = doc.add_object(file);
        let real = |v: f64| Object::Integer(v as i64);
        let descriptor = doc.add_object(Dictionary::from_iter([
            ("Type", Object::Name(b"FontDescriptor".to_vec())),
            ("FontName", Object::Name(self.base.clone().into_bytes())),
            ("Flags", Object::Integer(if self.fixed { 1 | 4 } else { 4 })),
            ("FontBBox", Object::Array(self.bbox.iter().map(|v| real(*v)).collect())),
            ("ItalicAngle", Object::Real(self.italic_angle)),
            ("Ascent", real(self.ascent)),
            ("Descent", real(self.descent)),
            ("CapHeight", real(self.cap_height)),
            ("StemV", Object::Integer(80)),
            (
                if self.cff { "FontFile3" } else { "FontFile2" },
                Object::Reference(file),
            ),
        ]));
        let mut widths = Vec::with_capacity(self.glyphs.len() * 2);
        for (gid, (w, _)) in &self.glyphs {
            widths.push(Object::Integer(i64::from(*gid)));
            widths.push(Object::Array(vec![real(*w)]));
        }
        let mut cid = Dictionary::from_iter([
            ("Type", Object::Name(b"Font".to_vec())),
            (
                "Subtype",
                Object::Name(if self.cff {
                    b"CIDFontType0".to_vec()
                } else {
                    b"CIDFontType2".to_vec()
                }),
            ),
            ("BaseFont", Object::Name(self.base.clone().into_bytes())),
            (
                "CIDSystemInfo",
                Object::Dictionary(Dictionary::from_iter([
                    ("Registry", Object::string_literal("Adobe")),
                    ("Ordering", Object::string_literal("Identity")),
                    ("Supplement", Object::Integer(0)),
                ])),
            ),
            ("FontDescriptor", Object::Reference(descriptor)),
            ("DW", Object::Integer(1000)),
            ("W", Object::Array(widths)),
        ]);
        if !self.cff {
            cid.set("CIDToGIDMap", Object::Name(b"Identity".to_vec()));
        }
        let cid = doc.add_object(cid);
        let mut unicode = Stream::new(Dictionary::new(), self.to_unicode().into_bytes());
        unicode.compress().map_err(|_| "cannot write the font".to_string())?;
        let unicode = doc.add_object(unicode);
        let font = Dictionary::from_iter([
            ("Type", Object::Name(b"Font".to_vec())),
            ("Subtype", Object::Name(b"Type0".to_vec())),
            ("BaseFont", Object::Name(self.base.clone().into_bytes())),
            ("Encoding", Object::Name(b"Identity-H".to_vec())),
            ("DescendantFonts", Object::Array(vec![Object::Reference(cid)])),
            ("ToUnicode", Object::Reference(unicode)),
        ]);
        doc.objects.insert(id, Object::Dictionary(font));
        Ok(())
    }

    /// The CMap from glyph codes to the characters, at most 100 entries per block.
    fn to_unicode(&self) -> String {
        let mut s = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        let glyphs: Vec<_> = self.glyphs.iter().collect();
        for block in glyphs.chunks(100) {
            let _ = writeln!(s, "{} beginbfchar", block.len());
            for (gid, (_, chars)) in block {
                let hex: String = chars.encode_utf16().map(|u| format!("{u:04X}")).collect();
                let _ = writeln!(s, "<{gid:04X}> <{hex}>");
            }
            s.push_str("endbfchar\n");
        }
        s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        s
    }
}
