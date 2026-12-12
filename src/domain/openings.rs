//! Architectural door typologies (swing, double swing, sliding, pocket sliding,
//! pivot, bifold/accordion, revolving) and helpers for technical documentation.

use serde::{Deserialize, Serialize};

use super::model::{OpeningKind, Project};

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum DoorType {
    /// Traditional single-leaf hinged door (90° arc).
    #[default]
    Swing,
    /// Two symmetric hinged leaves meeting at the centre.
    DoubleSwing,
    /// Asymmetric two-leaf hinged door (active ~67% leaf + secondary ~33% leaf).
    UnevenSwing,
    /// Two hinged leaves swinging toward opposite sides of the wall.
    OpposingSwing,
    /// Surface-mounted sliding leaf on a parallel track.
    Sliding,
    /// Two center-meeting sliding leaves gliding apart on parallel tracks.
    DoubleSliding,
    /// Overlapping parallel sliding leaves inside the opening (closet / by-pass).
    BypassSliding,
    /// Sliding leaf that retracts into a wall pocket cavity.
    PocketSliding,
    /// Offset-axis pivot door (~20% / 80% swing).
    Pivot,
    /// Multi-panel accordion / bifold door.
    Bifold,
    /// Two opposing bifold sets folding toward each jamb.
    DoubleBifold,
    /// Patio / balcony glazed sliding door with mullions.
    SlidingGlass,
    /// Overhead sectional / tilting garage door with ceiling track projection.
    OverheadGarage,
    /// Four-wing revolving entrance door.
    Revolving,
}

