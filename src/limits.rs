//! Limits for PDFs from outside and the reading of a file (README, Befund P13-0).

use std::path::{Path, PathBuf};

/// Largest file that is read.
pub const MAX_FILE: u64 = 200 * MIB;
/// Most pages of a document.
pub const MAX_PAGES: usize = 10_000;
/// Most objects of a document.
pub const MAX_OBJECTS: usize = 2_000_000;
/// Largest decompressed stream.
pub const MAX_STREAM: usize = 64 * MIB as usize;
/// Most decompressed bytes of all streams but images together.
pub const MAX_STREAMS_TOTAL: usize = 512 * MIB as usize;
/// Most drawing operators of one content stream (a page, a form or a pattern).
pub const MAX_OPERATORS: usize = 1_000_000;
/// Deepest nesting of q (save the graphics state) in one content stream.
pub const MAX_SAVE_DEPTH: usize = 64;
/// Stack of the thread that reads a PDF; the libraries parse recursively, their nesting is limited.
pub const STACK: usize = 64 * MIB as usize;

const MIB: u64 = 1024 * 1024;

/// The path of a file relative to the project folder or absolute (ADR 0020 of Runnel).
pub fn resolve(project_dir: &str, path: &str) -> Result<PathBuf, String> {
    if path.trim().is_empty() {
        return Err("path is empty".into());
    }
    let p = Path::new(path);
    Ok(if p.is_absolute() || project_dir.is_empty() {
        p.to_path_buf()
    } else {
        Path::new(project_dir).join(p)
    })
}

/// Reads a file of at most MAX_FILE bytes; `name` is how the messages call it.
pub fn read(path: &Path, name: &str) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("cannot read {name}: {}", io_text(&e)))?;
    if !meta.is_file() {
        return Err(format!("{name} is not a file"));
    }
    if meta.len() > MAX_FILE {
        return Err(format!(
            "{name} is too large ({}, at most {})",
            size(meta.len()),
            size(MAX_FILE)
        ));
    }
    std::fs::read(path).map_err(|e| format!("cannot read {name}: {}", io_text(&e)))
}

/// Runs f in a thread with a stack of STACK bytes; a panic becomes an error.
pub fn with_stack<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    std::thread::Builder::new()
        .name("pdf-read".into())
        .stack_size(STACK)
        .spawn(f)
        .map_err(|e| format!("cannot start reading: {e}"))?
        .join()
        .unwrap_or_else(|_| Err("the PDF could not be read (internal error, see the log)".into()))
}

/// Size for messages, e.g. 12.5 MB.
pub fn size(n: u64) -> String {
    if n >= MIB {
        format!("{:.1} MB", n as f64 / MIB as f64)
    } else {
        format!("{:.1} KB", n as f64 / 1024.0)
    }
}

/// An I/O error in words, without the code of the system.
fn io_text(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "file not found".into(),
        std::io::ErrorKind::PermissionDenied => "access denied".into(),
        _ => {
            let s = e.to_string();
            s.split(" (os error").next().unwrap_or(&s).to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_paths() {
        assert_eq!(resolve("/p", "in/a.pdf").unwrap(), Path::new("/p").join("in/a.pdf"));
        assert!(resolve("/p", " ").is_err());
        let abs = std::env::temp_dir().join("a.pdf");
        assert_eq!(resolve("/p", abs.to_str().unwrap()).unwrap(), abs);
    }

    #[test]
    fn sizes() {
        assert_eq!(size(200 * MIB), "200.0 MB");
        assert_eq!(size(1536), "1.5 KB");
    }

    #[test]
    fn panic_is_error() {
        let r: Result<(), String> = with_stack(|| panic!("boom"));
        assert!(r.unwrap_err().contains("internal error"));
    }
}
