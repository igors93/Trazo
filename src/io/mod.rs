pub mod bcf;
pub mod booklet;
pub mod construction;
pub mod container;
pub mod crash_log;
pub mod dwg;
pub mod dxf;
pub mod export;
pub mod ifc;
pub mod instance;
pub mod keymap;
pub mod memory;
pub mod mesh_export;
pub mod office;
pub mod pdfa;
pub mod personal_library;
pub mod pointcloud;
pub mod previews;
pub mod print;
pub mod print_tiling;
pub mod project_file;
pub mod publish;
pub mod quantities;
pub mod recovery;
pub mod report;
pub mod settings;
pub mod templates;
pub mod underlay;
pub mod updates;
pub mod xref;

use std::path::PathBuf;

fn resolve_data_dir<F>(get_var: F) -> PathBuf
where
    F: Fn(&str) -> Option<std::ffi::OsString>,
{
    #[cfg(target_os = "windows")]
    let base = get_var("LOCALAPPDATA")
        .or_else(|| get_var("APPDATA"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);

    #[cfg(target_os = "macos")]
    let base = get_var("HOME").filter(|v| !v.is_empty()).map(|home| {
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
    });

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = get_var("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            get_var("HOME")
                .filter(|v| !v.is_empty())
                .map(|home| PathBuf::from(home).join(".local").join("share"))
        });

    base.unwrap_or_else(std::env::temp_dir).join("Trazo")
}

/// Where Trazo keeps its own files (crash-recovery draft, preferences).
///
/// Tests get a folder of their own: flows such as "new project" clear the
/// recovery draft, and a test run must never delete the person's real one.
pub fn data_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("trazo-tests-{}", std::process::id()));
    }
    resolve_data_dir(|key| std::env::var_os(key))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    #[test]
    fn tests_never_touch_the_real_data_folder() {
        let folder = super::data_dir();
        assert!(folder.starts_with(std::env::temp_dir()));
        assert!(folder.to_string_lossy().contains("trazo-tests-"));
    }

    #[test]
    fn resolve_data_dir_prefers_platform_user_directory() {
        let dir = super::resolve_data_dir(|key| match key {
            "LOCALAPPDATA" => Some(OsString::from("C:\\Users\\Alice\\AppData\\Local")),
            "XDG_DATA_HOME" => Some(OsString::from("/home/alice/.local/share")),
            "HOME" => Some(OsString::from("/Users/alice")),
            _ => None,
        });
        assert_eq!(dir.file_name().and_then(|n| n.to_str()), Some("Trazo"));
        assert_ne!(dir, std::env::temp_dir().join("Trazo"));
    }
}
