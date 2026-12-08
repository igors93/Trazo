//! Technical drawing sheets (ISO A4–A0 and custom sizes), orientations and
//! ABNT NBR 16752 margins.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "paper", rename_all = "snake_case")]
pub enum PaperSize {
    A4,
    #[default]
    A3,
    A2,
    A1,
    A0,
    Custom {
        width_mm: f64,
        height_mm: f64,
    },
}

impl PaperSize {
    pub const STANDARD: [PaperSize; 5] = [
        PaperSize::A4,
        PaperSize::A3,
        PaperSize::A2,
        PaperSize::A1,
        PaperSize::A0,
    ];

    /// Portrait `(short_mm, long_mm)` for ISO sizes, or `(width_mm, height_mm)` for Custom.
    pub fn base_mm(self) -> (f64, f64) {
        match self {
            PaperSize::A4 => (210.0, 297.0),
            PaperSize::A3 => (297.0, 420.0),
            PaperSize::A2 => (420.0, 594.0),
            PaperSize::A1 => (594.0, 841.0),
            PaperSize::A0 => (841.0, 1189.0),
            PaperSize::Custom {
                width_mm,
                height_mm,
            } => (
                width_mm.clamp(100.0, 5000.0),
                height_mm.clamp(100.0, 5000.0),
            ),
        }
    }

    pub fn label(self) -> String {
        match self {
            PaperSize::A4 => "A4 (210 × 297 mm)".to_owned(),
            PaperSize::A3 => "A3 (297 × 420 mm)".to_owned(),
            PaperSize::A2 => "A2 (420 × 594 mm)".to_owned(),
            PaperSize::A1 => "A1 (594 × 841 mm)".to_owned(),
            PaperSize::A0 => "A0 (841 × 1189 mm)".to_owned(),
            PaperSize::Custom {
                width_mm,
                height_mm,
            } => format!("Personalizado ({width_mm:.0} × {height_mm:.0} mm)"),
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            PaperSize::A4 => "A4",
            PaperSize::A3 => "A3",
            PaperSize::A2 => "A2",
            PaperSize::A1 => "A1",
            PaperSize::A0 => "A0",
            PaperSize::Custom { .. } => "Personalizado",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    #[default]
    Landscape,
    Portrait,
}

impl Orientation {
    pub fn label(self) -> &'static str {
        match self {
            Orientation::Landscape => "Paisagem",
            Orientation::Portrait => "Retrato",
        }
    }
}

/// Sheet border margins in millimetres (ABNT NBR 16752: 25 mm on the left for
/// binding, 7 mm on A4–A2 and 10 mm on A1–A0 on the remaining three sides).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SheetMargins {
    pub left_mm: f64,
    pub right_mm: f64,
    pub top_mm: f64,
    pub bottom_mm: f64,
}

impl Default for SheetMargins {
    fn default() -> Self {
        Self::abnt_for(PaperSize::A3)
    }
}

impl SheetMargins {
    /// ABNT NBR 16752 margins for `size`, with the 25 mm binding margin.
    pub fn abnt_for(size: PaperSize) -> Self {
        Self::for_size(size, true)
    }

    /// The margins for `size`: the ABNT ones with the 25 mm binding margin on
    /// the left, or, for sheets that will not be bound, the same narrow margin
    /// on every side (7 mm on A4–A2, 10 mm on A1–A0), so the drawing gets the
    /// paper back.
    pub fn for_size(size: PaperSize, binding: bool) -> Self {
        let other = match size {
            PaperSize::A1 | PaperSize::A0 => 10.0,
            _ => 7.0,
        };
        Self {
            left_mm: if binding { 25.0 } else { other },
            right_mm: other,
            top_mm: other,
            bottom_mm: other,
        }
    }

    /// Whether the left margin leaves room for binding.
    pub fn has_binding(&self) -> bool {
        self.left_mm > self.right_mm + 1.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "scale", rename_all = "snake_case")]
