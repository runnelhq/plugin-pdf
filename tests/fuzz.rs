//! Random input (without a fuzzing toolchain): the files in testdata/ and the crafted ones,
//! changed at random, go through pdf.info, pdf.attachments, pdf.form-read and the changes of the
//! editing actions (assembling pages, parts, metadata, encryption). It must not crash the
//! process (a stack overflow or abort ends the test), and no file may take long. A panic is
//! caught like in the plugin and counted. RUNNEL_FUZZ_ITERATIONS sets the number of runs
//! (default 200; the weekly CI job runs many more), RUNNEL_FUZZ_SEED the start.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pdf::assemble::Pick;
use pdf::stamp::StampConfig;
use runnel_plugin::Cancel;

/// xorshift64*: enough randomness for mutations, the same on every platform.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const TOKENS: &[&[u8]] = &[
    b"0",
    b"-1",
    b"99999999999",
    b"1e999",
    b"[",
    b"]",
    b"<<",
    b">>",
    b"(",
    b")",
    b"/Type",
    b"/Page",
    b"/Pages",
    b"/Kids",
    b"/Count",
    b"/Length",
    b"/Filter /FlateDecode",
    b"obj",
    b"endobj",
    b"stream\n",
    b"endstream",
    b"R",
    b"1 0 R",
    b"q",
    b"Q",
    b"BT",
    b"ET",
    b"Tj",
    b"Do",
    b"null",
    b"xref",
    b"trailer",
];

fn mutate(rng: &mut Rng, data: &mut Vec<u8>) {
    for _ in 0..1 + rng.below(16) {
        if data.is_empty() {
            data.extend(b"%PDF-1.7");
        }
        let at = rng.below(data.len());
        match rng.below(5) {
            0 | 1 => data[at] = rng.next() as u8,
            2 => {
                let end = (at + 1 + rng.below(64)).min(data.len());
                data.drain(at..end);
            }
            3 => {
                let t = TOKENS[rng.below(TOKENS.len())];
                data.splice(at..at, t.iter().copied());
            }
            _ => {
                // repeat a piece, e.g. nested brackets or a dictionary
                let end = (at + 1 + rng.below(32)).min(data.len());
                let piece = data[at..end].to_vec();
                for _ in 0..rng.below(64) {
                    data.splice(at..at, piece.iter().copied());
                }
            }
        }
    }
}

/// The file being read now, for the watchdog.
type Current = Arc<Mutex<Option<(String, Vec<u8>, Instant)>>>;

/// Ends the process when one file takes longer than 30 s, e.g. an endless loop, which no check
/// after the run would see; the file is kept for a test.
fn watchdog() -> Current {
    let current = Current::default();
    let watched = current.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let Some((name, data, started)) = watched.lock().unwrap().clone() else {
                continue;
            };
            if started.elapsed() > Duration::from_secs(30) {
                let path = std::env::temp_dir().join(format!("runnel-fuzz-{name}.pdf"));
                let kept = std::fs::write(&path, data);
                eprintln!("{name} takes longer than 30 s, see {} ({kept:?})", path.display());
                std::process::exit(1);
            }
        }
    });
    current
}

/// Stamps for every file: text turned on the first page, an image under all pages.
fn stamps() -> Vec<pdf::stamp::Stamp> {
    let dir = env!("CARGO_MANIFEST_DIR");
    let text = StampConfig {
        text: "Bezahlt €\nam 10.12.2026".into(),
        rotate: 33.0,
        opacity: 0.5,
        pages: "1".into(),
        ..Default::default()
    };
    let image = StampConfig {
        image: "testdata/stamp-palette.png".into(),
        layer: "under".into(),
        position: "bottom-right".into(),
        ..Default::default()
    };
    vec![
        pdf::stamp::prepare(dir, &text).unwrap(),
        pdf::stamp::prepare(dir, &image).unwrap(),
    ]
}

