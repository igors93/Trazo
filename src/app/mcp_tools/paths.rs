//! Where the files an assistant names are written: Trazo's folder in
//! Documents, the expected extension and names that do not overwrite.

use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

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
/// keeps Documents there), where files go when no folder is given, and
/// the only folder an assistant may read or write in (review 6.3).
#[cfg(not(test))]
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

/// In tests, Trazo's folder is the system's temporary one: tests never
/// write into the person's Documents, and the files they make in the
/// temporary folder count as inside Trazo's.
#[cfg(test)]
pub(super) fn documents_dir() -> PathBuf {
    std::env::temp_dir()
}

/// A path given by the assistant, which must lead into Trazo's folder
/// (review 6.3): a relative one is taken from there, an absolute one must
/// name it. A missing extension is added.
pub(super) fn resolve_path(input: &str, extension: &str) -> Result<PathBuf, String> {
    resolve_in(&trazo_root(), input, Some(extension))
}

/// Like `resolve_path`, for a file or folder used exactly as named.
pub(super) fn resolve_exact_path(input: &str) -> Result<PathBuf, String> {
    resolve_in(&trazo_root(), input, None)
}

fn trazo_root() -> PathBuf {
    let root = documents_dir();
    std::path::absolute(&root).unwrap_or(root)
}

fn resolve_in(root: &Path, input: &str, extension: Option<&str>) -> Result<PathBuf, String> {
    let given = Path::new(input.trim().trim_matches('"'));
    if given.as_os_str().is_empty() {
        return Err("Informe o caminho do arquivo.".to_owned());
    }
    let outside = || {
        format!(
            "O caminho '{}' fica fora da pasta do Trazo ({}). O assistente só lê e grava arquivos dentro dela: use um nome de arquivo ou uma subpasta, ou peça que o arquivo seja copiado para lá.",
            given.display(),
            root.display()
        )
    };
    if given
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(outside());
    }
    // An absolute `given` replaces the root; "C:x" or "\x" leave a path
    // that is not absolute or not under it.
    let mut path = root.join(given);
    if let Some(extension) = extension
        && path.extension().is_none()
    {
        path.set_extension(extension);
    }
    // Compared as written first, so a path elsewhere, such as a network
    // share, is refused without being reached; then with links followed,
    // so a link inside the folder cannot lead out of it.
    if path.is_absolute() && starts_with(&path, root) && settled_inside(root, &path) {
        Ok(path)
    } else {
        Err(outside())
    }
}

/// Whether `path` begins with every part of `root`; Windows paths ignore
/// letter case.
fn starts_with(path: &Path, root: &Path) -> bool {
    let mut parts = path.components();
    root.components().all(|part| {
        parts.next().is_some_and(|other| {
            if cfg!(windows) {
                part.as_os_str().to_string_lossy().to_lowercase()
                    == other.as_os_str().to_string_lossy().to_lowercase()
            } else {
                part == other
            }
        })
    })
}

fn settled_inside(root: &Path, path: &Path) -> bool {
    match (settled(root), settled(path)) {
        (Some(root), Some(path)) => starts_with(&path, &root),
        _ => false,
    }
}

/// `path` with the longest part of it that exists made canonical (links
/// followed, spelled as on disk) and the rest put back after it.
fn settled(path: &Path) -> Option<PathBuf> {
    let mut existing = path;
    let mut rest = Vec::new();
    loop {
        if let Ok(canonical) = existing.canonicalize() {
            return Some(
                rest.iter()
                    .rev()
                    .fold(canonical, |path, part| path.join(part)),
            );
        }
        rest.push(existing.file_name()?);
        existing = existing.parent()?;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assistant_paths_stay_inside_trazos_folder() {
        let base = std::env::temp_dir().join(format!(
            "trazo-paths-{}-{}",
            std::process::id(),
            crate::domain::guid::Guid::new()
        ));
        let root = base.join("Trazo");
        std::fs::create_dir_all(root.join("obra")).unwrap();
        std::fs::create_dir_all(base.join("fora")).unwrap();
        let resolve = |input: &str| resolve_in(&root, input, Some("csv"));

        // Names and subfolders land inside, with the extension if missing.
        assert_eq!(resolve("lista").unwrap(), root.join("lista.csv"));
        assert_eq!(
            resolve(" \"obra/lista.txt\" ").unwrap(),
            root.join("obra").join("lista.txt")
        );
        assert_eq!(
            resolve("nova/pasta/lista").unwrap(),
            root.join("nova").join("pasta").join("lista.csv")
        );
        assert_eq!(resolve_in(&root, "obra", None).unwrap(), root.join("obra"));
        // An absolute path into the folder is fine; on Windows, in any case.
        let inside = root.join("obra").join("lista.csv");
        assert_eq!(resolve(&inside.display().to_string()).unwrap(), inside);
        if cfg!(windows) {
            assert!(resolve(&inside.display().to_string().to_uppercase()).is_ok());
        }

        // Anything else is refused.
        let mut refused = vec![
            String::new(),
            "../fora/segredo.csv".to_owned(),
            "obra/../../fora/segredo".to_owned(),
            base.join("fora").join("segredo.csv").display().to_string(),
            base.display().to_string(),
            // A sibling whose name begins like the folder's.
            base.join("Trazo2").join("lista.csv").display().to_string(),
        ];
        if cfg!(windows) {
            refused.extend([
                r"\Windows\win.ini".to_owned(),
                "C:segredo.csv".to_owned(),
                r"\\servidor\pasta\lista.csv".to_owned(),
            ]);
        } else {
            refused.push("/etc/passwd".to_owned());
        }
        for input in &refused {
            assert!(resolve(input).is_err(), "accepted {input:?}");
        }

        // A link inside the folder cannot lead out of it.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.join("fora"), root.join("atalho")).unwrap();
            assert!(resolve("atalho/segredo.csv").is_err());
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
