//! Building Lifecycle, Facility Management (7D O&M) & Carbon Lifecycle
//! Assessment (6D LCA) (`Phase 6.8`):
//! - Post-handover As-Built asset register linked to stable element GUIDs
//! - Preventive maintenance schedules following ABNT NBR 5674
//! - Embodied (A1–A3) & 50-year Operational (B6) carbon LCA (SIDAC / ICE)
//! - Renovation & handover history tracking + CSV O&M dossier export.

use serde::{Deserialize, Serialize};

use crate::domain::{
    comfort::energy::energy_report, construction::shopping::build_stage_shopping_list,
    model::Project,
};

/// Default design service life (VUP) per ABNT NBR 15575-1 (50 years).
pub const DEFAULT_SERVICE_LIFE_YEARS: u32 = 50;
/// Brazilian national grid average operational emission factor (kg CO2e / kWh, MCTI).
pub const DEFAULT_GRID_KG_CO2_PER_KWH: f64 = 0.085;

/// "24 meses", or that the warranty was not entered.
pub fn warranty_text(months: Option<u32>) -> String {
    match months {
        Some(months) => format!("{months} meses"),
        None => "não informada".to_owned(),
    }
}

/// Post-handover As-Built asset record linked to an element GUID.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssetRecord {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub element_guid: Option<String>,
    pub name: String,
    pub category: String,
    pub manufacturer: String,
    pub model: String,
    pub serial_number: String,
    pub install_date: String,
    /// The warranty, in months, once the person enters it: `None` until
    /// then, never a guess (review 12.1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warranty_months: Option<u32>,
    pub manual_ref: String,
    pub location: String,
    pub notes: String,
}

/// Preventive maintenance recurrence interval per ABNT NBR 5674.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaintenanceFrequency {
    Monthly,
    Quarterly,
    SemiAnnual,
    #[default]
    Annual,
    Triennial,
    Quinquennial,
}

impl MaintenanceFrequency {
    pub fn label(self) -> &'static str {
        match self {
            Self::Monthly => "Mensal",
            Self::Quarterly => "Trimestral",
            Self::SemiAnnual => "Semestral",
            Self::Annual => "Anual",
            Self::Triennial => "A cada 3 anos",
            Self::Quinquennial => "A cada 5 anos",
        }
    }
}

/// One preventive maintenance task following ABNT NBR 5674.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaintenanceTask {
    pub id: u64,
    pub system: String,
    pub title: String,
    pub frequency: MaintenanceFrequency,
    pub standard_ref: String,
    pub responsible: String,
    pub next_due_date: String,
    pub completed: bool,
}

/// Editable embodied carbon factor (`kg CO2e` per unit) for 6D LCA.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EmbodiedCarbonFactor {
    pub material_key: String,
    pub label: String,
    pub unit: String,
    pub kg_co2e_per_unit: f64,
    pub source: String,
}

impl Default for EmbodiedCarbonFactor {
    fn default() -> Self {
        Self {
            material_key: String::new(),
            label: String::new(),
            unit: "m³".to_owned(),
            kg_co2e_per_unit: 0.0,
            source: "SIDAC / ICE v3".to_owned(),
        }
    }
}

/// One post-handover renovation or retrofit history entry.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenovationEntry {
    pub id: u64,
    pub date: String,
    pub title: String,
    pub scope: String,
    pub contractor: String,
    pub cost_brl: f64,
    pub as_built_revision: String,
}

/// Complete 6D/7D building lifecycle & facility management state persisted in `Project`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BuildingLifecycle {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<AssetRecord>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub maintenance_tasks: Vec<MaintenanceTask>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub carbon_factors: Vec<EmbodiedCarbonFactor>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub renovations: Vec<RenovationEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handover_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_life_years: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grid_kg_co2_per_kwh: Option<f64>,
}

impl BuildingLifecycle {
    pub fn is_empty(&self) -> bool {
        self.assets.is_empty()
            && self.maintenance_tasks.is_empty()
            && self.carbon_factors.is_empty()
            && self.renovations.is_empty()
            && self.handover_date.is_none()
            && self.service_life_years.is_none()
            && self.grid_kg_co2_per_kwh.is_none()
    }