/// PNG and JPEG images changed at random: read or refused, never a crash.
#[test]
fn random_images() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata");
    let corpus: Vec<Vec<u8>> = ["stamp-rgba.png", "stamp-palette.png", "stamp.jpg", "stamp-cmyk.jpg"]
        .iter()
        .map(|f| std::fs::read(format!("{dir}/{f}")).unwrap())
        .collect();
    let iterations: usize = std::env::var("RUNNEL_FUZZ_ITERATIONS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(200);
    let mut rng = Rng(0x1a9e | 1);
    let (mut ok, mut refused, mut panics) = (0, 0, 0);
    for _ in 0..iterations * 5 {
        let mut data = corpus[rng.below(corpus.len())].clone();
        mutate(&mut rng, &mut data);
        let r = pdf::limits::with_stack(move || pdf::image::read(&data, "x.png").map(|_| ()));
        match r {
            Ok(()) => ok += 1,
            Err(e) if e.contains("internal error") => panics += 1,
            Err(_) => refused += 1,
        }
    }
    eprintln!(
        "{} images: {ok} read, {refused} refused, {panics} panics (caught)",
        iterations * 5
    );
    assert_eq!(panics, 0);
}

#[test]
fn random_files() {
    let iterations: usize = std::env::var("RUNNEL_FUZZ_ITERATIONS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(200);
    let seed: u64 = std::env::var("RUNNEL_FUZZ_SEED")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0x5eed);
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata");
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "pdf"))
        .collect();
    paths.sort(); // the same files for the same seed on every computer
    let mut corpus: Vec<Vec<u8>> = paths.iter().map(|p| std::fs::read(p).unwrap()).collect();
    // the crafted files without the big ones (they take long to read on every iteration)
    corpus.extend(
        common::crafted()
            .into_iter()
            .filter(|c| c.1.len() < 1 << 20)
            .map(|c| c.1),
    );
    corpus.push(common::attachments());
    corpus.push(common::form(true, false));
    let stamps = Arc::new(stamps());
    let current = watchdog();
    let mut rng = Rng(seed | 1);
    let (mut ok, mut refused, mut panics, mut slowest) = (0, 0, 0, Duration::ZERO);
    for i in 0..iterations {
        let mut data = corpus[rng.below(corpus.len())].clone();
        mutate(&mut rng, &mut data);
        let started = Instant::now();
        *current.lock().unwrap() = Some((format!("{seed}-{i}"), data.clone(), started));
        let stamps = stamps.clone();
        let r = pdf::limits::with_stack(move || {
            let info = pdf::info::inspect(&data, "", "x.pdf", &Cancel::default())?;
            pdf::attachments::list(&data, "", "x.pdf", "", &Cancel::default())?;
            let checked = pdf::guard::open(&data, "", "x.pdf", &Cancel::default())?;
            pdf::form::read_form(&checked.doc, "x.pdf")?;
            // editing: the pages reversed and turned, the file twice, a part of it
            let n = checked.doc.get_pages().len();
            let picks: Vec<Pick> = (0..2 * n)
                .map(|i| Pick {
                    source: i / n,
                    page: n - i % n,
                    rotate: 90,
                })
                .collect();
            let docs = vec![
                ("x.pdf".to_string(), checked.doc.clone()),
                ("y.pdf".to_string(), checked.doc.clone()),
            ];
            pdf::assemble::save(&mut pdf::assemble::assemble(docs, &picks, &[(0, "x".into())])?.doc)?;
            let ids = pdf::assemble::page_ids(&checked.doc);
            let part: Vec<usize> = (1..=n.min(2)).collect();
            let slim = pdf::assemble::slim(&checked.doc, &ids, &part, "x.pdf")?;
            let picks: Vec<Pick> = part
                .iter()
                .map(|&page| Pick {
                    source: 0,
                    page,
                    rotate: 0,
                })
                .collect();
            pdf::assemble::save(&mut pdf::assemble::assemble(vec![("x.pdf".to_string(), slim)], &picks, &[])?.doc)?;
            // protection and metadata
            let mut doc = checked.doc.clone();
            let values = pdf::metadata::values([
                Some("Titel ü".into()),
                Some(String::new()),
                None,
                Some("a".into()),
                None,
            ]);
            pdf::metadata::set(&mut doc, &values, 0)?;
            pdf::assemble::save(&mut doc)?;
            // every field filled with a value of its type
            let (fields, _) = pdf::form::read_form(&checked.doc, "x.pdf")?;
            if !fields.is_empty() {
                let values = fields
                    .iter()
                    .map(|f| {
                        let v = match f.kind {
                            "checkbox" => serde_json::json!(true),
                            "list" => serde_json::json!([]),
                            "text" => serde_json::json!("Größe 12 (x)\nzweite Zeile"),
                            _ => serde_json::json!(""),
                        };
                        (f.name.clone(), v)
                    })
                    .collect();
                let mut doc = checked.doc.clone();
                if pdf::fill::fill(&mut doc, &values, None, "x.pdf", i % 2 == 0).is_ok() {
                    pdf::assemble::save(&mut doc)?;
                }
            }
            // a stamp of text and one of an image
            for stamp in stamps.iter() {
                let mut doc = checked.doc.clone();
                stamp.apply(&mut doc)?;
                pdf::assemble::save(&mut doc)?;
            }
            // the key of AES-256 takes long without optimization: every tenth file
            if i % 10 == 0 {
                let mut doc = checked.doc.clone();
                pdf::protect::encrypt_document(&mut doc, "u", "o", lopdf::Permissions::PRINTABLE)?;
                let bytes = pdf::assemble::save(&mut doc)?;
                pdf::guard::open(&bytes, "u", "x.pdf", &Cancel::default())?;
            }
            Ok(info)
        });
        let took = started.elapsed();
        *current.lock().unwrap() = None;
        slowest = slowest.max(took);
        assert!(
            took < Duration::from_secs(25), // twice the limit of a page in src/text.rs, and some
            "iteration {i} (seed {seed}) took {took:?}"
        );
        match r {
            Ok(_) => ok += 1,
            Err(e) if e.contains("internal error") => panics += 1,
            Err(_) => refused += 1,
        }
    }
    eprintln!("{iterations} files: {ok} read, {refused} refused, {panics} panics (caught); slowest {slowest:?}");
}