impl DoorType {
    pub const ALL: [DoorType; 14] = [
        DoorType::Swing,
        DoorType::DoubleSwing,
        DoorType::UnevenSwing,
        DoorType::OpposingSwing,
        DoorType::Sliding,
        DoorType::DoubleSliding,
        DoorType::BypassSliding,
        DoorType::PocketSliding,
        DoorType::SlidingGlass,
        DoorType::Pivot,
        DoorType::Bifold,
        DoorType::DoubleBifold,
        DoorType::OverheadGarage,
        DoorType::Revolving,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Swing => "Porta de giro (1 folha)",
            Self::DoubleSwing => "Porta dupla (2 folhas)",
            Self::UnevenSwing => "Porta dupla desigual (folha + bandeira)",
            Self::OpposingSwing => "Porta dupla oposta",
            Self::Sliding => "Porta de correr",
            Self::DoubleSliding => "Porta de correr dupla",
            Self::BypassSliding => "Porta by-pass / sobreposta",
            Self::PocketSliding => "Porta de correr embutida",
            Self::SlidingGlass => "Porta balcão / correr vidro",
            Self::Pivot => "Porta pivotante",
            Self::Bifold => "Porta sanfonada / camarão",
            Self::DoubleBifold => "Porta camarão dupla",
            Self::OverheadGarage => "Portão basculante / garagem",
            Self::Revolving => "Porta giratória",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Swing => "Giro",
            Self::DoubleSwing => "Dupla",
            Self::UnevenSwing => "Desigual",
            Self::OpposingSwing => "Oposta",
            Self::Sliding => "Correr",
            Self::DoubleSliding => "Correr dupla",
            Self::BypassSliding => "By-pass",
            Self::PocketSliding => "Correr embutida",
            Self::SlidingGlass => "Balcão vidro",
            Self::Pivot => "Pivotante",
            Self::Bifold => "Sanfonada",
            Self::DoubleBifold => "Camarão dupla",
            Self::OverheadGarage => "Garagem",
            Self::Revolving => "Giratória",
        }
    }

    /// The name the assistant uses for the typology (MCP `tipo_porta`);
    /// `from_str_loose` reads it back.
    pub fn key(self) -> &'static str {
        match self {
            Self::Swing => "giro",
            Self::DoubleSwing => "dupla",
            Self::UnevenSwing => "desigual",
            Self::OpposingSwing => "oposta",
            Self::Sliding => "correr",
            Self::DoubleSliding => "correr_dupla",
            Self::BypassSliding => "bypass",
            Self::PocketSliding => "correr_embutida",
            Self::SlidingGlass => "balcao_vidro",
            Self::Pivot => "pivotante",
            Self::Bifold => "sanfonada",
            Self::DoubleBifold => "camarao_dupla",
            Self::OverheadGarage => "garagem",
            Self::Revolving => "giratoria",
        }
    }

    pub fn category(self) -> &'static str {
        match self {
            Self::Swing
            | Self::DoubleSwing
            | Self::UnevenSwing
            | Self::OpposingSwing
            | Self::Pivot => "Giro e pivotante",
            Self::Sliding
            | Self::DoubleSliding
            | Self::BypassSliding
            | Self::PocketSliding
            | Self::SlidingGlass => "De correr",
            Self::Bifold | Self::DoubleBifold | Self::OverheadGarage | Self::Revolving => {
                "Especiais e garagem"
            }
        }
    }

    /// True for door typologies that slide without sweeping floor clearance arcs.
    pub fn is_sliding_kind(self) -> bool {
        matches!(
            self,
            Self::Sliding
                | Self::DoubleSliding
                | Self::BypassSliding
                | Self::PocketSliding
                | Self::SlidingGlass
        )
    }

    pub fn from_str_loose(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "giro" | "swing" => Some(Self::Swing),
            "dupla" | "double_swing" => Some(Self::DoubleSwing),
            "desigual" | "uneven" | "uneven_swing" => Some(Self::UnevenSwing),
            "oposta" | "opposing" | "opposing_swing" => Some(Self::OpposingSwing),
            "correr" | "sliding" => Some(Self::Sliding),
            "correr_dupla" | "double_sliding" => Some(Self::DoubleSliding),
            "bypass" | "by_pass" | "by-pass" | "bypass_sliding" | "sobreposta" => {
                Some(Self::BypassSliding)
            }
            "correr_embutida" | "pocket_sliding" => Some(Self::PocketSliding),
            "balcao" | "balcao_vidro" | "correr_vidro" | "sliding_glass" => {
                Some(Self::SlidingGlass)
            }
            "pivotante" | "pivot" => Some(Self::Pivot),
            "sanfonada" | "camarao" | "bifold" => Some(Self::Bifold),
            "camarao_dupla" | "sanfonada_dupla" | "double_bifold" => Some(Self::DoubleBifold),
            "garagem" | "overhead" | "overhead_garage" | "garage" | "basculante_garagem" => {
                Some(Self::OverheadGarage)
            }
            "giratoria" | "giratória" | "revolving" => Some(Self::Revolving),
            _ => None,
        }
    }

    /// Suggested typical opening width in metres when switching typology.
    #[allow(dead_code)]
    pub fn typical_width(self) -> f64 {
        match self {
            Self::Swing | Self::Sliding | Self::PocketSliding | Self::Bifold => 0.80,
            Self::Pivot => 1.00,
            Self::UnevenSwing => 1.20,
            Self::DoubleSwing | Self::OpposingSwing => 1.40,
            Self::BypassSliding => 1.50,
            Self::DoubleSliding | Self::DoubleBifold => 1.60,
            Self::Revolving => 1.80,
            Self::SlidingGlass => 2.00,
            Self::OverheadGarage => 2.80,
        }
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum WindowType {
    /// Two overlapping sliding sashes with opposing arrows.
    #[default]
    Sliding,
    /// High-sill awning / basculante window (e.g. bathrooms, laundry).
    Basculante,
    /// Top-hung outward-projecting maxim-ar window.
    MaximAr,
    /// Side-hung casement window (2 leaves).
    Casement,
    /// European tilt-and-turn window (oscilo-batente).
    TiltTurn,
    /// Non-operable fixed glass panel.
    Fixed,
    /// Outward-projecting trapezoidal bay window.
    BayWindow,
    /// Outward-projecting rectangular glazed garden / greenhouse window.
    GardenWindow,
    /// Full-height multi-mullion glazed window wall preset.
    WindowWall,
}

impl WindowType {
    pub const ALL: [WindowType; 9] = [
        WindowType::Sliding,
        WindowType::Basculante,
        WindowType::MaximAr,
        WindowType::Casement,
        WindowType::TiltTurn,
        WindowType::Fixed,
        WindowType::BayWindow,
        WindowType::GardenWindow,
        WindowType::WindowWall,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sliding => "Janela de correr",
            Self::Basculante => "Janela basculante",
            Self::MaximAr => "Janela maxim-ar",
            Self::Casement => "Janela de abrir (2 folhas)",
            Self::TiltTurn => "Janela oscilo-batente",
            Self::Fixed => "Vidro fixo",
            Self::BayWindow => "Bay window (projetada)",
            Self::GardenWindow => "Janela jardim (estufa)",
            Self::WindowWall => "Parede envidraçada (Window Wall)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Sliding => "Correr",
            Self::Basculante => "Basculante",
            Self::MaximAr => "Maxim-ar",
            Self::Casement => "Abrir",
            Self::TiltTurn => "Oscilo-batente",
            Self::Fixed => "Fixa",
            Self::BayWindow => "Bay window",
            Self::GardenWindow => "Jardim",
            Self::WindowWall => "Window Wall",
        }
    }

    /// The name the assistant uses for the typology (MCP `tipo_janela`);
    /// `from_str_loose` reads it back.
    pub fn key(self) -> &'static str {
        match self {
            Self::Sliding => "correr",
            Self::Basculante => "basculante",
            Self::MaximAr => "maxim_ar",
            Self::Casement => "abrir",
            Self::TiltTurn => "oscilo_batente",
            Self::Fixed => "fixa",
            Self::BayWindow => "bay_window",
            Self::GardenWindow => "jardim",
            Self::WindowWall => "window_wall",
        }
    }

    pub fn from_str_loose(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "correr" | "sliding" => Some(Self::Sliding),
            "basculante" => Some(Self::Basculante),
            "maxim_ar" | "maximar" | "maxim-ar" => Some(Self::MaximAr),
            "abrir" | "casement" => Some(Self::Casement),
            "oscilo_batente" | "oscilo-batente" | "tilt_turn" => Some(Self::TiltTurn),
            "fixa" | "fixed" => Some(Self::Fixed),
            "bay_window" | "bay" => Some(Self::BayWindow),
            "jardim" | "garden" | "garden_window" | "estufa" => Some(Self::GardenWindow),
            "window_wall" | "parede_envidracada" | "parede_vidro" => Some(Self::WindowWall),
            _ => None,
        }
    }

    pub fn typical_width(self) -> f64 {
        match self {
            Self::Basculante | Self::MaximAr => 0.80,
            Self::GardenWindow | Self::Sliding | Self::Casement | Self::TiltTurn | Self::Fixed => {
                1.20
            }
            Self::BayWindow => 1.80,
            Self::WindowWall => 3.00,
        }
    }

    #[allow(dead_code)]
    pub fn typical_sill_and_height(self) -> (f64, f64) {
        match self {
            Self::Basculante | Self::MaximAr => (1.50, 0.60),
            Self::Fixed => (0.90, 1.20),
            Self::BayWindow => (0.80, 1.30),
            Self::GardenWindow => (0.90, 1.10),
            Self::WindowWall => (0.05, 2.40),
            _ => (1.10, 1.00),
        }
    }
}