pub enum DrawingScale {
    /// Details (T-15).
    S1_10,
    S1_20,
    S1_25,
    #[default]
    S1_50,
    S1_75,
    S1_100,
    S1_200,
    /// Imperial architectural scale `1/2" = 1'-0"` (exact ratio 1:24).
    ImperialHalf,
    /// Imperial architectural scale `1/4" = 1'-0"` (exact ratio 1:48).
    ImperialQuarter,
    /// Imperial architectural scale `3/16" = 1'-0"` (exact ratio 1:64).
    ImperialThreeSixteenth,
    /// Imperial architectural scale `1/8" = 1'-0"` (exact ratio 1:96).
    ImperialEighth,
    Custom {
        denominator: f64,
    },
}

impl DrawingScale {
    pub const S1_250: DrawingScale = DrawingScale::Custom { denominator: 250.0 };

    pub const STANDARD: [DrawingScale; 5] = [
        DrawingScale::S1_25,
        DrawingScale::S1_50,
        DrawingScale::S1_75,
        DrawingScale::S1_100,
        DrawingScale::S1_200,
    ];

    /// Common sheet & site implantation scales offered in sheet/print dialogs.
    pub const SHEET_OPTIONS: [DrawingScale; 6] = [
        DrawingScale::S1_25,
        DrawingScale::S1_50,
        DrawingScale::S1_75,
        DrawingScale::S1_100,
        DrawingScale::S1_200,
        DrawingScale::S1_250,
    ];

    /// Standard imperial architectural scales (`1/2"` down to `1/8" = 1'-0"`).
    pub const IMPERIAL_OPTIONS: [DrawingScale; 4] = [
        DrawingScale::ImperialHalf,
        DrawingScale::ImperialQuarter,
        DrawingScale::ImperialThreeSixteenth,
        DrawingScale::ImperialEighth,
    ];

    /// The scales of detail callouts.
    pub const DETAIL: [DrawingScale; 3] = [
        DrawingScale::S1_10,
        DrawingScale::S1_20,
        DrawingScale::S1_25,
    ];

    pub fn denominator(self) -> f64 {
        match self {
            DrawingScale::S1_10 => 10.0,
            DrawingScale::S1_20 => 20.0,
            DrawingScale::S1_25 => 25.0,
            DrawingScale::S1_50 => 50.0,
            DrawingScale::S1_75 => 75.0,
            DrawingScale::S1_100 => 100.0,
            DrawingScale::S1_200 => 200.0,
            DrawingScale::ImperialHalf => 24.0,
            DrawingScale::ImperialQuarter => 48.0,
            DrawingScale::ImperialThreeSixteenth => 64.0,
            DrawingScale::ImperialEighth => 96.0,
            DrawingScale::Custom { denominator } => denominator.clamp(1.0, 10_000.0),
        }
    }

    /// Paper millimetres representing 1.00 real metre (e.g. 20 mm/m at 1:50).
    pub fn mm_per_meter(self) -> f64 {
        1000.0 / self.denominator()
    }

    pub fn label(self) -> String {
        match self {
            DrawingScale::ImperialHalf => "1/2\" = 1'-0\"".to_owned(),
            DrawingScale::ImperialQuarter => "1/4\" = 1'-0\"".to_owned(),
            DrawingScale::ImperialThreeSixteenth => "3/16\" = 1'-0\"".to_owned(),
            DrawingScale::ImperialEighth => "1/8\" = 1'-0\"".to_owned(),
            _ => {
                let d = self.denominator();
                if (d - d.round()).abs() < 1e-3 {
                    format!("1:{:.0}", d.round())
                } else {
                    format!("1:{d:.1}").replace('.', ",")
                }
            }
        }
    }

    pub fn fits(self, plan_w_m: f64, plan_h_m: f64, area_w_mm: f64, area_h_mm: f64) -> bool {
        let s = self.mm_per_meter();
        plan_w_m * s <= area_w_mm + 1e-6 && plan_h_m * s <= area_h_mm + 1e-6
    }

