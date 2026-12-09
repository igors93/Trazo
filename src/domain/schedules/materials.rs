//! Masonry & materials schedule (*Quadro de Materiais e Alvenaria*), using
//! each wall's own masonry height and `Masonry::blocks_per_square_metre` (B20).

use std::collections::BTreeMap;

use super::{ScheduleConfig, ScheduleTable, fmt_area, fmt_len};
use crate::domain::decimal::DecimalCommas;
use crate::domain::{geometry::polygon_area, masonry::Masonry, model::Project};

type MasonryKey = (String, i32, i32, i32, i32);

struct MasonryGroup {
    name: String,
    thickness_cm: f64,
    blocks_per_m2: f64,
    net_area_m2: f64,
    blocks: f64,
}

fn group_key(masonry: &Masonry) -> MasonryKey {
    (
        masonry.name.clone(),
        (masonry.block_width * 1000.0).round() as i32,
        (masonry.block_length * 1000.0).round() as i32,
        (masonry.block_height * 1000.0).round() as i32,
        (masonry.joint * 1000.0).round() as i32,
    )
}

pub fn build_materials_schedule(project: &Project, config: &ScheduleConfig) -> ScheduleTable {
    let waste_factor = 1.0 + config.waste_percent.clamp(0.0, 50.0) / 100.0;
    let wall_height = project.wall_height.max(0.5);
    let mut total_wall_len = 0.0;
    let mut total_net_wall_area = 0.0;
    let mut total_blocks = 0.0;
    let mut groups: Vec<(MasonryKey, MasonryGroup)> = Vec::new();

    for wall in &project.walls {
        total_wall_len += wall.length();
        let net = project.wall_net_area(wall);
        total_net_wall_area += net;
        let masonry = wall.masonry.as_ref().unwrap_or(&project.masonry);
        let rate = masonry.blocks_per_square_metre();
        let blocks = net * rate;
        total_blocks += blocks;

        let key = group_key(masonry);
        if let Some((_, entry)) = groups.iter_mut().find(|(k, _)| *k == key) {
            entry.net_area_m2 += net;
            entry.blocks += blocks;
        } else {
            groups.push((
                key,
                MasonryGroup {
                    name: masonry.name.clone(),
                    thickness_cm: masonry.thickness() * 100.0,
                    blocks_per_m2: rate,
                    net_area_m2: net,
                    blocks,
                },
            ));
        }
    }

    let blocks_with_waste = (total_blocks * waste_factor).ceil() as u64;
    let waste_label = format!("{:.0}%", config.waste_percent.clamp(0.0, 50.0));
    let mut rows = Vec::new();

    if groups.len() == 1 {
        let g = &groups[0].1;
        rows.push(vec![
            "Alvenaria".to_owned(),
            g.name.clone(),
            format!("{:.1} cm · {:.1} un./m²", g.thickness_cm, g.blocks_per_m2).decimal_commas(),
        ]);
    } else if groups.is_empty() {
        rows.push(vec![
            "Alvenaria padrão".to_owned(),
            project.masonry.name.clone(),
            format!(
                "{:.1} cm · {:.1} un./m²",
                project.masonry.thickness() * 100.0,
                project.masonry.blocks_per_square_metre()
            )
            .decimal_commas(),
        ]);
    } else {
        for (_, g) in &groups {
            let with_waste = (g.blocks * waste_factor).ceil() as u64;
            rows.push(vec![
                format!("Alvenaria · {}", g.name),
                format!("{with_waste} un."),
                format!(
                    "{} · {:.1} cm · {:.1} un./m²",
                    fmt_area(g.net_area_m2),
                    g.thickness_cm,
                    g.blocks_per_m2
                )
                .decimal_commas(),
            ]);
        }
    }

    rows.push(vec![
        "Extensão total de paredes".to_owned(),
        fmt_len(total_wall_len),
        format!("Pé-direito {}", fmt_len(wall_height)),
    ]);
    rows.push(vec![
        "Área líquida de alvenaria".to_owned(),
        fmt_area(total_net_wall_area),
        "Descontando vãos".to_owned(),
    ]);
    rows.push(vec![
        format!("Blocos estimados (+{waste_label} perda)"),
        format!("{blocks_with_waste} un."),
        format!("Base: {} un.", total_blocks.ceil() as u64),
    ]);

    ScheduleTable {
        title: "Quadro de Materiais e Alvenaria".to_owned(),
        headers: vec![
            "Especificação".to_owned(),
            "Quantidade".to_owned(),
            "Observação".to_owned(),
        ],
        rows,
        footer: None,
    }
}

/// Consolidated per-layer material area (m²) and volume (m³) across composite
/// walls, floor slabs, and roofs (Phase 5.5).
#[derive(Clone, Debug, PartialEq)]
pub struct LayerMaterialTakeoff {
    pub scope: &'static str,
    pub material_name: String,
    pub role_label: String,
    pub thickness_cm: f64,
    pub area_m2: f64,
    pub volume_m3: f64,
}

