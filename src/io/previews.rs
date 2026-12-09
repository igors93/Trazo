//! Start Page previews. A `.trazo` keeps its preview inside the file; a plain
//! `.json` project cannot, so its preview is kept in the data folder: written
//! whenever the project is opened or saved, and made from the file the first
//! time a recent project has none (or the file changed since).

use std::fs;
use std::path::{Path, PathBuf};

use crate::domain::model::Project;
use crate::io::{container, project_file, templates};

/// Projects above this size are not read only to draw a preview, which would
/// stall the Start Page; they get one the next time they are opened.
const MAX_FILE_FOR_PREVIEW: u64 = 8 * 1024 * 1024;

fn previews_dir() -> PathBuf {
    super::data_dir().join("previews")
}

/// Where the preview of `project_path` is cached: one PNG per project, named
/// by a stable hash (FNV-1a) of its absolute path.
fn cache_path(project_path: &Path) -> PathBuf {
    let key = templates::normalize_key(project_path);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    previews_dir().join(format!("{hash:016x}.png"))
}

fn is_container(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("trazo") || ext.eq_ignore_ascii_case("trazot"))
}

fn write_cache(project_path: &Path, png: Option<&[u8]>) {
    let path = cache_path(project_path);
    match png {
        Some(png) => {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(path, png);
        }
        None => {
            let _ = fs::remove_file(path);
        }
    }
}

/// Keeps the preview of `project`, just opened from or saved to
/// `project_path`. A `.trazo` already embeds its own when saved.
pub fn store(project_path: &Path, project: &Project) {
    if is_container(project_path) {
        return;
    }
    write_cache(
        project_path,
        container::render_thumbnail_png(project).as_deref(),
    );
}

/// Forgets the cached preview of `project_path`.
pub fn remove(project_path: &Path) {
    let _ = fs::remove_file(cache_path(project_path));
}

/// The PNG preview of `project_path`: the one embedded in a `.trazo`, else
/// the cached one if it is not older than the file, else one drawn now from
/// the file (and cached). `None` for a missing, unreadable or empty project.
pub fn load(project_path: &Path) -> Option<Vec<u8>> {
    if is_container(project_path)
        && let Some(png) = container::read_thumbnail(project_path)
    {
        return Some(png);
    }
    let source = fs::metadata(project_path).ok()?;
    let cached = cache_path(project_path);
    if let (Ok(cache), Ok(source_time)) = (fs::metadata(&cached), source.modified())
        && cache
            .modified()
            .is_ok_and(|cache_time| cache_time >= source_time)
        && let Ok(png) = fs::read(&cached)
    {
        return Some(png);
    }
    if source.len() > MAX_FILE_FOR_PREVIEW {
        return None;
    }
    let (project, _) = project_file::load(project_path).ok()?;
    let png = container::render_thumbnail_png(&project);
    write_cache(project_path, png.as_deref());
    png
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    #[test]
    fn json_projects_get_a_preview_drawn_cached_and_forgotten() {
        let folder =
            std::env::temp_dir().join(format!("trazo-previews-test-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("planta.json");
        let mut project = Project::default();
        project.add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0));
        project.add_wall(Point::new(4.0, 0.0), Point::new(4.0, 3.0));
        project_file::save(&project, &file).unwrap();

        // No preview cached yet: it is drawn from the file, then cached.
        remove(&file);
        let drawn = load(&file).expect("a JSON project with walls has a preview");
        assert!(drawn.starts_with(b"\x89PNG"));
        assert_eq!(fs::read(cache_path(&file)).ok(), Some(drawn.clone()));
        assert_eq!(load(&file), Some(drawn));

        remove(&file);
        assert!(!cache_path(&file).exists());
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_missing_project_has_no_preview() {
        let missing = std::env::temp_dir().join("trazo-previews-test-missing.json");
        assert_eq!(load(&missing), None);
    }
}