impl Project {
    pub fn set_opening_door_type(&mut self, id: u64, door_type: DoorType) -> Result<(), String> {
        let opening = self
            .openings
            .iter_mut()
            .find(|o| o.id == id)
            .ok_or_else(|| "Abertura não encontrada.".to_owned())?;
        if !matches!(opening.kind, OpeningKind::Door | OpeningKind::Gate) {
            return Err("Apenas portas e portões aceitam tipologia de porta.".to_owned());
        }
        opening.door_type = if door_type == DoorType::Swing {
            None
        } else {
            Some(door_type)
        };
        Ok(())
    }

    pub fn set_opening_window_type(
        &mut self,
        id: u64,
        window_type: WindowType,
    ) -> Result<(), String> {
        let opening = self
            .openings
            .iter_mut()
            .find(|o| o.id == id)
            .ok_or_else(|| "Abertura não encontrada.".to_owned())?;
        if opening.kind != OpeningKind::Window {
            return Err("Apenas janelas aceitam tipologia de janela.".to_owned());
        }
        opening.window_type = if window_type == WindowType::Sliding {
            None
        } else {
            Some(window_type)
        };
        Ok(())
    }

    /// Toggles the open-sash architectural plan graphic variant on a window.
    pub fn set_opening_window_open_graphic(
        &mut self,
        id: u64,
        open_graphic: bool,
    ) -> Result<(), String> {
        let opening = self
            .openings
            .iter_mut()
            .find(|o| o.id == id)
            .ok_or_else(|| "Abertura não encontrada.".to_owned())?;
        if opening.kind != OpeningKind::Window {
            return Err("Apenas janelas suportam representação gráfica aberta.".to_owned());
        }
        opening.window_open_graphic = open_graphic;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{annotations::frame_types, geometry::Point};

    #[test]
    fn door_typologies_differentiate_schedule_codes_and_round_trip() {
        for dt in DoorType::ALL {
            assert!(!dt.label().is_empty());
            assert!(!dt.short_label().is_empty());
            assert!(dt.typical_width() >= 0.60);
            // The assistant's name reads back to the same typology.
            assert_eq!(DoorType::from_str_loose(dt.key()), Some(dt));
        }
        for wt in WindowType::ALL {
            assert_eq!(WindowType::from_str_loose(wt.key()), Some(wt));
        }

        let mut project = Project::default();
        let wall = project
            .add_wall(Point::new(0.0, 0.0), Point::new(8.0, 0.0))
            .unwrap();
        let d1 = project.add_opening(wall, OpeningKind::Door, 0.25).unwrap();
        let d2 = project.add_opening(wall, OpeningKind::Door, 0.55).unwrap();
        let d3 = project.add_opening(wall, OpeningKind::Door, 0.82).unwrap();

        project
            .set_opening_door_type(d2, DoorType::Sliding)
            .unwrap();
        project.set_opening_door_type(d3, DoorType::Pivot).unwrap();

        // Same width (0.90 m), three distinct door types => three distinct P1/P2/P3 codes.
        let types = frame_types(&project);
        assert_eq!(types.len(), 3);
        assert_eq!(types[0].code, "P1");
        assert_eq!(types[1].code, "P2");
        assert_eq!(types[2].code, "P3");

        // Rejects setting door type on a window.
        let win = project.add_opening(wall, OpeningKind::Window, 0.10);
        if let Some(win_id) = win {
            assert!(
                project
                    .set_opening_door_type(win_id, DoorType::Bifold)
                    .is_err()
            );
        }

        // JSON round-trip preserves door_type.
        let json = serde_json::to_string(&project).unwrap();
        let loaded: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(
            loaded
                .openings
                .iter()
                .find(|o| o.id == d1)
                .unwrap()
                .effective_door_type(),
            DoorType::Swing
        );
        assert_eq!(
            loaded
                .openings
                .iter()
                .find(|o| o.id == d2)
                .unwrap()
                .effective_door_type(),
            DoorType::Sliding
        );
        assert_eq!(
            loaded
                .openings
                .iter()
                .find(|o| o.id == d3)
                .unwrap()
                .effective_door_type(),
            DoorType::Pivot
        );
    }

    #[test]
    fn window_typologies_differentiate_schedule_codes_and_round_trip() {
        for wt in WindowType::ALL {
            assert!(!wt.label().is_empty());
            assert!(!wt.short_label().is_empty());
            let (sill, height) = wt.typical_sill_and_height();
            assert!(sill > 0.0 && height > 0.0);
        }

        let mut project = Project::default();
        let wall = project
            .add_wall(Point::new(0.0, 0.0), Point::new(8.0, 0.0))
            .unwrap();
        let w1 = project
            .add_opening(wall, OpeningKind::Window, 0.20)
            .unwrap();
        let w2 = project
            .add_opening(wall, OpeningKind::Window, 0.50)
            .unwrap();
        let w3 = project
            .add_opening(wall, OpeningKind::Window, 0.80)
            .unwrap();
        project
            .set_opening_window_type(w2, WindowType::Basculante)
            .unwrap();
        project
            .set_opening_window_type(w3, WindowType::MaximAr)
            .unwrap();

        let types = frame_types(&project);
        assert_eq!(types.len(), 3);
        assert_eq!(types[0].code, "J1");
        assert_eq!(types[1].code, "J2");
        assert!(types[1].description().contains("Basculante"));
        assert_eq!(types[2].code, "J3");
        assert!(types[2].description().contains("Maxim-ar"));

        let json = serde_json::to_string(&project).unwrap();
        let loaded: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(
            loaded
                .openings
                .iter()
                .find(|o| o.id == w1)
                .unwrap()
                .effective_window_type(),
            WindowType::Sliding
        );
        assert_eq!(
            loaded
                .openings
                .iter()
                .find(|o| o.id == w2)
                .unwrap()
                .effective_window_type(),
            WindowType::Basculante
        );
        assert_eq!(
            loaded
                .openings
                .iter()
                .find(|o| o.id == w3)
                .unwrap()
                .effective_window_type(),
            WindowType::MaximAr
        );
    }

    #[test]
    fn gate_accepts_door_typology_and_jamb_offset_moves_opening_to_exact_boneca() {
        let mut project = Project::default();
        let wall_id = project
            .add_wall(Point::new(0.0, 0.0), Point::new(6.0, 0.0))
            .expect("wall created");
        let gate_id = project
            .add_opening(wall_id, OpeningKind::Gate, 0.5)
            .expect("gate created");
        assert!(
            project
                .set_opening_door_type(gate_id, DoorType::DoubleSwing)
                .is_ok()
        );
        if let Some(g) = project.openings.iter().find(|o| o.id == gate_id) {
            assert_eq!(g.effective_door_type(), DoorType::DoubleSwing);
        }

        // Exact boneca from start: 0.25 m on a 6.0 m wall with a 3.0 m gate -> center at 1.75 m.
        assert!(project.set_opening_jamb_offset(gate_id, true, 0.25).is_ok());
        if let Some(g) = project.openings.iter().find(|o| o.id == gate_id) {
            assert!((g.t * 6.0 - 1.75).abs() < 1e-6);
        }
        // Out-of-bounds boneca (> 3.0 m) rejected.
        assert!(project.set_opening_jamb_offset(gate_id, true, 3.5).is_err());
    }

    #[test]
    fn expanded_door_and_window_catalog_and_open_graphic_round_trip() {
        assert_eq!(DoorType::ALL.len(), 14);
        for dt in DoorType::ALL {
            assert!(!dt.label().is_empty());
            assert!(!dt.short_label().is_empty());
            assert!(!dt.category().is_empty());
            assert!(dt.typical_width() >= 0.80);
        }
        assert_eq!(WindowType::ALL.len(), 9);
        for wt in WindowType::ALL {
            assert!(!wt.label().is_empty());
            assert!(!wt.short_label().is_empty());
            assert!(wt.typical_width() >= 0.80);
            let (sill, height) = wt.typical_sill_and_height();
            assert!(sill >= 0.0 && height > 0.0);
        }
        assert_eq!(
            DoorType::from_str_loose("overhead_garage"),
            Some(DoorType::OverheadGarage)
        );
        assert_eq!(
            DoorType::from_str_loose("by-pass"),
            Some(DoorType::BypassSliding)
        );
        assert_eq!(
            WindowType::from_str_loose("garden_window"),
            Some(WindowType::GardenWindow)
        );
        assert_eq!(
            WindowType::from_str_loose("window_wall"),
            Some(WindowType::WindowWall)
        );

        let mut project = Project::default();
        let wall = project
            .add_wall(Point::new(0.0, 0.0), Point::new(8.0, 0.0))
            .unwrap();
        let door = project.add_opening(wall, OpeningKind::Door, 0.25).unwrap();
        let win = project
            .add_opening(wall, OpeningKind::Window, 0.70)
            .unwrap();
        project
            .set_opening_door_type(door, DoorType::SlidingGlass)
            .unwrap();
        project
            .set_opening_window_type(win, WindowType::GardenWindow)
            .unwrap();
        project.set_opening_window_open_graphic(win, true).unwrap();
        assert!(project.set_opening_window_open_graphic(door, true).is_err());

        let json = serde_json::to_string(&project).unwrap();
        let loaded: Project = serde_json::from_str(&json).unwrap();
        let loaded_door = loaded.openings.iter().find(|o| o.id == door).unwrap();
        let loaded_win = loaded.openings.iter().find(|o| o.id == win).unwrap();
        assert_eq!(loaded_door.effective_door_type(), DoorType::SlidingGlass);
        assert_eq!(loaded_win.effective_window_type(), WindowType::GardenWindow);
        assert!(loaded_win.window_open_graphic);
    }
}