    pub fn next_asset_id(&self) -> u64 {
        self.assets.iter().map(|a| a.id).max().unwrap_or(0) + 1
    }

    pub fn next_renovation_id(&self) -> u64 {
        self.renovations.iter().map(|r| r.id).max().unwrap_or(0) + 1
    }
}

/// One material/energy row in the 6D LCA carbon footprint breakdown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LcaBreakdownRow {
    pub stage: String,
    pub label: String,
    pub quantity: f64,
    pub unit: String,
    pub factor_kg_co2e: f64,
    pub total_kg_co2e: f64,
}

/// Complete 6D Embodied + Operational Carbon Lifecycle Assessment report.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LcaReport {
    pub service_life_years: u32,
    pub floor_area_m2: f64,
    pub embodied_kg_co2e: f64,
    pub operational_annual_kg_co2e: f64,
    pub operational_lifetime_kg_co2e: f64,
    pub total_lifecycle_kg_co2e: f64,
    pub embodied_intensity_kg_m2: f64,
    pub lifecycle_intensity_kg_m2: f64,
    pub breakdown: Vec<LcaBreakdownRow>,
    pub summary: String,
}

/// Default SIDAC / ICE v3 embodied carbon factors for Brazilian construction materials.
pub fn default_embodied_carbon_factors() -> Vec<EmbodiedCarbonFactor> {
    vec![
        EmbodiedCarbonFactor {
            material_key: "concrete".to_owned(),
            label: "Concreto estrutural (C25–C30)".to_owned(),
            unit: "m³".to_owned(),
            kg_co2e_per_unit: 320.0,
            source: "SIDAC / NBR 12655".to_owned(),
        },
        EmbodiedCarbonFactor {
            material_key: "steel".to_owned(),
            label: "Aço CA-50 / CA-60".to_owned(),
            unit: "kg".to_owned(),
            kg_co2e_per_unit: 1.99,
            source: "SIDAC / ICE v3".to_owned(),
        },
        EmbodiedCarbonFactor {
            material_key: "masonry".to_owned(),
            label: "Alvenaria (blocos cerâmicos / concreto)".to_owned(),
            unit: "m²".to_owned(),
            kg_co2e_per_unit: 28.0,
            source: "SIDAC".to_owned(),
        },
        EmbodiedCarbonFactor {
            material_key: "mortar".to_owned(),
            label: "Argamassa de assentamento e reboco".to_owned(),
            unit: "m³".to_owned(),
            kg_co2e_per_unit: 195.0,
            source: "SIDAC".to_owned(),
        },
        EmbodiedCarbonFactor {
            material_key: "finishes".to_owned(),
            label: "Revestimentos cerâmicos, piso e pintura".to_owned(),
            unit: "m²".to_owned(),
            kg_co2e_per_unit: 14.5,
            source: "ICE v3".to_owned(),
        },
        EmbodiedCarbonFactor {
            material_key: "roofing".to_owned(),
            label: "Cobertura (madeira/aço + telhas)".to_owned(),
            unit: "m²".to_owned(),
            kg_co2e_per_unit: 22.0,
            source: "SIDAC / ICE v3".to_owned(),
        },
    ]
}

