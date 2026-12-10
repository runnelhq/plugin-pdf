//! Text of the pages with hayro-interpret: every glyph with its Unicode and position; lines
//! are built here (README, Befund P13-0). Reads only bytes that passed guard::open.

use hayro_interpret::font::Glyph;
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint,
    PathDrawMode, SoftMask, TransformExt, interpret_page,
};
use hayro_syntax::Pdf;
use kurbo::{Affine, BezPath, Point, Rect};
use runnel_plugin::Cancel;

/// Text of one page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageText {
    /// Lines separated by \n; columns far apart by three spaces.
    pub text: String,
    /// Glyphs with a Unicode value (without spaces).
    pub chars: usize,
    /// Glyphs without one (shown as U+FFFD), e.g. fonts without ToUnicode.
    pub unknown: usize,
}

impl PageText {
    /// Whether the page has text one can use: some characters, and few unknown ones.
    pub fn has_text(&self) -> bool {
        self.chars >= 3 && self.unknown * 10 <= self.chars + self.unknown
    }
}

/// The number of pages and the text of the pages for which wanted (page from 1) is true, in
/// order; other pages are not read.
pub fn pages(
    clean: Vec<u8>,
    cancel: &Cancel,
    wanted: impl Fn(usize) -> bool,
) -> Result<(usize, Vec<(usize, PageText)>), String> {
    let pdf = Pdf::new(clean).map_err(|_| "the PDF cannot be read for its text".to_string())?;
    let cache = InterpreterCache::new();
    let settings = InterpreterSettings {
        render_annotations: false,
        ..InterpreterSettings::default()
    };
    let mut out = Vec::new();
    let all = pdf.pages();
    for (i, page) in all.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        if !wanted(i + 1) {
            continue;
        }
        let (w, h) = page.render_dimensions();
        let mut ctx = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, f64::from(w), f64::from(h)),
            &cache,
            page.xref(),
            settings.clone(),
        );
        let mut dev = Glyphs::default();
        interpret_page(page, &mut ctx, &mut dev);
        out.push((i + 1, lines(dev.0)));
    }
    Ok((all.len(), out))
}

/// A glyph in the direction of its line: x from left to right, y the baseline.
struct G {
    x0: f64,
    x1: f64,
    y: f64,
    size: f64,
    /// Direction of the baseline in quarter turns.
    turn: u8,
    text: String,
}

#[derive(Default)]
struct Glyphs(Vec<G>);

impl<'a> Device<'a> for Glyphs {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph(&mut self, glyph: &Glyph<'a>, t: Affine, gt: Affine, _: &Paint<'a>, mode: &GlyphDrawMode) {
        if matches!(mode, GlyphDrawMode::Stroke(_)) {
            return; // the same glyph comes again with Fill for fill and stroke
        }
        let text = match glyph.as_unicode() {
            Some(BfString::Char(c)) => ligatures(&c.to_string()),
            Some(BfString::String(s)) => ligatures(&s),
            None => "\u{fffd}".into(),
        };
        let advance = match glyph {
            Glyph::Outline(o) => f64::from(o.advance_width().unwrap_or(500.0)),
            Glyph::Type3(_) => 500.0,
        };
        // Glyph space has 1000 units per em.
        let m = t * gt;
        let (o, e, up) = (
            m * Point::ZERO,
            m * Point::new(advance, 0.0),
            m * Point::new(0.0, 1000.0),
        );
        let size = (up - o).hypot();
        let turn = ((e.y - o.y).atan2(e.x - o.x) / std::f64::consts::FRAC_PI_2).round() as i64;
        let turn = turn.rem_euclid(4) as u8;
        let rot = |p: Point| match turn {
            0 => p,
            1 => Point::new(p.y, -p.x),
            2 => Point::new(-p.x, -p.y),
            _ => Point::new(-p.y, p.x),
        };
        let (o, e) = (rot(o), rot(e));
        if !size.is_finite() || !o.x.is_finite() || !o.y.is_finite() {
            return;
        }
        self.0.push(G {
            x0: o.x.min(e.x),
            x1: o.x.max(e.x),
            y: o.y,
            size,
            turn,
            text,
        });
    }
}

/// Typographic ligatures (U+FB00–FB06) as their letters.
fn ligatures(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\u{fb00}' => out.push_str("ff"),
            '\u{fb01}' => out.push_str("fi"),
            '\u{fb02}' => out.push_str("fl"),
            '\u{fb03}' => out.push_str("ffi"),
            '\u{fb04}' => out.push_str("ffl"),
            '\u{fb05}' | '\u{fb06}' => out.push_str("st"),
            c => out.push(c),
        }
    }
    out
}

/// Lines: glyphs of one direction on the same baseline (within half their size), from left to
/// right; a gap of more than 0.12 em is a space, of more than 1.5 em three spaces (columns).
fn lines(mut glyphs: Vec<G>) -> PageText {
    let mut page = PageText::default();
    glyphs.retain(|g| {
        if g.text.trim().is_empty() {
            return false;
        }
        if g.text.contains('\u{fffd}') {
            page.unknown += 1;
        } else {
            page.chars += 1;
        }
        true
    });
    glyphs.sort_by(|a, b| a.turn.cmp(&b.turn).then(a.y.total_cmp(&b.y)));
    let mut rows: Vec<Vec<G>> = Vec::new();
    for g in glyphs {
        match rows.last_mut() {
            Some(row) if row[0].turn == g.turn && (g.y - row[0].y).abs() < 0.5 * g.size.max(1.0) => row.push(g),
            _ => rows.push(vec![g]),
        }
    }
    for mut row in rows {
        row.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let mut last: Option<&G> = None;
        for g in &row {
            if let Some(p) = last {
                let gap = g.x0 - p.x1;
                let em = p.size.max(g.size).max(1.0);
                if gap > 1.5 * em {
                    page.text.push_str("   ");
                } else if gap > 0.12 * em {
                    page.text.push(' ');
                }
            }
            page.text.push_str(&g.text);
            last = Some(g);
        }
        page.text.push('\n');
    }
    page.text.pop(); // no line break after the last line
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(x0: f64, y: f64, text: &str) -> G {
        G {
            x0,
            x1: x0 + 6.0,
            y,
            size: 10.0,
            turn: 0,
            text: text.into(),
        }
    }

    #[test]
    fn words_columns_and_lines() {
        let p = lines(vec![
            g(30.0, 100.0, "c"),
            g(0.0, 100.0, "a"),
            g(6.0, 101.0, "b"),
            g(12.0, 120.0, "d"),
            g(20.0, 120.0, "e"),
            g(0.0, 140.0, "\u{fffd}"),
        ]);
        assert_eq!(p.text, "ab   c\nd e\n\u{fffd}");
        assert_eq!((p.chars, p.unknown), (5, 1));
    }

    #[test]
    fn ligatures_are_letters() {
        assert_eq!(ligatures("Au\u{fb02}age Pro\u{fb01}"), "Auflage Profi");
    }

    #[test]
    fn text_or_not() {
        let t = |chars, unknown| {
            PageText {
                text: String::new(),
                chars,
                unknown,
            }
            .has_text()
        };
        assert!(t(100, 5));
        assert!(!t(100, 50));
        assert!(!t(2, 0));
    }
}