/// Computes per-layer material areas (m²) and volumes (m³) for every composite
/// wall assembly (or default masonry layers), floor slabs, and roofs.
pub fn compute_layer_material_takeoff(project: &Project) -> Vec<LayerMaterialTakeoff> {
    // Keyed by (scope, material_name, role_label, thickness_mm_rounded)
    let mut map: BTreeMap<(&'static str, String, String, i32), LayerMaterialTakeoff> =
        BTreeMap::new();

    let mut add = |scope: &'static str, name: &str, role: &str, thick_m: f64, area_m2: f64| {
        if area_m2 <= 1e-6 || thick_m <= 1e-6 {
            return;
        }
        let thick_mm = (thick_m * 1000.0).round() as i32;
        let key = (scope, name.to_owned(), role.to_owned(), thick_mm);
        let entry = map.entry(key).or_insert_with(|| LayerMaterialTakeoff {
            scope,
            material_name: name.to_owned(),
            role_label: role.to_owned(),
            thickness_cm: thick_m * 100.0,
            area_m2: 0.0,
            volume_m3: 0.0,
        });
        entry.area_m2 += area_m2;
        entry.volume_m3 += area_m2 * thick_m;
    };

    // 1. Composite wall layers (or masonry core + plaster layers when no explicit assembly).
    for wall in &project.walls {
        let net_area = project.wall_net_area(wall);
        if net_area <= 1e-6 {
            continue;
        }
        if let Some(asm) = &wall.assembly
            && !asm.layers.is_empty()
        {
            for layer in &asm.layers {
                add(
                    "Parede",
                    &layer.name,
                    layer.role.label(),
                    layer.thickness_m,
                    net_area,
                );
            }
        } else {
            let m = wall.masonry.as_ref().unwrap_or(&project.masonry);
            if m.plaster > 1e-4 {
                add(
                    "Parede",
                    "Reboco / Emboço (2 faces)",
                    "Revestimento",
                    m.plaster,
                    net_area * 2.0,
                );
            }
            add(
                "Parede",
                &m.name,
                "Alvenaria / Núcleo",
                m.block_width,
                net_area,
            );
        }
    }

    // 2. Floor slabs (structural concrete + leveling screed across room areas).
    let slab_area: f64 = project
        .rooms
        .iter()
        .filter_map(|r| project.room_area(r))
        .sum();
    if slab_area > 1e-4 {
        let slab_thick = project
            .active_floor()
            .map(|f| f.slab_thickness_m)
            .unwrap_or(0.12)
            .max(0.05);
        add(
            "Laje",
            "Laje de concreto armado",
            "Estrutura",
            slab_thick,
            slab_area,
        );
        add(
            "Laje",
            "Contrapiso de regularização",
            "Acabamento",
            0.03,
            slab_area,
        );
    }

    // 3. Roofs (sloped covering + thermal/waterproofing underlay + structural deck).
    for roof in &project.structure.roofs {
        let rw = (roof.max.x - roof.min.x).abs() + 2.0 * roof.overhang_m;
        let rd = (roof.max.y - roof.min.y).abs() + 2.0 * roof.overhang_m;
        let plan = rw * rd;
        if plan > 1e-4 {
            let rise = (roof.high_m - roof.low_m).abs();
            let half_run = (rw.min(rd) * 0.5).max(0.5);
            let slope_factor = (1.0 + (rise / half_run).powi(2)).sqrt();
            let sloped = plan * slope_factor;
            add("Cobertura", roof.tile.label(), "Telhamento", 0.025, sloped);
            add(
                "Cobertura",
                "Manta térmica / subcobertura",
                "Isolamento",
                0.005,
                sloped,
            );
        }
    }
    for sr in &project.skeleton_roofs {
        let plan = polygon_area(&sr.outline);
        if plan > 1e-4 {
            let slope = (sr.pitch_percent / 100.0).max(0.0);
            let sloped = plan * (1.0 + slope * slope).sqrt();
            add("Cobertura", sr.tile.label(), "Telhamento", 0.025, sloped);
            add(
                "Cobertura",
                "Manta térmica / subcobertura",
                "Isolamento",
                0.005,
                sloped,
            );
        }
    }

    map.into_values().collect()
}

