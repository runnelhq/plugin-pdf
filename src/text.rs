//! Text of the pages with hayro-interpret: every glyph with its Unicode and position; lines
//! are built here (README, Befund P13-0). Reads only bytes that passed guard::open.

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::time::{Duration, Instant};

use hayro_interpret::font::{Glyph, GlyphRun};
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache,
    InterpreterSettings, RenderContent, SoftMask, TransformExt, interpret_page,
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
        render_content: RenderContent::PAGE,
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
        let mut dev = Glyphs {
            cancel,
            steps: 0,
            started: Instant::now(),
            filled: None,
            found: Vec::new(),
        };
        let done = catch_unwind(AssertUnwindSafe(|| interpret_page(page, &mut ctx, &mut dev)));
        if let Err(e) = done {
            return Err(match e.downcast::<Stop>() {
                Ok(stop) if stop.cancelled => "cancelled".into(),
                Ok(_) => format!(
                    "page {} is too complex (more than {MAX_STEPS} drawing steps or {} seconds)",
                    i + 1,
                    MAX_TIME.as_secs()
                ),
                Err(e) => resume_unwind(e), // a panic, see limits::with_stack
            });
        }
        out.push((i + 1, lines(dev.found)));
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

/// Most steps (glyphs, paths, images, forms …) of one page. The content streams are limited
/// (guard::check_content), but a form may draw others many times, and those others again.
const MAX_STEPS: usize = 5_000_000;
/// Longest time for one page (usual: about 1 ms). It ends forms that draw forms: each takes long,
/// so the steps alone would not end them soon.
const MAX_TIME: Duration = Duration::from_secs(10);

struct Glyphs<'c> {
    cancel: &'c Cancel,
    steps: usize,
    started: Instant,
    /// Length and place of the text filled last.
    filled: Option<(usize, Affine)>,
    found: Vec<G>,
}

/// Ends the drawing of a page from inside the device, which cannot return an error.
struct Stop {
    cancelled: bool,
}

impl Glyphs<'_> {
    fn step(&mut self) {
        self.steps += 1;
        let cancelled = self.cancel.is_cancelled();
        if cancelled || self.steps > MAX_STEPS || self.started.elapsed() > MAX_TIME {
            resume_unwind(Box::new(Stop { cancelled })); // no message of a panic in the log
        }
    }
}

impl<'a> Device<'a> for Glyphs<'_> {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {
        self.step();
    }
    fn push_clip_path(&mut self, _: &ClipPath) {
        self.step(); // also for every form, which clips to its box
    }
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {
        self.step();
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {
        self.step();
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        // Text that is filled and stroked comes twice; text with only an outline comes once.
        let place = run
            .glyphs()
            .first()
            .map(|g| (run.glyphs().len(), props.transform * g.transform()));
        if matches!(mode, DrawMode::Stroke(_)) && self.filled.take() == place {
            return;
        }
        self.filled = matches!(mode, DrawMode::Fill(_)).then_some(place).flatten();
        for g in run.glyphs() {
            self.glyph(g, props.transform * g.transform());
        }
    }
}

impl Glyphs<'_> {
    /// Keeps a glyph; m places its glyph space (1000 units per em) on the page.
    fn glyph(&mut self, glyph: &Glyph<'_>, m: Affine) {
        self.step();
        let text = match glyph.as_unicode() {
            Some(BfString::Char(c)) => ligatures(&c.to_string()),
            Some(BfString::String(s)) => ligatures(&s),
            None => "\u{fffd}".into(),
        };
        let advance = match glyph {
            Glyph::Outline(o) => f64::from(o.advance_width().unwrap_or(500.0)),
            Glyph::Type3(_) => 500.0,
        };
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
        self.found.push(G {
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

    /// A page with the content and Helvetica as /F; /X draws a chain of forms, each of which
    /// draws the next one n times.
    fn page(content: &[u8], depth: usize, n: usize) -> Vec<u8> {
        use lopdf::{Document, Object, Stream, dictionary};
        let mut doc = Document::with_version("1.7");
        let font = dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" };
        let mut resources = dictionary! { "Font" => dictionary! { "F" => font } };
        for _ in 0..depth {
            let form = dictionary! {
                "Type" => "XObject", "Subtype" => "Form", "Resources" => resources.clone(),
                "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()],
            };
            let id = doc.add_object(Stream::new(form, b"/X Do ".repeat(n)));
            resources.set("XObject", dictionary! { "X" => id });
        }
        let pages = doc.new_object_id();
        let contents = doc.add_object(Stream::new(dictionary! {}, content.to_vec()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => contents, "Resources" => resources,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        });
        let tree = dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 };
        doc.objects.insert(pages, Object::Dictionary(tree));
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", catalog);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn filled_outlined_and_invisible_text_once() {
        let content = b"BT /F 20 Tf 50 700 Td (fill) Tj 0 -50 Td 1 Tr (outline) Tj 0 -50 Td 2 Tr (both) Tj \
            0 -50 Td 3 Tr (hidden) Tj ET";
        let data = page(content, 0, 0);
        let (_, p) = pages(data, &Cancel::default(), |_| true).unwrap();
        assert_eq!(p[0].1.text, "fill\noutline\nboth\nhidden");
    }

    #[test]
    fn forms_that_draw_forms_end() {
        let read = |depth, n, cancel: Cancel| {
            crate::limits::with_stack(move || pages(page(b"/X Do", depth, n), &cancel, |_| true))
        };
        assert!(read(20, 1, Cancel::default()).is_ok());
        // 10^20 forms in a file of a few kilobytes
        let started = Instant::now();
        let e = read(20, 10, Cancel::default()).unwrap_err();
        assert!(e.starts_with("page 1 is too complex"), "{e}");
        assert!(started.elapsed() < 2 * MAX_TIME);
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
