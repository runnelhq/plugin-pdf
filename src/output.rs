//! Writing files: through a temporary file in the same folder, renamed when complete, and
//! ifExists checked before anything is written.

use std::path::Path;

/// Checks ifExists of actions that write PDFs: replace or fail.
pub fn check_if_exists(v: &str) -> Result<(), String> {
    match v {
        "replace" | "fail" => Ok(()),
        _ => Err(format!("ifExists must be replace or fail, not {v:?}")),
    }
}

/// Fails when target is a folder, or exists and if_exists is fail; `shown` names it.
pub fn check_target(target: &Path, shown: &str, if_exists: &str) -> Result<(), String> {
    if target.is_dir() {
        return Err(format!("{shown} is a folder"));
    }
    if if_exists == "fail" && target.exists() {
        return Err(format!("{shown} exists; set ifExists to replace"));
    }
    Ok(())
}

/// Writes data to target through a temporary file and creates the folder if missing.
pub fn write(target: &Path, shown: &str, data: &[u8]) -> Result<(), String> {
    let folder = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder).map_err(|e| format!("cannot create the folder of {shown}: {}", io_reason(&e)))?;
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = folder.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, data)
        .and_then(|()| std::fs::rename(&tmp, target))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("cannot write {shown}: {}", io_reason(&e))
        })
}

/// The path of a written file as the workflow gave its folder; on Windows with \ only, like
/// the paths of Runnel.
pub fn shown_path(folder: &str, name: &str) -> String {
    let p = Path::new(folder).join(name).to_string_lossy().into_owned();
    if cfg!(windows) { p.replace('/', "\\") } else { p }
}

pub fn io_reason(e: &std::io::Error) -> &'static str {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => "access denied",
        std::io::ErrorKind::NotFound => "not found",
        std::io::ErrorKind::StorageFull => "the disk is full",
        _ => "an error of the file system",
    }
}
