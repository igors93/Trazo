use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use crate::domain::model::{CURRENT_PROJECT_VERSION, Project};
use crate::io::container;
use crate::io::memory::{
    MAX_PROJECT_FALLBACK_BYTES, MemoryBudget, PROJECT_FACTOR, read_json_metered,
};

fn uses_zip_container(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("trazo") || ext.eq_ignore_ascii_case("trazot"))
}

pub fn save(project: &Project, path: &Path) -> Result<(), String> {
    let mut stored = project.clone();
    stored.version = CURRENT_PROJECT_VERSION;
    stored.normalize_precision();
    stored.ensure_all_guids();

    let bytes: Vec<u8> = if uses_zip_container(path) {
        let json = serde_json::to_string(&stored)
            .map_err(|error| format!("Falha na serialização do projeto: {}", error))?;
        let thumb = container::render_thumbnail_png(&stored);
        container::pack_project(&json, thumb.as_deref(), 6)?
    } else {
        serde_json::to_string_pretty(&stored)
            .map_err(|error| format!("Falha na serialização do projeto: {}", error))?
            .into_bytes()
    };

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("projeto");
    let pid = std::process::id();
    let tmp_path = parent.join(format!("{}.{}.trazo.tmp", file_stem, pid));

    let write_res = (|| -> Result<(), std::io::Error> {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Erro ao gravar arquivo temporário: {}", err));
    }

    if let Err(err) = safe_replace(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Erro ao salvar projeto: {}", err));
    }

    Ok(())
}

fn safe_replace(tmp_path: &Path, target_path: &Path) -> Result<(), std::io::Error> {
    if !target_path.exists() {
        return fs::rename(tmp_path, target_path);
    }

    let parent = target_path.parent().unwrap_or_else(|| Path::new("."));
    let file_stem = target_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("projeto");
    let backup_path: PathBuf = parent.join(format!("{}.trazo.bak", file_stem));

    // Guarantee backup exists before touching the destination file
    fs::copy(target_path, &backup_path)?;

    let rename_result = if cfg!(windows) {
        match fs::remove_file(target_path) {
            Ok(()) => match fs::rename(tmp_path, target_path) {
                Ok(()) => Ok(()),
                Err(err) => {
                    let _ = fs::copy(&backup_path, target_path);
                    Err(err)
                }
            },
            Err(err) => Err(err),
        }
    } else {
        fs::rename(tmp_path, target_path)
    };

    if rename_result.is_ok() && backup_path.exists() {
        let _ = fs::remove_file(&backup_path);
    }

    rename_result
}

pub fn load(path: &Path) -> Result<(Project, Vec<String>), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("projeto");
    let backup_path = parent.join(format!("{}.trazo.bak", file_stem));

    let (source_path, warnings) = if path.exists() {
        (path, Vec::new())
    } else if backup_path.exists() {
        (
            backup_path.as_path(),
            vec![
                "Arquivo principal ausente; restaurado a partir de cópia de segurança.".to_owned(),
            ],
        )
    } else {
        return Err("Arquivo não encontrado.".to_owned());
    };

    let budget = MemoryBudget::for_file(source_path, PROJECT_FACTOR, MAX_PROJECT_FALLBACK_BYTES)?;
    load_with_budget(source_path, &budget, warnings)
}

pub(crate) fn load_with_budget(
    source_path: &Path,
    budget: &MemoryBudget,
    mut warnings: Vec<String>,
) -> Result<(Project, Vec<String>), String> {
    budget.check()?;
    let raw_bytes = fs::read(source_path)
        .map_err(|error| format!("Não foi possível ler o arquivo: {}", error))?;
    budget.check()?;
    let max_inflated = budget
        .left()
        .map(|left| left / PROJECT_FACTOR.max(1))
        .unwrap_or(MAX_PROJECT_FALLBACK_BYTES);
    if let Some(declared) = container::inflated_size(&raw_bytes)
        && declared > max_inflated
    {
        return Err(format!(
            "O projeto descomprimido ocupa {} e excede o orçamento de memória disponível.",
            crate::io::memory::format_bytes(declared)
        ));
    }
    let content = container::unpack_project(&raw_bytes, max_inflated)?;
    drop(raw_bytes);
    budget.check()?;
    let value = read_json_metered(&content, budget).map_err(|error| {
        if budget.check().is_err() {
            error
        } else {
            format!("Formato de arquivo inválido: {}", error)
        }
    })?;
    let project: Project = serde_json::from_value(value)
        .map_err(|error| format!("Formato de arquivo inválido: {}", error))?;
    budget.check()?;
    let (mut project, migration_warnings) = migrate_to_current(project)?;
    warnings.extend(migration_warnings);
    let repair_warnings = project
        .validate_and_repair()
        .map_err(|error| format!("Erro de validação: {}", error))?;
    warnings.extend(repair_warnings);
    project.sync_active_floor_height();
    project.ensure_all_guids();
    Ok((project, warnings))
}