/// Computes the 6D Embodied (A1–A3) + Operational (B6) carbon LCA report from
/// the project's real quantities, structure, finishes, and energy simulation.
pub fn build_lca_report(project: &Project) -> LcaReport {
    let lc = &project.construction.lifecycle;
    let service_life = lc
        .service_life_years
        .unwrap_or(DEFAULT_SERVICE_LIFE_YEARS)
        .max(1);
    let grid_factor = lc
        .grid_kg_co2_per_kwh
        .unwrap_or(DEFAULT_GRID_KG_CO2_PER_KWH)
        .max(0.0);

    let defaults = default_embodied_carbon_factors();
    let factor_for = |key: &str, fallback: f64| -> f64 {
        lc.carbon_factors
            .iter()
            .chain(defaults.iter())
            .find(|f| f.material_key == key)
            .map(|f| f.kg_co2e_per_unit)
            .unwrap_or(fallback)
    };

    let shopping = build_stage_shopping_list(project);
    let takeoff = project.construction_takeoff_with_options(project.floors.levels.len() > 1, None);
    let energy = energy_report(project);

    let floor_area_m2: f64 = project
        .rooms
        .iter()
        .filter_map(|r| project.room_area(r))
        .sum::<f64>()
        .max(1.0);
    let wall_area_m2: f64 = project
        .walls
        .iter()
        .map(|w| w.length() * w.mean_height(project.wall_height))
        .sum();
    let roof_area_m2: f64 = if project.structure.roofs.is_empty() {
        floor_area_m2
    } else {
        project
            .structure
            .roofs
            .iter()
            .map(|r| (r.max.x - r.min.x).abs() * (r.max.y - r.min.y).abs())
            .sum()
    };

    let concrete_m3 =
        (shopping.summary.structural_concrete_m3 + shopping.summary.lean_concrete_m3).max(0.0);
    let steel_kg = shopping.summary.steel_ca50_kg.max(0.0);
    let mortar_m3 = takeoff.mortar_m3.max(0.0);

    let mut breakdown = Vec::new();
    let mut add_emb = |key: &str, label: &str, qty: f64, unit: &str, default_fac: f64| {
        if qty <= 1e-4 {
            return;
        }
        let fac = factor_for(key, default_fac);
        breakdown.push(LcaBreakdownRow {
            stage: "A1–A3 (Embutido)".to_owned(),
            label: label.to_owned(),
            quantity: qty,
            unit: unit.to_owned(),
            factor_kg_co2e: fac,
            total_kg_co2e: qty * fac,
        });
    };

    add_emb(
        "concrete",
        "Concreto estrutural e magro",
        concrete_m3,
        "m³",
        320.0,
    );
    add_emb("steel", "Armadura aço CA-50 / CA-60", steel_kg, "kg", 1.99);
    add_emb(
        "masonry",
        "Alvenaria de vedação/estrutural",
        wall_area_m2,
        "m²",
        28.0,
    );
    add_emb(
        "mortar",
        "Argamassa de assentamento e reboco",
        mortar_m3,
        "m³",
        195.0,
    );
    add_emb(
        "finishes",
        "Pisos, revestimentos e pintura",
        floor_area_m2,
        "m²",
        14.5,
    );
    add_emb("roofing", "Cobertura e telhado", roof_area_m2, "m²", 22.0);

    let embodied_kg_co2e: f64 = breakdown.iter().map(|r| r.total_kg_co2e).sum();

    // Net annual electricity consumption (after PV offset) in kWh/year.
    let net_annual_kwh = (energy.annual_consumption_kwh - energy.annual_pv_offset_kwh).max(0.0);
    let operational_annual_kg_co2e = net_annual_kwh * grid_factor;
    let operational_lifetime_kg_co2e = operational_annual_kg_co2e * f64::from(service_life);

    breakdown.push(LcaBreakdownRow {
        stage: format!("B6 (Operacional · {service_life} anos)"),
        label: "Energia elétrica líquida (pós-FV)".to_owned(),
        quantity: net_annual_kwh * f64::from(service_life),
        unit: "kWh".to_owned(),
        factor_kg_co2e: grid_factor,
        total_kg_co2e: operational_lifetime_kg_co2e,
    });

    let total_lifecycle_kg_co2e = embodied_kg_co2e + operational_lifetime_kg_co2e;
    let embodied_intensity_kg_m2 = embodied_kg_co2e / floor_area_m2;
    let lifecycle_intensity_kg_m2 = total_lifecycle_kg_co2e / floor_area_m2;

    let summary = format!(
        "LCA 6D ({service_life} anos · {:.1} m²): Embutido {:.1} tCO₂e ({:.0} kg/m²) + Operacional {:.1} tCO₂e = Total {:.1} tCO₂e ({:.0} kgCO₂e/m²).",
        floor_area_m2,
        embodied_kg_co2e / 1000.0,
        embodied_intensity_kg_m2,
        operational_lifetime_kg_co2e / 1000.0,
        total_lifecycle_kg_co2e / 1000.0,
        lifecycle_intensity_kg_m2
    );

    LcaReport {
        service_life_years: service_life,
        floor_area_m2,
        embodied_kg_co2e,
        operational_annual_kg_co2e,
        operational_lifetime_kg_co2e,
        total_lifecycle_kg_co2e,
        embodied_intensity_kg_m2,
        lifecycle_intensity_kg_m2,
        breakdown,
        summary,
    }
}