    /// Picks the most detailed standard scale that fits `plan_w_m × plan_h_m`
    /// inside `area_w_mm × area_h_mm` (falling back to 1:200).
    pub fn best_fit(plan_w_m: f64, plan_h_m: f64, area_w_mm: f64, area_h_mm: f64) -> Self {
        Self::STANDARD
            .into_iter()
            .find(|scale| scale.fits(plan_w_m, plan_h_m, area_w_mm, area_h_mm))
            .unwrap_or(DrawingScale::S1_200)
    }
}

fn default_true() -> bool {
    true
}

/// Visual layout preset for the sheet's title block (carimbo).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleBlockTemplate {
    #[default]
    AbntStandard,
    Compact,
    SideStrip,
    Custom,
}

impl TitleBlockTemplate {
    pub const ALL: [TitleBlockTemplate; 4] = [
        TitleBlockTemplate::AbntStandard,
        TitleBlockTemplate::Compact,
        TitleBlockTemplate::SideStrip,
        TitleBlockTemplate::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::AbntStandard => "ABNT Padrão",
            Self::Compact => "Compacto",
            Self::SideStrip => "Faixa lateral",
            Self::Custom => "Personalizado",
        }
    }

    /// Nominal `(width_mm, height_mm)` box for this title block template.
    pub fn dimensions_mm(self) -> (f64, f64) {
        match self {
            Self::AbntStandard => (175.0, 44.0),
            Self::Compact => (135.0, 32.0),
            Self::SideStrip => (55.0, 115.0),
            Self::Custom => (185.0, 50.0),
        }
    }
}

/// Type of content placed in a paper-space viewport on a sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SheetViewportKind {
    #[default]
    FloorPlan,
    Schedule,
    Legend,
    DetailCallout {
        detail_id: u64,
    },
    RevisionTable,
}

impl SheetViewportKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::FloorPlan => "Planta",
            Self::Schedule => "Quadro",
            Self::Legend => "Legenda",
            Self::DetailCallout { .. } => "Detalhe",
            Self::RevisionTable => "Revisões",
        }
    }
}

/// Draggable paper-space viewport frame positioned on a sheet in millimetres
/// relative to the printable area's top-left corner `(0, 0)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetViewport {
    pub id: u64,
    pub title: String,
    #[serde(default)]
    pub kind: SheetViewportKind,
    pub x_mm: f64,
    pub y_mm: f64,
    pub width_mm: f64,
    pub height_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<DrawingScale>,
}

/// Editable ABNT title block (carimbo), legend and pagination metadata.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TitleBlock {
    pub client: String,
    pub address: String,
    pub author: String,
    /// CAU or CREA professional registration.
    pub registration: String,
    pub drawing_title: String,
    pub date: String,
    /// Sheet pagination, e.g. `"01/03"`.
    pub sheet_number: String,
    pub revision: String,
    pub notes: String,
    /// The city hall's process number (T-17).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub permit_number: String,
    /// Title block visual template (ABNT, Compact, SideStrip, Custom).
    #[serde(default)]
    pub template: TitleBlockTemplate,
    /// Optional architectural office / engineering firm name displayed in the header.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub office_name: String,
    /// Optional embedded data URI (`data:image/png;base64,...` or SVG) for office logo.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub logo_data_uri: String,
    #[serde(default = "default_true")]
    pub show_title_block: bool,
    #[serde(default = "default_true")]
    pub show_legend: bool,
    #[serde(default = "default_true")]
    pub show_north: bool,
    #[serde(default = "default_true")]
    pub show_scale_bar: bool,
}