fn migrate_to_current(mut project: Project) -> Result<(Project, Vec<String>), String> {
    if project.version > CURRENT_PROJECT_VERSION {
        return Err(format!(
            "Este projeto usa a versão {} do formato, mas esta instalação do Trazo suporta até a versão {}. Atualize o aplicativo para abrir o arquivo.",
            project.version, CURRENT_PROJECT_VERSION
        ));
    }

    let mut warnings = Vec::new();
    while project.version < CURRENT_PROJECT_VERSION {
        match project.version {
            1 => {
                // A versão 2 formaliza os campos opcionais que já possuíam
                // valores padrão: terreno, mobiliário, alvenaria e desenhos CAD.
                project.version = 2;
                warnings.push(
                    "Projeto atualizado do formato 1 para o formato 2; ele será gravado na versão nova no próximo salvamento."
                        .to_owned(),
                );
            }
            version => {
                return Err(format!("Versão de projeto não suportada: {}", version));
            }
        }
    }

    Ok((project, warnings))
}

pub fn load_project(path: &Path) -> Result<Project, String> {
    load(path).map(|(p, _)| p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{geometry::Point, model::OpeningKind};

    #[test]
    fn round_trip_keeps_editable_walls() {
        let mut project = Project::default();
        project.add_wall(Point::new(0.0, 0.0), Point::new(2.0, 0.0));
        project.add_room(Point::new(3.0, 1.0), Point::new(6.0, 4.0), "Ateliê");
        let path = std::env::temp_dir().join(format!("trazo-project-{}.json", std::process::id()));
        save(&project, &path).unwrap();
        let (loaded, _) = load(&path).unwrap();
        assert_eq!(loaded.walls.len(), 5);
        assert_eq!(loaded.walls[0].length(), 2.0);
        assert_eq!(loaded.rooms[0].display_name(), "Ateliê");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn files_keep_lengths_without_float_noise() {
        // An older single-precision file stored 4,12 m as 4.1200004.
        let content = r#"{"version":1,"name":"Antiga","walls":[{"id":1,"start":{"x":0.0,"y":0.0},"end":{"x":4.1200004,"y":-0.0000001}}],"rooms":[],"openings":[],"next_id":2}"#;
        let path =
            std::env::temp_dir().join(format!("trazo-precision-{}.json", std::process::id()));
        fs::write(&path, content).unwrap();
        let (mut loaded, _) = load(&path).unwrap();
        assert_eq!(loaded.walls[0].end, Point::new(4.12, 0.0));

        // Arithmetic noise (0,1 + 0,2) is not written to disk either.
        loaded.walls[0].end.x = 0.1 + 0.2;
        save(&loaded, &path).unwrap();
        let written = fs::read_to_string(&path).unwrap();
        assert!(written.contains("0.3") && !written.contains("0.30000000000000004"));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn safe_atomic_save_overwrites_existing_file() {
        let path = std::env::temp_dir().join(format!("trazo-atomic-{}.json", std::process::id()));
        let mut proj1 = Project::default();
        proj1.name = "Versao 1".to_owned();
        save(&proj1, &path).unwrap();

        let mut proj2 = Project::default();
        proj2.name = "Versao 2".to_owned();
        save(&proj2, &path).unwrap();

        let (loaded, _) = load(&path).unwrap();
        assert_eq!(loaded.name, "Versao 2");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn older_room_types_remain_readable() {
        let content = r#"{"version":1,"name":"Antiga","walls":[],"rooms":[{"id":1,"kind":"Bedroom","wall_ids":[2,3,4,5]}],"openings":[],"next_id":6}"#;
        let mut project: Project = serde_json::from_str(content).unwrap();
        assert_eq!(project.rooms[0].display_name(), "Quarto");
        assert!(project.terrain.is_none());
        // Validation should clean rooms with non-existent wall IDs
        let warnings = project.validate_and_repair().unwrap();
        assert_eq!(project.rooms.len(), 0);
        assert!(!warnings.is_empty());
    }

    #[test]
    fn backward_compatibility_with_all_legacy_fields() {
        // Project with 4-element wall_ids array, legacy room kind, opening without custom width, no terrain
        let legacy_json = r#"{
            "version": 1,
            "name": "Casa Antiga",
            "walls": [
                {"id": 10, "start": {"x": 0.0, "y": 0.0}, "end": {"x": 4.0, "y": 0.0}},
                {"id": 11, "start": {"x": 4.0, "y": 0.0}, "end": {"x": 4.0, "y": 3.0}},
                {"id": 12, "start": {"x": 4.0, "y": 3.0}, "end": {"x": 0.0, "y": 3.0}},
                {"id": 13, "start": {"x": 0.0, "y": 3.0}, "end": {"x": 0.0, "y": 0.0}}
            ],
            "rooms": [
                {"id": 1, "name": "", "kind": "Kitchen", "wall_ids": [10, 11, 12, 13]}
            ],
            "openings": [
                {"id": 20, "wall_id": 10, "kind": "Door", "t": 0.5}
            ],
            "next_id": 25
        }"#;

        let path = std::env::temp_dir().join(format!("trazo-legacy-{}.json", std::process::id()));
        fs::write(&path, legacy_json).unwrap();
        let (project, warnings) = load(&path).unwrap();
        assert_eq!(project.version, CURRENT_PROJECT_VERSION);
        assert_eq!(project.rooms[0].display_name(), "Cozinha");
        assert_eq!(project.openings[0].width(), 0.90);
        assert!(project.terrain.is_none());
        assert_eq!(project.walls.len(), 4);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("formato 1"));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn saving_a_migrated_project_writes_only_the_current_version() {
        let content =
            r#"{"version":1,"name":"Legado","walls":[],"rooms":[],"openings":[],"next_id":1}"#;
        let path =
            std::env::temp_dir().join(format!("trazo-migration-{}.json", std::process::id()));
        fs::write(&path, content).unwrap();

        let (project, warnings) = load(&path).unwrap();
        assert_eq!(project.version, CURRENT_PROJECT_VERSION);
        assert_eq!(warnings.len(), 1);
        save(&project, &path).unwrap();

        let written: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written["version"], CURRENT_PROJECT_VERSION);
        let (_, warnings_after_save) = load(&path).unwrap();
        assert!(warnings_after_save.is_empty());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn a_future_project_version_explains_that_the_app_must_be_updated() {
        let content =
            r#"{"version":999,"name":"Futuro","walls":[],"rooms":[],"openings":[],"next_id":1}"#;
        let path = std::env::temp_dir().join(format!("trazo-future-{}.json", std::process::id()));
        fs::write(&path, content).unwrap();

        let error = load(&path).unwrap_err();
        assert!(error.contains("Atualize o aplicativo"));
        assert!(error.contains("999"));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn terrain_survives_project_round_trip() {
        let mut project = Project::default();
        project.set_terrain(Point::new(2.0, 3.0), Point::new(7.0, 13.0));
        let json = serde_json::to_string(&project).unwrap();
        let loaded: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.terrain.unwrap().area(), 50.0);
    }

    #[test]
    fn load_rejects_non_finite_coordinates() {
        let path = std::env::temp_dir().join(format!("trazo-corrupt-{}.json", std::process::id()));
        let json = r#"{"version":1,"name":"Corrupto","walls":[{"id":1,"start":{"x":0.0,"y":0.0},"end":{"x":"NaN","y":5.0}}],"rooms":[],"openings":[],"next_id":2}"#;
        fs::write(&path, json).unwrap();
        assert!(load(&path).is_err());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn load_repairs_referential_integrity_and_deduplicates_walls() {
        let mut project = Project::default();
        let w1 = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        // Duplicate wall
        let _w2 = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        // Opening referencing non-existent wall
        project.openings.push(crate::domain::model::Opening {
            id: 99,
            wall_id: 999,
            kind: OpeningKind::Door,
            t: 0.5,
            width: None,
            flip_side: false,
            flip_hinge: false,
            height: None,
            sill: None,
            door_type: None,
            window_type: None,
            window_open_graphic: false,
        });
        // Opening on valid wall
        project.add_opening(w1, OpeningKind::Window, 0.5);

        let path = std::env::temp_dir().join(format!("trazo-repair-{}.json", std::process::id()));
        save(&project, &path).unwrap();

        let (loaded, warnings) = load(&path).unwrap();
        // Duplicate wall deduplicated
        assert_eq!(loaded.walls.len(), 1);
        // Orphan opening removed, valid opening kept
        assert_eq!(loaded.openings.len(), 1);
        assert_eq!(loaded.openings[0].wall_id, loaded.walls[0].id);
        assert!(!warnings.is_empty());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn guids_migrate_silently_preserve_on_roundtrip_and_refresh_on_copy() {
        // 1. Legacy v2 project without any "guids" field loads with 0 warnings
        //    and deterministically populates stable GUIDs for all entities.
        let legacy_v2 = r#"{
            "version": 2,
            "name": "Projeto Sem Guid",
            "walls": [
                {"id": 10, "start": {"x": 0.0, "y": 0.0}, "end": {"x": 4.0, "y": 0.0}},
                {"id": 11, "start": {"x": 4.0, "y": 0.0}, "end": {"x": 4.0, "y": 3.0}},
                {"id": 12, "start": {"x": 4.0, "y": 3.0}, "end": {"x": 0.0, "y": 3.0}},
                {"id": 13, "start": {"x": 0.0, "y": 3.0}, "end": {"x": 0.0, "y": 0.0}}
            ],
            "rooms": [
                {"id": 1, "name": "Sala", "kind": "LivingRoom", "wall_ids": [10, 11, 12, 13]}
            ],
            "openings": [
                {"id": 20, "wall_id": 10, "kind": "Door", "t": 0.5}
            ],
            "next_id": 25
        }"#;
        let path = std::env::temp_dir().join(format!("trazo-guid-rt-{}.json", std::process::id()));
        fs::write(&path, legacy_v2).unwrap();
        let (loaded1, warnings1) = load(&path).unwrap();
        assert!(
            warnings1.is_empty(),
            "legacy v2 GUID migration must not emit warnings: {warnings1:?}"
        );
        let (loaded2, _) = load(&path).unwrap();
        assert!(!loaded1.project_guid().is_nil());
        assert_eq!(loaded1.project_guid(), loaded2.project_guid());
        assert_eq!(loaded1.guid_of(1), loaded2.guid_of(1));
        assert_eq!(loaded1.guid_of(10), loaded2.guid_of(10));
        assert_eq!(loaded1.guid_of(20), loaded2.guid_of(20));
        assert!(loaded1.guid_of(1).is_some());
        assert!(loaded1.guid_of(10).is_some());
        assert!(loaded1.guid_of(20).is_some());
        assert!(!loaded1.guids.layers.is_empty());

        // 2. Saving and reopening preserves 100% of GUIDs identically.
        let mut proj = loaded1;
        let saved_room_guid = proj.guid_of(1).unwrap();
        let saved_wall_guid = proj.guid_of(10).unwrap();
        let saved_opening_guid = proj.guid_of(20).unwrap();
        let saved_project_guid = proj.project_guid();

        save(&proj, &path).unwrap();
        let (reloaded, warnings2) = load(&path).unwrap();
        assert!(warnings2.is_empty());
        assert_eq!(reloaded.project_guid(), saved_project_guid);
        assert_eq!(reloaded.guid_of(1), Some(saved_room_guid));
        assert_eq!(reloaded.guid_of(10), Some(saved_wall_guid));
        assert_eq!(reloaded.guid_of(20), Some(saved_opening_guid));

        // 3. Copying via fragment + insert_fragment assigns fresh GUIDs to copies
        //    while keeping original GUIDs and internal links intact.
        let fragment = proj.fragment(&[crate::domain::element::Element::Room(1)]);
        let shifted = fragment
            .transformed(&crate::domain::transform::Transform::Translate(Point::new(
                6.0, 0.0,
            )))
            .unwrap();
        let pasted = proj.insert_fragment(&shifted).unwrap();
        assert_eq!(pasted.len(), 1);
        let copy_room_id = pasted[0].id();
        assert_ne!(copy_room_id, 1);
        let copy_room_guid = proj.guid_of(copy_room_id).unwrap();
        assert_ne!(copy_room_guid, saved_room_guid);
        assert_eq!(proj.guid_of(1), Some(saved_room_guid));
        // Copied opening points to a copied wall and has its own brand-new GUID.
        assert_eq!(proj.openings.len(), 2);
        let copy_opening = proj.openings.iter().find(|o| o.id != 20).unwrap();
        assert_ne!(copy_opening.wall_id, 10);
        assert_ne!(proj.guid_of(copy_opening.id), Some(saved_opening_guid));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn load_with_exceeded_memory_budget_refuses_cleanly_without_panic() {
        let mut project = Project::default();
        for i in 0..25 {
            let x = i as f64 * 2.0;
            project.add_wall(Point::new(x, 0.0), Point::new(x + 1.5, 0.0));
        }
        let path =
            std::env::temp_dir().join(format!("trazo-budget-refusal-{}.json", std::process::id()));
        save(&project, &path).unwrap();

        // Tiny simulated budget (4 MB with 1 MB/check fake meter) must abort mid-JSON cleanly.
        let tight_budget = crate::io::memory::testing::fake_budget(4_000_000);
        let err = load_with_budget(&path, &tight_budget, Vec::new()).unwrap_err();
        assert!(err.contains("excedeu o limite seguro"), "{err}");

        // Normal unlimited load still succeeds untouched.
        let (loaded, _) = load(&path).unwrap();
        assert_eq!(loaded.walls.len(), 25);
        let _ = fs::remove_file(path);
    }
}