/// Generates a tailored ABNT NBR 5674 preventive maintenance schedule from the
/// active systems in `project`.
pub fn default_nbr5674_maintenance_plan(project: &Project) -> Vec<MaintenanceTask> {
    let mut tasks = vec![
        MaintenanceTask {
            id: 1,
            system: "Cobertura e Drenagem".to_owned(),
            title: "Limpeza de calhas, rufos, ralos e condutores pluviais".to_owned(),
            frequency: MaintenanceFrequency::SemiAnnual,
            standard_ref: "NBR 5674 / NBR 10844".to_owned(),
            responsible: "Equipe de manutenção predial".to_owned(),
            next_due_date: "+6 meses".to_owned(),
            completed: false,
        },
        MaintenanceTask {
            id: 2,
            system: "Elétrica (QDC / DR / DPS)".to_owned(),
            title: "Teste do botão DR, inspeção de DPS e reaperto de bornes no quadro".to_owned(),
            frequency: MaintenanceFrequency::SemiAnnual,
            standard_ref: "NBR 5674 / NBR 5410".to_owned(),
            responsible: "Eletricista habilitado".to_owned(),
            next_due_date: "+6 meses".to_owned(),
            completed: false,
        },
        MaintenanceTask {
            id: 3,
            system: "Hidrossanitário".to_owned(),
            title: "Limpeza e desinfecção do reservatório de água potável e caixa de gordura"
                .to_owned(),
            frequency: MaintenanceFrequency::SemiAnnual,
            standard_ref: "NBR 5674 / NBR 5626".to_owned(),
            responsible: "Empresa especializada".to_owned(),
            next_due_date: "+6 meses".to_owned(),
            completed: false,
        },
        MaintenanceTask {
            id: 4,
            system: "Impermeabilização".to_owned(),
            title: "Verificação de rejuntes em áreas molhadas, lajes e selantes de esquadrias"
                .to_owned(),
            frequency: MaintenanceFrequency::Annual,
            standard_ref: "NBR 5674 / NBR 9575".to_owned(),
            responsible: "Equipe de manutenção predial".to_owned(),
            next_due_date: "+12 meses".to_owned(),
            completed: false,
        },
        MaintenanceTask {
            id: 5,
            system: "SPDA (Para-raios)".to_owned(),
            title: "Inspeção visual e medição ôhmica do sistema de aterramento / SPDA".to_owned(),
            frequency: MaintenanceFrequency::Annual,
            standard_ref: "NBR 5419-3 / NBR 5674".to_owned(),
            responsible: "Engenheiro eletricista (ART)".to_owned(),
            next_due_date: "+12 meses".to_owned(),
            completed: false,
        },
        MaintenanceTask {
            id: 6,
            system: "Fachada e Pintura".to_owned(),
            title: "Lavagem, inspeção de fissuras e repintura protetiva de fachadas".to_owned(),
            frequency: MaintenanceFrequency::Triennial,
            standard_ref: "NBR 5674 / NBR 15575".to_owned(),
            responsible: "Empresa especializada".to_owned(),
            next_due_date: "+36 meses".to_owned(),
            completed: false,
        },
        MaintenanceTask {
            id: 7,
            system: "Estrutura".to_owned(),
            title: "Vistoria estrutural de pilares, vigas, lajes e sinais de carbonatação/corrosão"
                .to_owned(),
            frequency: MaintenanceFrequency::Quinquennial,
            standard_ref: "NBR 5674 / NBR 6118".to_owned(),
            responsible: "Engenheiro civil (ART)".to_owned(),
            next_due_date: "+60 meses".to_owned(),
            completed: false,
        },
    ];

    if !project.structure.roofs.is_empty() {
        let next_id = tasks.len() as u64 + 1;
        tasks.push(MaintenanceTask {
            id: next_id,
            system: "Telhado".to_owned(),
            title: "Inspeção de telhas trincadas, fixações e madeiramento da cobertura".to_owned(),
            frequency: MaintenanceFrequency::Annual,
            standard_ref: "NBR 5674".to_owned(),
            responsible: "Equipe de manutenção predial".to_owned(),
            next_due_date: "+12 meses".to_owned(),
            completed: false,
        });
    }

    tasks
}