/// TrueType and OpenType fonts changed at random: read, used and embedded or refused, never a crash.
#[test]
fn random_fonts() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata");
    let corpus: Vec<Vec<u8>> = ["runnel-test-sans.ttf", "runnel-test-sans.otf"]
        .iter()
        .map(|f| std::fs::read(format!("{dir}/{f}")).unwrap())
        .collect();
    let iterations: usize = std::env::var("RUNNEL_FUZZ_ITERATIONS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(200);
    let mut rng = Rng(0xf0e7 | 1);
    let (mut ok, mut refused, mut panics) = (0, 0, 0);
    for _ in 0..iterations * 5 {
        let mut data = corpus[rng.below(corpus.len())].clone();
        mutate(&mut rng, &mut data);
        let r = pdf::limits::with_stack(move || {
            let mut font = pdf::fontfile::FontFile::read(data, "x.ttf")?;
            font.encode("Łódź ő → Ж AZ az 09")?;
            let mut doc = lopdf::Document::with_version("1.7");
            let id = doc.new_object_id();
            font.add_to(&mut doc, id)?;
            Ok(())
        });
        match r {
            Ok(()) => ok += 1,
            Err(e) if e.contains("internal error") => panics += 1,
            Err(_) => refused += 1,
        }
    }
    eprintln!(
        "{} fonts: {ok} used, {refused} refused, {panics} panics (caught)",
        iterations * 5
    );
    assert_eq!(panics, 0);
}
