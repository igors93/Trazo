//! Where the files an assistant names are written: Trazo's folder in
//! Documents, the expected extension and names that do not overwrite.

use std::io::Read as _;
use std::path::{Path, PathBuf};

/// Maximum size in bytes accepted for caller-supplied MCP import files (CSV, DXF, `.trazof`).
pub(super) const MAX_MCP_IMPORT_BYTES: u64 = 16 * 1024 * 1024;

/// Reads up to `max_bytes` from `path`, failing cleanly before allocating unbounded memory.
pub(super) fn read_bounded_bytes(path: &Path, max_bytes: u64) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path)
        .map_err(|error| format!("Não foi possível ler '{}': {error}", path.display()))?;
    if let Ok(meta) = file.metadata()
        && meta.len() > max_bytes
    {
        return Err(format!(
            "Arquivo '{}' excede o limite de {} MiB para importação.",
            path.display(),
            max_bytes / (1024 * 1024)
        ));
    }
    let mut buf = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|error| format!("Não foi possível ler '{}': {error}", path.display()))?;
    if buf.len() as u64 > max_bytes {
        return Err(format!(
            "Arquivo '{}' excede o limite de {} MiB para importação.",
            path.display(),
            max_bytes / (1024 * 1024)
        ));
    }
    Ok(buf)
}

/// Reads a UTF-8 text file up to `max_bytes` from `path`.
pub(super) fn read_bounded_string(path: &Path, max_bytes: u64) -> Result<String, String> {
    let bytes = read_bounded_bytes(path, max_bytes)?;
    String::from_utf8(bytes).map_err(|error| {
        format!(
            "Arquivo '{}' não está em UTF-8 válido: {error}",
            path.display()
        )
    })
}

/// Trazo's folder inside the person's Documents (OneDrive's when Windows
/// keeps Documents there), where files go when no folder is given.
pub(super) fn documents_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let one_drive = std::env::var_os("OneDrive").map(PathBuf::from);
    let candidates = one_drive
        .iter()
        .flat_map(|folder| [folder.join("Documentos"), folder.join("Documents")])
        .chain([home.join("Documents"), home.join("Documentos")]);
    candidates
        .into_iter()
        .find(|folder| folder.is_dir())
        .unwrap_or(home)
        .join("Trazo")
}

/// A path given by the assistant: relative ones are taken from Trazo's
/// Documents folder, and a missing extension is added.
pub(super) fn resolve_path(input: &str, extension: &str) -> PathBuf {
    let mut path = PathBuf::from(input.trim().trim_matches('"'));
    if path.is_relative() {
        path = documents_dir().join(path);
    }
    if path.extension().is_none() {
        path.set_extension(extension);
    }
    path
}

/// `path`, or the first "name (2).ext", "name (3).ext"... that is free.
pub(super) fn unique_path(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = path
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|index| path.with_file_name(format!("{stem} ({index}){extension}")))
        .find(|candidate| !candidate.exists())
        .unwrap_or(path)
}

/// The project name as a safe file name.
pub(super) fn file_stem(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_owned();
    if cleaned.is_empty() {
        "planta".to_owned()
    } else {
        cleaned
    }
}

pub(super) fn ensure_parent(path: &Path) -> Result<(), String> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "Não foi possível criar a pasta {}: {error}",
                parent.display()
            )
        })?;
    }
    Ok(())
}