/// Builds the technical sheet schedule for per-layer material areas & volumes.
pub fn build_layer_takeoff_schedule(project: &Project) -> ScheduleTable {
    let items = compute_layer_material_takeoff(project);
    let mut total_area = 0.0;
    let mut total_vol = 0.0;
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|it| {
            total_area += it.area_m2;
            total_vol += it.volume_m3;
            vec![
                it.scope.to_owned(),
                it.material_name.clone(),
                it.role_label.clone(),
                format!("{:.1} cm", it.thickness_cm).decimal_commas(),
                fmt_area(it.area_m2),
                format!("{:.3} m³", it.volume_m3).decimal_commas(),
            ]
        })
        .collect();
    ScheduleTable {
        title: "Levantamento de Materiais por Camada".to_owned(),
        headers: vec![
            "Sistema".to_owned(),
            "Material / Camada".to_owned(),
            "Função".to_owned(),
            "Espessura".to_owned(),
            "Área (m²)".to_owned(),
            "Volume (m³)".to_owned(),
        ],
        rows,
        footer: Some(vec![
            "Total".to_owned(),
            format!("{} camadas", items.len()),
            String::new(),
            String::new(),
            fmt_area(total_area),
            format!("{total_vol:.3} m³").decimal_commas(),
        ]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    #[test]
    fn materials_schedule_uses_each_walls_block_height_and_masonry_name() {
        // Default masonry: Tijolo cerâmico 6 furos (em pé), 9 × 19 × 14 cm, joint 1 cm
        // → 1 / (0.20 × 0.15) = 33.333... blocks/m² (NOT 25 blocks/m² from fixed 19 cm height!).
        let mut project = Project::default();
        project.wall_height = 3.0;
        project.set_terrain(Point::new(-1.0, -1.0), Point::new(10.0, 10.0));
        project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        // Net area = 4.0 × 3.0 = 12.0 m² → base blocks = 12.0 / (0.20 × 0.15) = 400 un.
        // With 10% waste → 440 un.
        let cfg = ScheduleConfig::default();
        let table = build_materials_schedule(&project, &cfg);
        let blocks_row = table
            .rows
            .iter()
            .find(|r| r[0].starts_with("Blocos estimados"))
            .unwrap();
        assert_eq!(blocks_row[1], "440 un.");
        assert_eq!(blocks_row[2], "Base: 400 un.");

        // Add a second wall with an explicit per-wall masonry override (39 × 19 × 14 concrete block,
        // 12.5 blocks/m²): the schedule must list both masonries and sum their exact block counts.
        let w2 = project
            .add_wall(Point::new(0.0, 2.0), Point::new(4.0, 2.0))
            .unwrap();
        let concrete_block = Masonry::presets()
            .into_iter()
            .find(|m| (m.block_length - 0.39).abs() < 1e-3 && (m.block_height - 0.19).abs() < 1e-3)
            .expect("39×19 concrete block preset");
        let expected_w2_blocks = 12.0 * concrete_block.blocks_per_square_metre();
        let concrete_name = concrete_block.name.clone();
        project
            .walls
            .iter_mut()
            .find(|w| w.id == w2)
            .unwrap()
            .masonry = Some(concrete_block);

        let mixed = build_materials_schedule(&project, &cfg);
        assert!(
            mixed
                .rows
                .iter()
                .any(|r| r[0].contains(&project.masonry.name))
        );
        assert!(mixed.rows.iter().any(|r| r[0].contains(&concrete_name)));
        let expected_base = (400.0 + expected_w2_blocks).ceil() as u64;
        let expected_waste = ((400.0 + expected_w2_blocks) * 1.10).ceil() as u64;
        let mixed_blocks = mixed
            .rows
            .iter()
            .find(|r| r[0].starts_with("Blocos estimados"))
            .unwrap();
        assert_eq!(mixed_blocks[1], format!("{expected_waste} un."));
        assert_eq!(mixed_blocks[2], format!("Base: {expected_base} un."));
    }

    #[test]
    fn layer_material_takeoff_computes_composite_wall_slab_and_roof_volumes() {
        use crate::domain::wall_layers::{WallAssembly, WallLayer, WallLayerRole};

        let mut project = Project::default();
        project.wall_height = 3.0;
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        // Attach a 3-layer composite assembly (2 cm plaster + 14 cm block + 4 cm acoustic wool) to wall 0 (length 4 m -> 12 m²).
        project.walls[0].assembly = Some(WallAssembly {
            name: "Parede Acústica".to_owned(),
            layers: vec![
                WallLayer::new("Reboco", WallLayerRole::Plaster, 2.0),
                WallLayer::new("Bloco 14", WallLayerRole::Structure, 14.0),
                WallLayer::new("Lã de rocha", WallLayerRole::Insulation, 4.0),
            ],
        });

        let items = compute_layer_material_takeoff(&project);
        let wool = items
            .iter()
            .find(|i| i.material_name == "Lã de rocha")
            .expect("insulation layer must appear");
        assert!((wool.area_m2 - 12.0).abs() < 1e-6);
        assert!((wool.volume_m3 - 12.0 * 0.04).abs() < 1e-6);

        // Floor slab for 4×3 = 12 m² room at 0.12 m thickness -> 1.44 m³.
        let slab = items
            .iter()
            .find(|i| i.scope == "Laje" && i.material_name.contains("concreto"))
            .expect("slab layer must appear");
        assert!((slab.area_m2 - 12.0).abs() < 1e-6);
        assert!((slab.volume_m3 - 1.44).abs() < 1e-6);

        let table = build_layer_takeoff_schedule(&project);
        assert_eq!(table.headers.len(), 6);
        assert!(table.footer.is_some());
    }
}