/// Fixtures worth an O&M record: the building's equipment, not its
/// furniture, the household's appliances, outlets and lights, or its
/// structure (review 12.2).
fn is_equipment(kind: crate::domain::fixtures::FixtureKind) -> bool {
    use crate::domain::fixtures::FixtureKind;
    matches!(
        kind,
        FixtureKind::AcSplit
            | FixtureKind::HvacCondenser
            | FixtureKind::Panel
            | FixtureKind::TelecomRack
            | FixtureKind::WifiAp
            | FixtureKind::WaterTank
            | FixtureKind::HeavyEquipment
    )
}

/// Registers every piece of equipment of the model not yet in the As-Built
/// asset register (review 12.2): the equipment fixtures of every floor,
/// linked to their GUIDs, and the plumbing pumps and reservoirs. Nothing is
/// left out for a count, and nothing is registered twice.
pub fn populate_default_assets(project: &mut Project) -> usize {
    project.ensure_all_guids();
    let lifecycle = &project.construction.lifecycle;
    let registered_guids: std::collections::HashSet<String> = lifecycle
        .assets
        .iter()
        .filter_map(|a| a.element_guid.clone())
        .collect();
    let registered_names: std::collections::HashSet<String> =
        lifecycle.assets.iter().map(|a| a.name.clone()).collect();
    let several_floors = project.floors.levels.len() > 1;
    let open_floor = project.active_floor().map(|f| f.name.clone());
    let mut fixtures: Vec<(&crate::domain::fixtures::Fixture, Option<String>)> = project
        .fixtures
        .iter()
        .map(|f| (f, open_floor.clone()))
        .collect();
    for level in &project.floors.levels {
        if Some(level.id) != project.floors.active_floor_id {
            fixtures.extend(
                level
                    .data
                    .fixtures
                    .iter()
                    .map(|f| (f, Some(level.name.clone()))),
            );
        }
    }
    // (GUID, name, category, location)
    let mut candidates: Vec<(Option<String>, String, String, String)> = Vec::new();
    for (fixture, floor) in fixtures {
        if !is_equipment(fixture.kind) {
            continue;
        }
        let Some(guid) = project.guid_of(fixture.id).map(|g| g.to_string()) else {
            continue;
        };
        if registered_guids.contains(&guid) {
            continue;
        }
        let category = fixture.kind.label().to_owned();
        let location = match floor {
            Some(floor) if several_floors => floor,
            _ => project.name.clone(),
        };
        candidates.push((
            Some(guid),
            format!("{category} #{}", fixture.id),
            category,
            location,
        ));
    }
    for equipment in &project.plumbing.equipment {
        if !(equipment.kind.is_pump() || equipment.kind.is_tank()) {
            continue;
        }
        let category = equipment.kind.label().to_owned();
        let name = if equipment.label.trim().is_empty() {
            format!("{category} #{}", equipment.id)
        } else {
            format!("{category} {}", equipment.label.trim())
        };
        if registered_names.contains(&name) {
            continue;
        }
        candidates.push((None, name, category, project.name.clone()));
    }

    let install_date = project
        .construction
        .lifecycle
        .handover_date
        .clone()
        .unwrap_or_else(|| "As-Built".to_owned());
    let added = candidates.len();
    for (element_guid, name, category, location) in candidates {
        let id = project.construction.lifecycle.next_asset_id();
        project.construction.lifecycle.assets.push(AssetRecord {
            id,
            element_guid,
            name,
            category,
            install_date: install_date.clone(),
            warranty_months: None,
            manual_ref: "Manual do Proprietário (NBR 14037)".to_owned(),
            location,
            ..AssetRecord::default()
        });
    }
    added
}

