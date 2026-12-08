//! Room finishes, wall/floor/ceiling coverings, baseboards (rodapés) and
//! per-room architectural specifications with automatic material quantities.

use serde::{Deserialize, Serialize};

use super::{
    geometry::polygon_perimeter,
    hatch::{HatchPattern, HatchStyle},
    model::{OpeningKind, Project, Room},
    schedules::ScheduleTable,
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomFinishes {
    pub floor: String,
    pub wall: String,
    pub ceiling: String,
    /// Suspended ceiling plenum drop below structural soffit, metres (4.3).
    #[serde(default)]
    pub ceiling_drop_m: f64,
    pub baseboard: String,
    #[serde(default = "default_baseboard_cm")]
    pub baseboard_height_cm: f64,
    #[serde(default)]
    pub waterproofing: bool,
    pub notes: String,
}

fn default_baseboard_cm() -> f64 {
    10.0
}

impl RoomFinishes {
    pub fn is_empty(&self) -> bool {
        self.floor.trim().is_empty()
            && self.wall.trim().is_empty()
            && self.ceiling.trim().is_empty()
            && self.baseboard.trim().is_empty()
            && self.notes.trim().is_empty()
            && !self.waterproofing
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomFinishPreset {
    SocialPorcelanato,
    DormitorioMadeira,
    AreaMolhadaBanheiro,
    CozinhaAreaServico,
    AreaExternaVaranda,
}

impl RoomFinishPreset {
    pub const ALL: [RoomFinishPreset; 5] = [
        RoomFinishPreset::SocialPorcelanato,
        RoomFinishPreset::DormitorioMadeira,
        RoomFinishPreset::AreaMolhadaBanheiro,
        RoomFinishPreset::CozinhaAreaServico,
        RoomFinishPreset::AreaExternaVaranda,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SocialPorcelanato => "Área social (Porcelanato 60×60)",
            Self::DormitorioMadeira => "Dormitório (Piso vinílico / madeira)",
            Self::AreaMolhadaBanheiro => "Banheiro (Área molhada)",
            Self::CozinhaAreaServico => "Cozinha / Área de serviço",
            Self::AreaExternaVaranda => "Varanda / Área externa",
        }
    }

    pub fn build(self) -> (RoomFinishes, HatchStyle) {
        match self {
            Self::SocialPorcelanato => (
                RoomFinishes {
                    floor: "Porcelanato acetinado 60×60 cm".to_owned(),
                    wall: "Pintura acrílica fosca sobre massa corrida".to_owned(),
                    ceiling: "Forro de gesso acartonado com pintura PVA".to_owned(),
                    ceiling_drop_m: 0.20,
                    baseboard: "Poliestireno branco".to_owned(),
                    baseboard_height_cm: 10.0,
                    waterproofing: false,
                    notes: "Argamassa AC-II, junta 2 mm".to_owned(),
                },
                HatchStyle::for_pattern(HatchPattern::StoneGrid),
            ),
            Self::DormitorioMadeira => (
                RoomFinishes {
                    floor: "Piso vinílico / laminado amadeirado".to_owned(),
                    wall: "Pintura acrílica fosca".to_owned(),
                    ceiling: "Forro de gesso liso".to_owned(),
                    ceiling_drop_m: 0.18,
                    baseboard: "MDF / Poliestireno branco".to_owned(),
                    baseboard_height_cm: 10.0,
                    waterproofing: false,
                    notes: "Contrapiso autonivelante".to_owned(),
                },
                HatchStyle::for_pattern(HatchPattern::WoodPlank),
            ),
            Self::AreaMolhadaBanheiro => (
                RoomFinishes {
                    floor: "Porcelanato antiderrapante 60×60 cm".to_owned(),
                    wall: "Revestimento cerâmico até o teto".to_owned(),
                    ceiling: "Forro de gesso resistente à umidade (RU)".to_owned(),
                    ceiling_drop_m: 0.22,
                    baseboard: "Sem rodapé (parede azulejada)".to_owned(),
                    baseboard_height_cm: 0.0,
                    waterproofing: true,
                    notes: "Impermeabilização piso + h=1,80 m no box; rejunte epóxi".to_owned(),
                },
                HatchStyle::for_pattern(HatchPattern::CeramicGrid),
            ),
            Self::CozinhaAreaServico => (
                RoomFinishes {
                    floor: "Porcelanato / cerâmica 60×60 cm".to_owned(),
                    wall: "Revestimento cerâmico nas paredes hidráulicas".to_owned(),
                    ceiling: "Forro de gesso acartonado".to_owned(),
                    ceiling_drop_m: 0.20,
                    baseboard: "Porcelanato do piso".to_owned(),
                    baseboard_height_cm: 7.0,
                    waterproofing: true,
                    notes: "Argamassa AC-III; caimento para ralo na área de serviço".to_owned(),
                },
                HatchStyle::for_pattern(HatchPattern::CeramicGrid),
            ),
            Self::AreaExternaVaranda => (
                RoomFinishes {
                    floor: "Porcelanato externo antiderrapante (EXT)".to_owned(),
                    wall: "Textura acrílica hidrorrepelente".to_owned(),
                    ceiling: "Laje aparente com selador e pintura acrílica".to_owned(),
                    ceiling_drop_m: 0.0,
                    baseboard: "Porcelanato externo".to_owned(),
                    baseboard_height_cm: 10.0,
                    waterproofing: true,
                    notes: "Caimento mínimo 1% para dreno".to_owned(),
                },
                HatchStyle::for_pattern(HatchPattern::StoneGrid),
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoomFinishQuantities {
    pub floor_area_m2: f64,
    pub floor_with_waste_m2: f64,
    pub wall_net_area_m2: f64,
    /// Net internal wall finish area with +10% cutting/application waste, m².
    pub wall_with_waste_m2: f64,
    pub ceiling_area_m2: f64,
    pub baseboard_linear_m: f64,
    /// Waterproofing area when enabled on the room (floor + wet perimeter upturn), m².
    pub waterproofing_m2: f64,
}

impl Project {
    pub fn set_room_finishes(
        &mut self,
        room_id: u64,
        finishes: Option<RoomFinishes>,
    ) -> Result<(), String> {
        let room = self
            .rooms
            .iter_mut()
            .find(|r| r.id == room_id)
            .ok_or_else(|| "Cômodo não encontrado.".to_owned())?;
        room.finishes = finishes.filter(|f| !f.is_empty());
        Ok(())
    }

    pub fn apply_room_finish_preset(
        &mut self,
        room_id: u64,
        preset: RoomFinishPreset,
    ) -> Result<(), String> {
        let (finishes, hatch) = preset.build();
        let room = self
            .rooms
            .iter_mut()
            .find(|r| r.id == room_id)
            .ok_or_else(|| "Cômodo não encontrado.".to_owned())?;
        room.finishes = Some(finishes);
        room.hatch = Some(hatch);
        Ok(())
    }

    /// Computes practical finish quantities (floor + 10% waste, net wall area
    /// using each wall's real height, wall + 10% waste, ceiling area, linear
    /// baseboard subtracting door/gap spans, and waterproofing area when active).
    pub fn room_finish_quantities(&self, room: &Room) -> Option<RoomFinishQuantities> {
        let floor_area_m2 = self
            .room_usable_area(room)
            .or_else(|| self.room_area(room))?;
        let outline = self.room_outline(room)?;
        // Separation lines (T-25) take no paint nor baseboard; shafts (T-25)
        // cut the floor and the ceiling.
        let perimeter = (polygon_perimeter(&outline) - self.room_separator_length(room)).max(0.0);
        let floor_area_m2 = (floor_area_m2 - self.shaft_area_inside(&outline)).max(0.0);
        let storey_h = self.wall_height.max(2.0);

        // Compute gross wall area using each enclosing wall's actual mean height (#145)
        // when the room lists explicit wall_ids; fallback to perimeter × storey_h.
        let wall_gross_area = if !room.wall_ids.is_empty() {
            let mut sum_len = 0.0;
            let mut sum_area = 0.0;
            for &wid in &room.wall_ids {
                if let Some(w) = self.walls.iter().find(|w| w.id == wid) {
                    let len = w.length();
                    sum_len += len;
                    sum_area += len * w.mean_height(storey_h);
                }
            }
            if sum_len > 1e-6 {
                // Scale gently to the room's actual inner outline perimeter so shared
                // longer walls don't over-count beyond this room's boundary.
                perimeter * (sum_area / sum_len)
            } else {
                perimeter * storey_h
            }
        } else {
            perimeter * storey_h
        };

        let mut openings_area = 0.0;
        let mut floor_openings_width = 0.0;
        for op in self
            .openings
            .iter()
            .filter(|o| room.wall_ids.contains(&o.wall_id))
        {
            let w = op.width();
            let op_wall_h = self
                .walls
                .iter()
                .find(|wall| wall.id == op.wall_id)
                .map_or(storey_h, |wall| wall.height_over(storey_h, op));
            let h = op.height().unwrap_or(op_wall_h).min(op_wall_h);
            openings_area += w * h;
            if matches!(
                op.kind,
                OpeningKind::Door | OpeningKind::SaloonDoor | OpeningKind::Gap
            ) {
                floor_openings_width += w;
            }
        }

        let baseboard_linear_m = if room
            .finishes
            .as_ref()
            .is_some_and(|f| f.baseboard_height_cm <= 0.05)
        {
            0.0
        } else {
            (perimeter - floor_openings_width).max(0.0)
        };

        let wall_net_area_m2 = (wall_gross_area - openings_area).max(0.0);
        let waterproofing_m2 = if room.finishes.as_ref().is_some_and(|f| f.waterproofing) {
            // NBR 9575 standard allowance: full floor area + 30 cm perimeter upturn
            // (or 1.50 m wet-wall height on bathrooms / showers).
            let lower = room.display_name().to_lowercase();
            let upturn_h = if lower.contains("banheiro")
                || lower.contains("lavabo")
                || lower.contains("suíte")
                || lower.contains("suite")
            {
                0.90
            } else {
                0.30
            };
            floor_area_m2 + (perimeter - floor_openings_width).max(0.0) * upturn_h
        } else {
            0.0
        };

        Some(RoomFinishQuantities {
            floor_area_m2,
            floor_with_waste_m2: floor_area_m2 * 1.10,
            wall_net_area_m2,
            wall_with_waste_m2: wall_net_area_m2 * 1.10,
            ceiling_area_m2: floor_area_m2,
            baseboard_linear_m,
            waterproofing_m2,
        })
    }
}

impl RoomFinishPreset {
    /// The preset a room's name suggests (T-25), if any.
    pub fn for_room_name(name: &str) -> Option<Self> {
        let name = name.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
        if has(&[
            "banheiro",
            "lavabo",
            "wc",
            "sanitário",
            "sanitario",
            "ducha",
        ]) {
            Some(Self::AreaMolhadaBanheiro)
        } else if has(&["cozinha", "serviço", "servico", "lavanderia", "copa"]) {
            Some(Self::CozinhaAreaServico)
        } else if has(&[
            "varanda", "terraço", "terraco", "externa", "garagem", "quintal", "sacada", "churrasq",
        ]) {
            Some(Self::AreaExternaVaranda)
        } else if has(&["quarto", "dormitório", "dormitorio", "suíte", "suite"]) {
            Some(Self::DormitorioMadeira)
        } else if has(&[
            "sala",
            "estar",
            "jantar",
            "living",
            "escritório",
            "escritorio",
            "hall",
            "circulação",
            "circulacao",
            "corredor",
        ]) {
            Some(Self::SocialPorcelanato)
        } else {
            None
        }
    }
}

/// A floor or ceiling surface generated from a room's finishes (T-25).
#[derive(Clone, Debug, PartialEq)]
pub struct FinishSurface {
    pub room_id: u64,
    pub room: String,
    pub floor: String,
    pub ceiling: String,
    /// Floor and ceiling area less the shafts through the room, m².
    pub area_m2: f64,
}

impl Project {
    /// Gives rooms the finishes their names suggest (T-25): only those
    /// without finishes, or every one when `overwrite`. Returns how many
    /// changed.
    pub fn auto_room_finishes(&mut self, overwrite: bool) -> usize {
        let picks: Vec<(u64, RoomFinishPreset)> = self
            .rooms
            .iter()
            .filter(|r| overwrite || r.finishes.is_none())
            .filter_map(|r| RoomFinishPreset::for_room_name(r.display_name()).map(|p| (r.id, p)))
            .collect();
        for (id, preset) in &picks {
            let _ = self.apply_room_finish_preset(*id, *preset);
        }
        picks.len()
    }

    /// The floors and ceilings the rooms' finishes call for, one per room
    /// (a separation line gives each part its own), less the shafts.
    pub fn finish_surfaces(&self) -> Vec<FinishSurface> {
        self.rooms
            .iter()
            .filter_map(|room| {
                let finishes = room.finishes.as_ref()?;
                let q = self.room_finish_quantities(room)?;
                Some(FinishSurface {
                    room_id: room.id,
                    room: room.display_name().to_owned(),
                    floor: finishes.floor.clone(),
                    ceiling: finishes.ceiling.clone(),
                    area_m2: q.floor_area_m2,
                })
            })
            .collect()
    }
}

/// Builds the per-room finishes & specifications schedule (`Quadro de Acabamentos`).
pub fn build_finishes_schedule(project: &Project) -> ScheduleTable {
    let mut rows = Vec::new();
    let mut total_baseboard = 0.0;
    for room in &project.rooms {
        let Some(fin) = &room.finishes else {
            continue;
        };
        let qty = project.room_finish_quantities(room);
        let bb = qty.map(|q| q.baseboard_linear_m).unwrap_or(0.0);
        total_baseboard += bb;
        let bb_label = if fin.baseboard_height_cm <= 0.05 {
            "—".to_owned()
        } else {
            format!(
                "{} ({:.0} cm · {:.1} m)",
                fin.baseboard, fin.baseboard_height_cm, bb
            )
            .replace('.', ",")
        };
        rows.push(vec![
            room.display_name().to_owned(),
            if fin.floor.trim().is_empty() {
                "—".to_owned()
            } else {
                fin.floor.clone()
            },
            if fin.wall.trim().is_empty() {
                "—".to_owned()
            } else {
                fin.wall.clone()
            },
            if fin.ceiling.trim().is_empty() {
                "—".to_owned()
            } else {
                fin.ceiling.clone()
            },
            bb_label,
        ]);
    }
    let footer = (!rows.is_empty()).then(|| {
        vec![
            "Total".to_owned(),
            format!("{} ambiente(s)", rows.len()),
            String::new(),
            String::new(),
            format!("{total_baseboard:.1} m").replace('.', ","),
        ]
    });
    ScheduleTable {
        title: "Quadro de Acabamentos e Especificações".to_owned(),
        headers: vec![
            "Ambiente".to_owned(),
            "Piso".to_owned(),
            "Parede".to_owned(),
            "Teto".to_owned(),
            "Rodapé".to_owned(),
        ],
        rows,
        footer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    #[test]
    fn room_finishes_presets_compute_baseboard_and_net_wall_quantities_and_round_trip() {
        let mut project = Project::default();
        let sala_id = project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let wall_id = project.walls[0].id;
        // 0.90 m door subtracts from baseboard linear length (14.0 - 0.9 = 13.1 m).
        project
            .add_opening(wall_id, OpeningKind::Door, 0.5)
            .unwrap();

        project
            .apply_room_finish_preset(sala_id, RoomFinishPreset::SocialPorcelanato)
            .unwrap();
        let sala = project.rooms.iter().find(|r| r.id == sala_id).unwrap();
        let qty = project.room_finish_quantities(sala).unwrap();
        assert!((qty.baseboard_linear_m - 13.1).abs() < 0.05);
        assert!(qty.floor_with_waste_m2 > qty.floor_area_m2);
        assert!(qty.wall_net_area_m2 > 30.0 && qty.wall_net_area_m2 < 40.0);

        // Bathroom preset has 0 cm baseboard -> linear baseboard = 0.0 m + waterproofing true.
        let banho_id = project
            .add_room(Point::new(4.0, 0.0), Point::new(6.0, 2.0), "Banheiro")
            .unwrap();
        project
            .apply_room_finish_preset(banho_id, RoomFinishPreset::AreaMolhadaBanheiro)
            .unwrap();
        let banho = project.rooms.iter().find(|r| r.id == banho_id).unwrap();
        assert!(banho.finishes.as_ref().unwrap().waterproofing);
        assert_eq!(
            project
                .room_finish_quantities(banho)
                .unwrap()
                .baseboard_linear_m,
            0.0
        );

        let schedule = build_finishes_schedule(&project);
        assert_eq!(schedule.rows.len(), 2);
        assert!(schedule.rows[0][1].contains("Porcelanato"));

        let json = serde_json::to_string(&project).unwrap();
        let loaded: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.rooms[0].finishes, project.rooms[0].finishes);
    }
}