impl Default for TitleBlock {
    fn default() -> Self {
        Self {
            client: String::new(),
            address: String::new(),
            author: String::new(),
            registration: String::new(),
            drawing_title: "Planta Baixa".to_owned(),
            date: String::new(),
            sheet_number: "01/01".to_owned(),
            revision: "R00".to_owned(),
            notes: String::new(),
            permit_number: String::new(),
            template: TitleBlockTemplate::default(),
            office_name: String::new(),
            logo_data_uri: String::new(),
            show_title_block: true,
            show_legend: true,
            show_north: true,
            show_scale_bar: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SheetLayout {
    pub size: PaperSize,
    pub orientation: Orientation,
    pub margins: SheetMargins,
    pub scale: DrawingScale,
    pub title_block: TitleBlock,
    /// Optional multi-viewport paper-space layout items placed on this sheet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub viewports: Vec<SheetViewport>,
}

impl Default for SheetLayout {
    fn default() -> Self {
        Self::standard(PaperSize::A3, Orientation::Landscape)
    }
}

impl SheetLayout {
    pub fn standard(size: PaperSize, orientation: Orientation) -> Self {
        Self {
            size,
            orientation,
            margins: SheetMargins::abnt_for(size),
            scale: DrawingScale::S1_50,
            title_block: TitleBlock::default(),
            viewports: Vec::new(),
        }
    }

    /// Adds a paper-space viewport clamped inside the printable frame.
    #[allow(clippy::too_many_arguments)]
    pub fn add_viewport(
        &mut self,
        title: &str,
        kind: SheetViewportKind,
        x_mm: f64,
        y_mm: f64,
        width_mm: f64,
        height_mm: f64,
        scale: Option<DrawingScale>,
    ) -> u64 {
        let (_, _, fw, fh) = self.printable_rect_mm();
        let w = width_mm.clamp(25.0, fw);
        let h = height_mm.clamp(20.0, fh);
        let x = x_mm.clamp(0.0, (fw - w).max(0.0));
        let y = y_mm.clamp(0.0, (fh - h).max(0.0));
        let id = self.viewports.iter().map(|v| v.id).max().unwrap_or(0) + 1;
        self.viewports.push(SheetViewport {
            id,
            title: title.trim().to_owned(),
            kind,
            x_mm: (x * 10.0).round() / 10.0,
            y_mm: (y * 10.0).round() / 10.0,
            width_mm: (w * 10.0).round() / 10.0,
            height_mm: (h * 10.0).round() / 10.0,
            scale,
        });
        id
    }

    /// Moves a paper-space viewport, clamping it inside the printable sheet frame.
    pub fn move_viewport(&mut self, id: u64, x_mm: f64, y_mm: f64) -> bool {
        let (_, _, fw, fh) = self.printable_rect_mm();
        let Some(vp) = self.viewports.iter_mut().find(|v| v.id == id) else {
            return false;
        };
        vp.x_mm = (x_mm.clamp(0.0, (fw - vp.width_mm).max(0.0)) * 10.0).round() / 10.0;
        vp.y_mm = (y_mm.clamp(0.0, (fh - vp.height_mm).max(0.0)) * 10.0).round() / 10.0;
        true
    }

    #[allow(dead_code)]
    pub fn remove_viewport(&mut self, id: u64) -> bool {
        let before = self.viewports.len();
        self.viewports.retain(|v| v.id != id);
        self.viewports.len() < before
    }

    /// Populates a clean default 3-viewport paper-space composition (plan + schedule + legend).
    pub fn auto_compose_default_viewports(&mut self) {
        self.viewports.clear();
        let (_, _, fw, fh) = self.printable_rect_mm();
        let draw_h = (fh - self.title_block_reserve_mm()).max(40.0);
        let plan_w = (fw * 0.68).max(40.0);
        let side_w = (fw - plan_w - 6.0).max(30.0);
        self.add_viewport(
            "Planta Baixa Principal",
            SheetViewportKind::FloorPlan,
            3.0,
            3.0,
            plan_w - 3.0,
            draw_h - 6.0,
            Some(self.scale),
        );
        self.add_viewport(
            "Quadro de Áreas e Esquadrias",
            SheetViewportKind::Schedule,
            plan_w + 3.0,
            3.0,
            side_w,
            (draw_h * 0.62).max(25.0),
            None,
        );
        self.add_viewport(
            "Legenda Técnica",
            SheetViewportKind::Legend,
            plan_w + 3.0,
            (draw_h * 0.65).max(30.0),
            side_w,
            (draw_h * 0.30).max(20.0),
            None,
        );
    }

    /// Physical `(width_mm, height_mm)` of the full sheet.
    pub fn sheet_mm(&self) -> (f64, f64) {
        let (a, b) = self.size.base_mm();
        match self.size {
            PaperSize::Custom { .. } => match self.orientation {
                Orientation::Landscape => (a.max(b), a.min(b)),
                Orientation::Portrait => (a.min(b), a.max(b)),
            },
            _ => match self.orientation {
                Orientation::Landscape => (b, a),
                Orientation::Portrait => (a, b),
            },
        }
    }

    /// Inner drawing border `(x_mm, y_mm, width_mm, height_mm)` after margins.
    pub fn printable_rect_mm(&self) -> (f64, f64, f64, f64) {
        let (w, h) = self.sheet_mm();
        let inner_w = (w - self.margins.left_mm - self.margins.right_mm).max(20.0);
        let inner_h = (h - self.margins.top_mm - self.margins.bottom_mm).max(20.0);
        (self.margins.left_mm, self.margins.top_mm, inner_w, inner_h)
    }

    /// Bottom height reserved inside the printable border for the ABNT title
    /// block (`50 mm` when shown, `14 mm` when hidden), in mm (B22).
    pub fn title_block_reserve_mm(&self) -> f64 {
        if self.title_block.show_title_block {
            50.0
        } else {
            14.0
        }
    }

    /// Effective drawing-area dimensions `(width_mm, height_mm)` shared by the
    /// Sheet panel fit check, *Melhor escala* and the SVG/PDF sheet exporter (B22).
    pub fn drawing_area_mm(&self) -> (f64, f64) {
        let (_, _, frame_w, frame_h) = self.printable_rect_mm();
        (frame_w, (frame_h - self.title_block_reserve_mm()).max(20.0))
    }

    pub fn validate(&self) -> Result<(), String> {
        let (w, h) = self.sheet_mm();
        if !w.is_finite() || !h.is_finite() || w < 100.0 || h < 100.0 {
            return Err("O tamanho da prancha deve ser de pelo menos 100 × 100 mm.".to_owned());
        }
        if self.margins.left_mm + self.margins.right_mm >= w - 20.0
            || self.margins.top_mm + self.margins.bottom_mm >= h - 20.0
        {
            return Err("As margens são grandes demais para o formato escolhido.".to_owned());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn margins_without_binding_give_the_left_strip_back() {
        let bound = SheetMargins::for_size(PaperSize::A4, true);
        let loose = SheetMargins::for_size(PaperSize::A4, false);
        assert_eq!(bound, SheetMargins::abnt_for(PaperSize::A4));
        assert!(bound.has_binding() && !loose.has_binding());
        assert_eq!(loose.left_mm, 7.0);
        assert_eq!(SheetMargins::for_size(PaperSize::A0, false).left_mm, 10.0);
        let mut layout = SheetLayout::standard(PaperSize::A4, Orientation::Portrait);
        let (_, _, bound_w, _) = layout.printable_rect_mm();
        layout.margins = loose;
        let (left, _, loose_w, _) = layout.printable_rect_mm();
        assert_eq!(left, 7.0);
        assert!((loose_w - bound_w - 18.0).abs() < 1e-9);
    }

    #[test]
    fn iso_paper_sizes_orientations_and_abnt_margins_are_exact() {
        let a3 = SheetLayout::standard(PaperSize::A3, Orientation::Landscape);
        assert_eq!(a3.sheet_mm(), (420.0, 297.0));
        assert_eq!(a3.printable_rect_mm(), (25.0, 7.0, 388.0, 283.0));
        assert!(a3.validate().is_ok());

        let a4p = SheetLayout::standard(PaperSize::A4, Orientation::Portrait);
        assert_eq!(a4p.sheet_mm(), (210.0, 297.0));
        assert_eq!(a4p.printable_rect_mm(), (25.0, 7.0, 178.0, 283.0));

        let a0 = SheetLayout::standard(PaperSize::A0, Orientation::Landscape);
        assert_eq!(a0.sheet_mm(), (1189.0, 841.0));
        assert_eq!(a0.margins.right_mm, 10.0);

        let custom = SheetLayout::standard(
            PaperSize::Custom {
                width_mm: 600.0,
                height_mm: 400.0,
            },
            Orientation::Landscape,
        );
        assert_eq!(custom.sheet_mm(), (600.0, 400.0));
        assert!(custom.validate().is_ok());
    }

    #[test]
    fn exact_drawing_scales_compute_physical_mm_and_best_fit() {
        assert!((DrawingScale::S1_25.mm_per_meter() - 40.0).abs() < 1e-6);
        assert!((DrawingScale::S1_50.mm_per_meter() - 20.0).abs() < 1e-6);
        assert!((DrawingScale::S1_75.mm_per_meter() - 1000.0 / 75.0).abs() < 1e-6);
        assert!((DrawingScale::S1_100.mm_per_meter() - 10.0).abs() < 1e-6);
        assert!((DrawingScale::S1_200.mm_per_meter() - 5.0).abs() < 1e-6);
        assert_eq!(DrawingScale::S1_50.label(), "1:50");

        // 12 m × 8 m plan in A3 printable area (388 × 283 mm):
        // 1:25 needs 480 × 320 mm (doesn't fit); 1:50 needs 240 × 160 mm (fits!).
        assert!(!DrawingScale::S1_25.fits(12.0, 8.0, 388.0, 283.0));
        assert!(DrawingScale::S1_50.fits(12.0, 8.0, 388.0, 283.0));
        assert_eq!(
            DrawingScale::best_fit(12.0, 8.0, 388.0, 283.0),
            DrawingScale::S1_50
        );
        // 25 m × 18 m plan in A3 fits at 1:75 (333.3 × 240.0 mm <= 388 × 283 mm).
        assert_eq!(
            DrawingScale::best_fit(25.0, 18.0, 388.0, 283.0),
            DrawingScale::S1_75
        );
        // 30 m × 22 m plan in A3 exceeds 1:75 (400 × 293.3 mm) and needs 1:100 (300 × 220 mm).
        assert_eq!(
            DrawingScale::best_fit(30.0, 22.0, 388.0, 283.0),
            DrawingScale::S1_100
        );
    }

    #[test]
    fn drawing_area_reserves_title_block_height_and_matches_sheet_export() {
        use crate::domain::{geometry::Point, model::Project};
        use crate::io::export::sheet::scaled_sheet_svg;

        // A4 landscape printable border: 265 × 196 mm (margins 25/7/7/7 mm).
        // With title block (50 mm reserve): draw_area = 265 × 146 mm.
        // Without title block (14 mm reserve): draw_area = 265 × 182 mm.
        let mut layout = SheetLayout::standard(PaperSize::A4, Orientation::Landscape);
        assert_eq!(layout.drawing_area_mm(), (265.0, 146.0));

        // A 10 m × 7.8 m plan at 1:50 needs 200 × 156 mm:
        // does NOT fit with title block (156 > 146 mm), DOES fit without (156 <= 182 mm).
        let (dw, dh) = layout.drawing_area_mm();
        assert!(!DrawingScale::S1_50.fits(10.0, 7.8, dw, dh));
        assert_eq!(
            DrawingScale::best_fit(10.0, 7.8, dw, dh),
            DrawingScale::S1_75
        );

        layout.title_block.show_title_block = false;
        let (dw_no_tb, dh_no_tb) = layout.drawing_area_mm();
        assert_eq!((dw_no_tb, dh_no_tb), (265.0, 182.0));
        assert!(DrawingScale::S1_50.fits(10.0, 7.8, dw_no_tb, dh_no_tb));

        // Export reduces a scale that would crop the drawing and records the
        // effective scale. One that fits remains unchanged.
        let mut project = Project::default();
        project.set_terrain(Point::new(0.0, 0.0), Point::new(10.0, 7.8));
        project.sheet = SheetLayout::standard(PaperSize::A4, Orientation::Landscape);
        project.sheet.scale = DrawingScale::S1_50;
        let adjusted_svg = scaled_sheet_svg(&project);
        assert!(adjusted_svg.contains("data-escala-solicitada=\"1:50\""));
        assert!(adjusted_svg.contains("data-escala-efetiva=\"1:75\""));

        let (min, max) = project.bounds().unwrap();
        let (draw_w, draw_h) = project.sheet.drawing_area_mm();
        project.sheet.scale = DrawingScale::best_fit(max.x - min.x, max.y - min.y, draw_w, draw_h);
        let fitted_svg = scaled_sheet_svg(&project);
        assert!(fitted_svg.contains("data-escala-efetiva=\"1:75\""));
    }

    #[test]
    fn paper_space_viewports_title_block_templates_and_revision_clouds_sync() {
        use crate::domain::{geometry::Point, markups::MarkupKind, model::Project};
        use crate::io::export::sheet::scaled_sheet_svg;

        let mut project = Project::default();
        project.set_terrain(Point::new(0.0, 0.0), Point::new(8.0, 6.0));
        project.sheet.title_block.template = TitleBlockTemplate::Compact;
        project.sheet.title_block.office_name = "Trazo Arquitetura".to_owned();
        project.sheet.auto_compose_default_viewports();
        assert_eq!(project.sheet.viewports.len(), 3);
        let vp_id = project.sheet.viewports[0].id;
        assert!(project.sheet.move_viewport(vp_id, 12.0, 8.0));
        assert!((project.sheet.viewports[0].x_mm - 12.0).abs() < 1e-6);

        let svg = scaled_sheet_svg(&project);
        assert!(svg.contains("data-template=\"Compacto\""));
        assert!(svg.contains("Trazo Arquitetura"));
        assert!(svg.contains("id=\"paper_space_viewports\""));

        // Auto-link revision cloud markups to sheet revision rows
        let sheet_id = project
            .sheet_set
            .ensure_default_sheet(&project.sheet, &project.name);
        project
            .add_markup(crate::domain::markups::Markup {
                id: 0,
                kind: MarkupKind::Circle,
                points: vec![Point::new(2.0, 2.0), Point::new(3.0, 2.0)],
                color: [220, 38, 38],
                comment: "Ajustar janela da fachada".to_owned(),
                resolved: false,
                linked_elements: Vec::new(),
            })
            .unwrap();
        let added = project.sync_revision_clouds_to_sheet(sheet_id).unwrap();
        assert_eq!(added, 1);
        // Re-syncing is idempotent (no duplicates)
        assert_eq!(project.sync_revision_clouds_to_sheet(sheet_id).unwrap(), 0);
        let sheet = project
            .sheet_set
            .sheets
            .iter()
            .find(|s| s.id == sheet_id)
            .unwrap();
        assert_eq!(sheet.revisions.len(), 2);
        assert_eq!(sheet.latest_revision_code(), "R01");
        assert!(sheet.revisions[1].linked_markup_id.is_some());
    }

    #[test]
    fn imperial_architectural_scales_have_exact_ratios_labels_and_round_trip() {
        assert!((DrawingScale::ImperialHalf.denominator() - 24.0).abs() < 1e-6);
        assert!((DrawingScale::ImperialQuarter.denominator() - 48.0).abs() < 1e-6);
        assert!((DrawingScale::ImperialThreeSixteenth.denominator() - 64.0).abs() < 1e-6);
        assert!((DrawingScale::ImperialEighth.denominator() - 96.0).abs() < 1e-6);
        assert_eq!(DrawingScale::ImperialQuarter.label(), "1/4\" = 1'-0\"");
        assert_eq!(DrawingScale::ImperialEighth.label(), "1/8\" = 1'-0\"");
        assert!((DrawingScale::ImperialQuarter.mm_per_meter() - 1000.0 / 48.0).abs() < 1e-6);

        let json = serde_json::to_string(&DrawingScale::ImperialQuarter).unwrap();
        let loaded: DrawingScale = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded, DrawingScale::ImperialQuarter);
    }
}