/// Exports the 6D/7D As-Built asset register, NBR 5674 maintenance schedule,
/// and LCA carbon summary as semicolon-delimited UTF-8 CSV.
pub fn lifecycle_om_csv(project: &Project) -> String {
    let lc = &project.construction.lifecycle;
    let lca = build_lca_report(project);
    let mut out = String::from(
        "Secao;ID;Nome/Titulo;Categoria/Sistema;Referencia/GUID;Detalhe;Valor/Status\n",
    );
    let esc = |s: &str| s.replace(';', ",").replace(['\n', '\r'], " ");

    for a in &lc.assets {
        out.push_str(&format!(
            "Ativo As-Built;{};{};{};{};Garantia {} ({});{}\n",
            a.id,
            esc(&a.name),
            esc(&a.category),
            esc(a.element_guid.as_deref().unwrap_or("—")),
            warranty_text(a.warranty_months),
            esc(&a.serial_number),
            esc(&a.manual_ref)
        ));
    }
    for t in &lc.maintenance_tasks {
        out.push_str(&format!(
            "Manutencao NBR 5674;{};{};{};{};{};{}\n",
            t.id,
            esc(&t.title),
            esc(&t.system),
            esc(&t.standard_ref),
            t.frequency.label(),
            if t.completed {
                "Concluida"
            } else {
                &t.next_due_date
            }
        ));
    }
    for r in &lc.renovations {
        out.push_str(&format!(
            "Reforma/Historico;{};{};{};{};{};R$ {:.2}\n",
            r.id,
            esc(&r.title),
            esc(&r.scope),
            esc(&r.as_built_revision),
            esc(&r.date),
            r.cost_brl
        ));
    }
    for row in &lca.breakdown {
        out.push_str(&format!(
            "LCA 6D;—;{};{};{:.2} {};{:.2} kgCO2e/un;{:.1} kgCO2e\n",
            esc(&row.label),
            esc(&row.stage),
            row.quantity,
            esc(&row.unit),
            row.factor_kg_co2e,
            row.total_kg_co2e
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::samples::SampleProject;

    #[test]
    fn no_warranty_is_made_up_for_a_generated_asset() {
        let mut p = Project::default();
        let board = crate::domain::fixtures::FixtureKind::Panel;
        let (width, depth) = board.default_size();
        p.add_fixture(
            board,
            crate::domain::geometry::Point::new(0.5, 0.5),
            width,
            depth,
            0,
        )
        .unwrap();
        assert_eq!(populate_default_assets(&mut p), 1);
        // It used to be 24 months for every asset.
        let assets = &p.construction.lifecycle.assets;
        assert!(assets.iter().all(|a| a.warranty_months.is_none()));
        assert!(lifecycle_om_csv(&p).contains("Garantia não informada"));
        // An older file, with its number, still reads.
        let old: AssetRecord =
            serde_json::from_str(r#"{"id":1,"name":"QDC","warranty_months":24}"#).unwrap();
        assert_eq!(old.warranty_months, Some(24));
        let unknown: AssetRecord = serde_json::from_str(r#"{"id":2,"name":"Bomba"}"#).unwrap();
        assert_eq!(unknown.warranty_months, None);
        assert_eq!(warranty_text(Some(60)), "60 meses");
    }

    #[test]
    fn every_piece_of_equipment_on_every_floor_is_registered_and_nothing_else() {
        use crate::domain::fixtures::FixtureKind;
        use crate::domain::geometry::Point;
        use crate::domain::plumbing::equipment::{EquipmentKind, PlumbingEquipment, SystemClass};
        let mut p = Project::default();
        p.add_fixture(FixtureKind::Sofa, Point::new(0.0, 0.0), 2.0, 0.9, 0)
            .unwrap();
        p.add_fixture(FixtureKind::Column, Point::new(3.0, 0.0), 0.2, 0.2, 0)
            .unwrap();
        for i in 0..30 {
            p.add_fixture(
                FixtureKind::AcSplit,
                Point::new(f64::from(i) * 1.5, 5.0),
                0.9,
                0.3,
                0,
            )
            .unwrap();
        }
        // A board on another floor.
        let ground = p.ensure_default_floor();
        p.add_floor("Superior", true, false);
        let (width, depth) = FixtureKind::Panel.default_size();
        p.add_fixture(FixtureKind::Panel, Point::new(1.0, 1.0), width, depth, 0)
            .unwrap();
        p.switch_floor(ground).unwrap();
        // A pump and a valve in the plumbing.
        let equipment = |id: u64, kind: EquipmentKind| PlumbingEquipment {
            id,
            kind,
            at: Point::new(8.0, 8.0),
            z_m: 0.0,
            system: SystemClass::Cold,
            dn_mm: None,
            volume_l: None,
            height_m: None,
            flow_l_s: None,
            head_m: None,
            label: String::new(),
        };
        p.plumbing.equipment = vec![
            equipment(9001, EquipmentKind::SupplyPump),
            equipment(9002, EquipmentKind::GateValve),
        ];

        // All 30 air conditioners, the board upstairs and the pump: it used
        // to stop at 24 records taken from any fixture.
        assert_eq!(populate_default_assets(&mut p), 32);
        let assets = &p.construction.lifecycle.assets;
        let category = |kind: FixtureKind| kind.label();
        assert!(
            !assets
                .iter()
                .any(|a| a.category == category(FixtureKind::Sofa))
        );
        assert!(
            !assets
                .iter()
                .any(|a| a.category == category(FixtureKind::Column))
        );
        assert!(
            assets
                .iter()
                .any(|a| a.category == category(FixtureKind::Panel) && a.location == "Superior")
        );
        assert!(
            assets
                .iter()
                .any(|a| a.category == EquipmentKind::SupplyPump.label())
        );
        assert!(
            !assets
                .iter()
                .any(|a| a.category == EquipmentKind::GateValve.label())
        );
        // Nothing twice.
        assert_eq!(populate_default_assets(&mut p), 0);
    }

    #[test]
    fn lifecycle_6d_lca_assets_nbr5674_maintenance_and_csv_work() {
        let mut p = SampleProject::CasaTerrea.build();
        p.generate_structure();
        // The sample house has no equipment of its own: give it a board.
        let mut board = p.fixtures[0];
        board.id = p.id();
        board.kind = crate::domain::fixtures::FixtureKind::Panel;
        p.fixtures.push(board);

        let added = populate_default_assets(&mut p);
        assert!(added > 0);
        assert!(
            p.construction
                .lifecycle
                .assets
                .iter()
                .all(|a| a.element_guid.is_some())
        );

        let plan = default_nbr5674_maintenance_plan(&p);
        assert!(plan.len() >= 7);
        p.construction.lifecycle.maintenance_tasks = plan;

        p.construction.lifecycle.renovations.push(RenovationEntry {
            id: 1,
            date: "2028-04-10".to_owned(),
            title: "Instalação de energia solar fotovoltaica".to_owned(),
            scope: "Cobertura e quadro geral".to_owned(),
            contractor: "Solar Engenharia".to_owned(),
            cost_brl: 18_500.0,
            as_built_revision: "Rev. 02".to_owned(),
        });

        let lca = build_lca_report(&p);
        assert!(lca.embodied_kg_co2e > 1_000.0);
        assert!(lca.total_lifecycle_kg_co2e >= lca.embodied_kg_co2e);
        assert!(lca.embodied_intensity_kg_m2 > 10.0);
        assert!(!lca.breakdown.is_empty());

        let csv = lifecycle_om_csv(&p);
        assert!(csv.contains("Ativo As-Built"));
        assert!(csv.contains("Manutencao NBR 5674"));
        assert!(csv.contains("LCA 6D"));

        // Round-trip persistence inside Project JSON.
        let json = serde_json::to_string(&p).unwrap();
        let loaded: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(
            loaded.construction.lifecycle.assets.len(),
            p.construction.lifecycle.assets.len()
        );
        assert_eq!(loaded.construction.lifecycle.renovations.len(), 1);
    }
}
