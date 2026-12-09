//! "Famílias" (T-27 / Phase 5.2): Interactive visual 2D/3D Family Editor workspace,
//! expanded built-in catalogue, live LOD preview (Coarse / Medium / Fine),
//! visual reference planes & constraints (EQ / Lock), and parametric solid/symbol authoring.

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::icons::Icon;
use super::widgets::{field_width_for, primary_button, secondary_button};
use crate::domain::families::{
    Axis, Detail, Evaluated, Family, FamilyCategory, FamilyParameter, FamilyType, PlaneConstraint,
    RefPlane, SketchPlane, Solid, SolidShape, SymbolLine, catalog, project as family_project,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ViewMode {
    Only3D,
    Only2D,
    #[default]
    Split,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum EditorTab {
    #[default]
    Parameters,
    PlanesConstraints,
    SolidsSymbol,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CategoryFilter {
    #[default]
    All,
    ProjectOnly,
    Category(FamilyCategory),
}

impl CategoryFilter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "Todas",
            Self::ProjectOnly => "Somente do projeto",
            Self::Category(c) => c.label(),
        }
    }
}

/// What the visual family editor shows, kept in egui's memory.
#[derive(Clone, Debug)]
struct EditorState {
    selected: String,
    type_name: String,
    values: Vec<(String, f64)>,
    yaw: f32,
    pitch: f32,
    detail: Detail,
    view_mode: ViewMode,
    tab: EditorTab,
    filter: CategoryFilter,
    search: String,
    // New parameter form
    new_param_name: String,
    new_param_default: f64,
    new_param_instance: bool,
    new_param_formula: String,
    // New ref plane form
    new_plane_name: String,
    new_plane_axis: Axis,
    new_plane_at: String,
    // New constraint form
    new_constraint_is_lock: bool,
    new_lock_from: String,
    new_lock_to: String,
    new_lock_dist: String,
    new_eq_planes: String,
    // New solid form
    new_solid_name: String,
    new_solid_material: String,
    new_solid_plane: SketchPlane,
    new_solid_void: bool,
    new_solid_x0: String,
    new_solid_y0: String,
    new_solid_x1: String,
    new_solid_y1: String,
    new_solid_start: String,
    new_solid_end: String,
    // New 2D symbol line form
    new_sym_ax: String,
    new_sym_ay: String,
    new_sym_bx: String,
    new_sym_by: String,
    new_sym_detail: Detail,
    // New blank family name
    new_family_name: String,
}

impl Default for EditorState {
    fn default() -> Self {
        Self {
            selected: String::new(),
            type_name: String::new(),
            values: Vec::new(),
            yaw: 0.6,
            pitch: 0.45,
            detail: Detail::Fine,
            view_mode: ViewMode::Split,
            tab: EditorTab::Parameters,
            filter: CategoryFilter::All,
            search: String::new(),
            new_param_name: String::new(),
            new_param_default: 500.0,
            new_param_instance: true,
            new_param_formula: String::new(),
            new_plane_name: String::new(),
            new_plane_axis: Axis::X,
            new_plane_at: String::new(),
            new_constraint_is_lock: true,
            new_lock_from: String::new(),
            new_lock_to: String::new(),
            new_lock_dist: "300".to_owned(),
            new_eq_planes: String::new(),
            new_solid_name: "Bloco".to_owned(),
            new_solid_material: "Concreto".to_owned(),
            new_solid_plane: SketchPlane::Plan,
            new_solid_void: false,
            new_solid_x0: "0".to_owned(),
            new_solid_y0: "0".to_owned(),
            new_solid_x1: "Largura".to_owned(),
            new_solid_y1: "Profundidade".to_owned(),
            new_solid_start: "0".to_owned(),
            new_solid_end: "Altura".to_owned(),
            new_sym_ax: "0".to_owned(),
            new_sym_ay: "0".to_owned(),
            new_sym_bx: "Largura".to_owned(),
            new_sym_by: "Profundidade".to_owned(),
            new_sym_detail: Detail::Coarse,
            new_family_name: String::new(),
        }
    }
}

fn starter_custom_family(name: &str) -> Family {
    Family {
        format: 1,
        name: name.to_owned(),
        category: FamilyCategory::Generic,
        description: "Família paramétrica criada no Editor Visual de Famílias.".to_owned(),
        parameters: vec![
            FamilyParameter {
                name: "Largura".to_owned(),
                formula: None,
                instance: true,
                default: 1000.0,
            },
            FamilyParameter {
                name: "Profundidade".to_owned(),
                formula: None,
                instance: true,
                default: 600.0,
            },
            FamilyParameter {
                name: "Altura".to_owned(),
                formula: None,
                instance: true,
                default: 800.0,
            },
        ],
        types: vec![FamilyType {
            name: "Padrão".to_owned(),
            values: Vec::new(),
        }],
        planes: vec![
            RefPlane {
                name: "Esq".to_owned(),
                axis: Axis::X,
                at: Some("0".to_owned()),
            },
            RefPlane {
                name: "CentroX".to_owned(),
                axis: Axis::X,
                at: None,
            },
            RefPlane {
                name: "Dir".to_owned(),
                axis: Axis::X,
                at: Some("Largura".to_owned()),
            },
        ],
        constraints: vec![PlaneConstraint::Eq {
            planes: vec!["Esq".to_owned(), "CentroX".to_owned(), "Dir".to_owned()],
        }],
        solids: vec![Solid {
            name: "Corpo".to_owned(),
            shape: SolidShape::Extrusion {
                plane: SketchPlane::Plan,
                profile: vec![
                    ["0".to_owned(), "0".to_owned()],
                    ["Largura".to_owned(), "0".to_owned()],
                    ["Largura".to_owned(), "Profundidade".to_owned()],
                    ["0".to_owned(), "Profundidade".to_owned()],
                ],
                start: "0".to_owned(),
                end: "Altura".to_owned(),
            },
            void: false,
            material: "Madeira".to_owned(),
            visible: None,
        }],
        symbol: vec![
            SymbolLine {
                a: ["0".to_owned(), "0".to_owned()],
                b: ["Largura".to_owned(), "0".to_owned()],
                detail: Detail::Coarse,
                visible: None,
            },
            SymbolLine {
                a: ["Largura".to_owned(), "0".to_owned()],
                b: ["Largura".to_owned(), "Profundidade".to_owned()],
                detail: Detail::Coarse,
                visible: None,
            },
            SymbolLine {
                a: ["Largura".to_owned(), "Profundidade".to_owned()],
                b: ["0".to_owned(), "Profundidade".to_owned()],
                detail: Detail::Coarse,
                visible: None,
            },
            SymbolLine {
                a: ["0".to_owned(), "Profundidade".to_owned()],
                b: ["0".to_owned(), "0".to_owned()],
                detail: Detail::Coarse,
                visible: None,
            },
            SymbolLine {
                a: ["CentroX".to_owned(), "0".to_owned()],
                b: ["CentroX".to_owned(), "Profundidade".to_owned()],
                detail: Detail::Fine,
                visible: None,
            },
        ],
        nested: Vec::new(),
        connectors: Vec::new(),
        host_cut: None,
    }
}

fn detail_label(d: Detail) -> &'static str {
    match d {
        Detail::Coarse => "Grosso (Coarse)",
        Detail::Medium => "Médio (Medium)",
        Detail::Fine => "Fino (Fine)",
    }
}

fn axis_label(a: Axis) -> &'static str {
    match a {
        Axis::X => "X (vertical em planta)",
        Axis::Y => "Y (horizontal em planta)",
        Axis::Z => "Z (elevação)",
    }
}

fn draw_dashed_line(painter: &egui::Painter, a: Pos2, b: Pos2, stroke: Stroke, dash: f32) {
    let delta = b - a;
    let len = delta.length();
    if len < 1.0 {
        return;
    }
    let dir = delta / len;
    let mut t = 0.0f32;
    while t < len {
        let seg_end = (t + dash).min(len);
        painter.line_segment([a + dir * t, a + dir * seg_end], stroke);
        t += dash * 2.0;
    }
}

fn paint_3d_preview(
    ui: &mut egui::Ui,
    size: Vec2,
    state: &mut EditorState,
    evaluated: &Result<Evaluated, String>,
) {
    let (rect, drag) = ui.allocate_exact_size(size, Sense::drag());
    if drag.dragged() {
        state.yaw += drag.drag_delta().x * 0.01;
        state.pitch = (state.pitch + drag.drag_delta().y * 0.01).clamp(-1.4, 1.4);
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, Color32::from_rgb(245, 249, 253));
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, Color32::from_rgb(218, 226, 236)),
        egui::StrokeKind::Inside,
    );
    match evaluated {
        Ok(ev) => {
            let tris: Vec<_> = ev.triangles().copied().collect();
            let (cy, sy) = (state.yaw.cos() as f64, state.yaw.sin() as f64);
            let (cp, sp) = (state.pitch.cos() as f64, state.pitch.sin() as f64);
            let project = |p: [f64; 3]| {
                let x = p[0] * cy - p[1] * sy;
                let y = p[0] * sy + p[1] * cy;
                (x, p[2] * cp - y * sp)
            };
            let pts: Vec<(f64, f64)> = tris
                .iter()
                .flat_map(|t| t.iter().map(|p| project(*p)))
                .collect();
            if let (Some(minx), Some(maxx), Some(miny), Some(maxy)) = (
                pts.iter().map(|p| p.0).reduce(f64::min),
                pts.iter().map(|p| p.0).reduce(f64::max),
                pts.iter().map(|p| p.1).reduce(f64::min),
                pts.iter().map(|p| p.1).reduce(f64::max),
            ) {
                let scale = ((rect.width() as f64 - 36.0) / (maxx - minx).max(1.0))
                    .min((rect.height() as f64 - 36.0) / (maxy - miny).max(1.0));
                let centre = rect.center();
                let to_screen = |q: (f64, f64)| {
                    Pos2::new(
                        centre.x + ((q.0 - (minx + maxx) / 2.0) * scale) as f32,
                        centre.y - ((q.1 - (miny + maxy) / 2.0) * scale) as f32,
                    )
                };
                let stroke = Stroke::new(0.7, ACCENT);
                for t in &tris {
                    let s0 = to_screen(project(t[0]));
                    let s1 = to_screen(project(t[1]));
                    let s2 = to_screen(project(t[2]));
                    painter.line_segment([s0, s1], stroke);
                    painter.line_segment([s1, s2], stroke);
                    painter.line_segment([s2, s0], stroke);
                }
                for conn in &ev.connectors {
                    if let Some(at) = conn.at_mm {
                        let p = to_screen(project(at));
                        painter.circle_filled(p, 3.5, Color32::from_rgb(217, 119, 6));
                    }
                }
            }
            painter.text(
                rect.left_top() + Vec2::new(8.0, 6.0),
                egui::Align2::LEFT_TOP,
                "Vista 3D",
                egui::FontId::proportional(10.5),
                TEXT_2,
            );
            painter.text(
                rect.left_bottom() + Vec2::new(8.0, -6.0),
                egui::Align2::LEFT_BOTTOM,
                format!(
                    "{} triângulos · {} conectores · arraste p/ girar",
                    tris.len(),
                    ev.connectors.len()
                ),
                egui::FontId::proportional(10.0),
                MUTED,
            );
        }
        Err(e) => {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                e,
                egui::FontId::proportional(11.5),
                DANGER,
            );
        }
    }
}

fn paint_2d_sketch(
    ui: &mut egui::Ui,
    size: Vec2,
    family: &Family,
    detail: Detail,
    evaluated: &Result<Evaluated, String>,
) {
    let (rect, _resp) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, Color32::from_rgb(252, 253, 255));
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, Color32::from_rgb(218, 226, 236)),
        egui::StrokeKind::Inside,
    );

    let Ok(ev) = evaluated else {
        if let Err(e) = evaluated {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                e,
                egui::FontId::proportional(11.0),
                DANGER,
            );
        }
        return;
    };

    // Gather 2D bounding box across symbol lines, projected 3D footprint, and X/Y ref planes.
    let mut xs: Vec<f64> = Vec::new();
    let mut ys: Vec<f64> = Vec::new();
    for (a, b) in &ev.symbol {
        xs.push(a[0]);
        xs.push(b[0]);
        ys.push(a[1]);
        ys.push(b[1]);
    }
    for tri in ev.triangles() {
        for p in tri {
            xs.push(p[0]);
            ys.push(p[1]);
        }
    }
    for plane in &family.planes {
        if let Some(&val) = ev.values.get(&plane.name) {
            match plane.axis {
                Axis::X => xs.push(val),
                Axis::Y => ys.push(val),
                Axis::Z => {}
            }
        }
    }
    if xs.is_empty() || ys.is_empty() {
        xs.extend([-500.0, 500.0]);
        ys.extend([-500.0, 500.0]);
    }
    let minx = xs.iter().copied().fold(f64::INFINITY, f64::min);
    let maxx = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let miny = ys.iter().copied().fold(f64::INFINITY, f64::min);
    let maxy = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);

    let span_x = (maxx - minx).max(100.0);
    let span_y = (maxy - miny).max(100.0);
    let pad = 42.0;
    let scale = ((rect.width() as f64 - pad * 2.0) / span_x)
        .min((rect.height() as f64 - pad * 2.0) / span_y)
        .max(0.01);
    let cx = (minx + maxx) * 0.5;
    let cy = (miny + maxy) * 0.5;
    let to_screen = |x: f64, y: f64| -> Pos2 {
        Pos2::new(
            rect.center().x + ((x - cx) * scale) as f32,
            rect.center().y - ((y - cy) * scale) as f32,
        )
    };

    // Draw subtle origin crosshair
    let origin = to_screen(0.0, 0.0);
    let axis_stroke = Stroke::new(0.6, Color32::from_rgb(215, 222, 232));
    if rect.contains(Pos2::new(origin.x, rect.center().y)) {
        painter.line_segment(
            [
                Pos2::new(origin.x, rect.top() + 18.0),
                Pos2::new(origin.x, rect.bottom() - 18.0),
            ],
            axis_stroke,
        );
    }
    if rect.contains(Pos2::new(rect.center().x, origin.y)) {
        painter.line_segment(
            [
                Pos2::new(rect.left() + 8.0, origin.y),
                Pos2::new(rect.right() - 8.0, origin.y),
            ],
            axis_stroke,
        );
    }

    // Draw solved X/Y Reference Planes in teal dashed lines
    let plane_color = Color32::from_rgb(13, 148, 136);
    let plane_stroke = Stroke::new(1.1, plane_color);
    for plane in &family.planes {
        let Some(&val) = ev.values.get(&plane.name) else {
            continue;
        };
        match plane.axis {
            Axis::X => {
                let p = to_screen(val, cy);
                let top = Pos2::new(p.x, rect.top() + 20.0);
                let bot = Pos2::new(p.x, rect.bottom() - 20.0);
                draw_dashed_line(&painter, top, bot, plane_stroke, 5.0);
                painter.text(
                    Pos2::new(p.x + 2.0, rect.top() + 22.0),
                    egui::Align2::LEFT_TOP,
                    format!("{} ({:.0})", plane.name, val),
                    egui::FontId::proportional(9.0),
                    plane_color,
                );
            }
            Axis::Y => {
                let p = to_screen(cx, val);
                let left = Pos2::new(rect.left() + 8.0, p.y);
                let right = Pos2::new(rect.right() - 8.0, p.y);
                draw_dashed_line(&painter, left, right, plane_stroke, 5.0);
                painter.text(
                    Pos2::new(rect.right() - 8.0, p.y - 2.0),
                    egui::Align2::RIGHT_BOTTOM,
                    format!("{} ({:.0})", plane.name, val),
                    egui::FontId::proportional(9.0),
                    plane_color,
                );
            }
            Axis::Z => {}
        }
    }

    // Draw visual constraint badges (EQ / Lock) between planes
    let c_color = Color32::from_rgb(180, 83, 9);
    for constraint in &family.constraints {
        match constraint {
            PlaneConstraint::Eq { planes } if planes.len() >= 2 => {
                let axis = family
                    .planes
                    .iter()
                    .find(|p| p.name.eq_ignore_ascii_case(&planes[0]))
                    .map(|p| p.axis);
                let coords: Vec<f64> = planes
                    .iter()
                    .filter_map(|n| ev.values.get(n).copied())
                    .collect();
                if coords.len() >= 2 && axis == Some(Axis::X) {
                    let y_bar = rect.bottom() - 26.0;
                    let x0 = to_screen(coords[0], cy).x;
                    let x1 = to_screen(coords[coords.len() - 1], cy).x;
                    painter.line_segment(
                        [Pos2::new(x0, y_bar), Pos2::new(x1, y_bar)],
                        Stroke::new(1.0, c_color),
                    );
                    let mid = (x0 + x1) * 0.5;
                    let badge =
                        Rect::from_center_size(Pos2::new(mid, y_bar), Vec2::new(22.0, 13.0));
                    painter.rect_filled(badge, 3.0, Color32::from_rgb(254, 243, 199));
                    painter.rect_stroke(
                        badge,
                        3.0,
                        Stroke::new(0.8, c_color),
                        egui::StrokeKind::Inside,
                    );
                    painter.text(
                        badge.center(),
                        egui::Align2::CENTER_CENTER,
                        "EQ",
                        egui::FontId::proportional(9.0),
                        c_color,
                    );
                }
            }
            PlaneConstraint::Lock { from, to, distance } => {
                let axis = family
                    .planes
                    .iter()
                    .find(|p| p.name.eq_ignore_ascii_case(from))
                    .map(|p| p.axis);
                if let (Some(&v0), Some(&v1)) = (ev.values.get(from), ev.values.get(to))
                    && axis == Some(Axis::X)
                {
                    let y_bar = rect.bottom() - 26.0;
                    let p0 = Pos2::new(to_screen(v0, cy).x, y_bar);
                    let p1 = Pos2::new(to_screen(v1, cy).x, y_bar);
                    painter.line_segment([p0, p1], Stroke::new(1.0, c_color));
                    painter.text(
                        Pos2::new((p0.x + p1.x) * 0.5, y_bar - 7.0),
                        egui::Align2::CENTER_BOTTOM,
                        format!("🔒 {distance}"),
                        egui::FontId::proportional(9.0),
                        c_color,
                    );
                }
            }
            _ => {}
        }
    }

    // Draw faint projected 3D footprint if helpful
    let footprint_stroke = Stroke::new(0.5, Color32::from_rgba_unmultiplied(100, 116, 139, 70));
    for tri in ev.triangles() {
        let s0 = to_screen(tri[0][0], tri[0][1]);
        let s1 = to_screen(tri[1][0], tri[1][1]);
        let s2 = to_screen(tri[2][0], tri[2][1]);
        painter.line_segment([s0, s1], footprint_stroke);
        painter.line_segment([s1, s2], footprint_stroke);
        painter.line_segment([s2, s0], footprint_stroke);
    }

    // Draw 2D plan symbol lines for the active LOD
    let sym_stroke = Stroke::new(1.5, Color32::from_rgb(15, 23, 42));
    for (a, b) in &ev.symbol {
        painter.line_segment([to_screen(a[0], a[1]), to_screen(b[0], b[1])], sym_stroke);
    }

    // Draw MEP / Structural connectors in 2D
    for conn in &ev.connectors {
        if let Some(at) = conn.at_mm {
            let p = to_screen(at[0], at[1]);
            painter.circle_filled(p, 3.5, Color32::from_rgb(217, 119, 6));
            painter.text(
                p + Vec2::new(5.0, -4.0),
                egui::Align2::LEFT_BOTTOM,
                &conn.name,
                egui::FontId::proportional(9.0),
                Color32::from_rgb(180, 83, 9),
            );
        }
    }

    painter.text(
        rect.left_top() + Vec2::new(8.0, 6.0),
        egui::Align2::LEFT_TOP,
        format!("Planta 2D · {}", detail_label(detail)),
        egui::FontId::proportional(10.5),
        TEXT_2,
    );
    painter.text(
        rect.left_bottom() + Vec2::new(8.0, -6.0),
        egui::Align2::LEFT_BOTTOM,
        format!(
            "{} linhas símbolo · {} planos · {} restrições",
            ev.symbol.len(),
            family.planes.len(),
            family.constraints.len()
        ),
        egui::FontId::proportional(10.0),
        MUTED,
    );
}

impl FloorPlanApp {
    pub(super) fn families_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::Families {
            return;
        }
        let id = egui::Id::unique("family_editor_state");
        let mut state: EditorState = ctx
            .data_mut(|d| d.get_temp::<EditorState>(id))
            .unwrap_or_default();

        let mut all: Vec<Family> = self.project.families.clone();
        for f in catalog::families() {
            if !all.iter().any(|g| g.name.eq_ignore_ascii_case(&f.name)) {
                all.push(f);
            }
        }
        let favourites = family_project::favourites();
        if state.selected.is_empty() {
            state.selected = all.first().map(|f| f.name.clone()).unwrap_or_default();
        }

        let mut close = false;
        let mut copy_to_project = false;
        let mut create_new_family: Option<String> = None;
        let mut toggle_favourite = None;
        let mut updated_project_family: Option<(Family, String)> = None;

        let response = egui::Modal::new(egui::Id::unique("families_dialog"))
            .frame(super::dialogs::dialog_frame())
            .backdrop_color(super::dialogs::backdrop())
            .show(ctx, |ui| {
                ui.set_width(920.0);
                super::dialogs::dialog_title(
                    ui,
                    Icon::Layers,
                    "Editor Visual de Famílias Paramétricas",
                    "Biblioteca ampliada (arquitetura, mobiliário, estrutura e MEP) com visualização 2D/3D em tempo real, níveis de detalhe (LOD), planos de referência e edição paramétrica visual.",
                );

                ui.horizontal_top(|ui| {
                    // Left Sidebar: Filter, Search, Create New, Family List
                    ui.vertical(|ui| {
                        ui.set_width(240.0);
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("family_cat_filter")
                                .width(150.0)
                                .selected_text(state.filter.label())
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut state.filter, CategoryFilter::All, "Todas");
                                    ui.selectable_value(
                                        &mut state.filter,
                                        CategoryFilter::ProjectOnly,
                                        "Somente do projeto",
                                    );
                                    for cat in [
                                        FamilyCategory::Window,
                                        FamilyCategory::Door,
                                        FamilyCategory::Furniture,
                                        FamilyCategory::Structural,
                                        FamilyCategory::Plumbing,
                                        FamilyCategory::Electrical,
                                        FamilyCategory::Lighting,
                                        FamilyCategory::Lightning,
                                        FamilyCategory::Data,
                                        FamilyCategory::Generic,
                                    ] {
                                        ui.selectable_value(
                                            &mut state.filter,
                                            CategoryFilter::Category(cat),
                                            cat.label(),
                                        );
                                    }
                                });
                            ui.label(
                                RichText::new(format!("{}", all.len()))
                                    .size(10.5)
                                    .color(MUTED),
                            );
                        });
                        ui.add(
                            egui::TextEdit::singleline(&mut state.search)
                                .hint_text("Filtrar família...")
                                .desired_width(232.0),
                        );
                        ui.add_space(4.0);
                        egui::ScrollArea::vertical()
                            .id_salt("family_list")
                            .max_height(420.0)
                            .show(ui, |ui| {
                                let needle = state.search.trim().to_lowercase();
                                let mut sorted = all.clone();
                                sorted.sort_by_key(|f| {
                                    (
                                        !favourites.iter().any(|n| n.eq_ignore_ascii_case(&f.name)),
                                        f.category.label(),
                                        f.name.clone(),
                                    )
                                });
                                for f in &sorted {
                                    let is_proj = self
                                        .project
                                        .families
                                        .iter()
                                        .any(|pf| pf.name.eq_ignore_ascii_case(&f.name));
                                    match state.filter {
                                        CategoryFilter::All => {}
                                        CategoryFilter::ProjectOnly if !is_proj => continue,
                                        CategoryFilter::Category(c) if f.category != c => continue,
                                        _ => {}
                                    }
                                    if !needle.is_empty()
                                        && !f.name.to_lowercase().contains(&needle)
                                        && !f.category.label().to_lowercase().contains(&needle)
                                    {
                                        continue;
                                    }
                                    let fav = favourites
                                        .iter()
                                        .any(|n| n.eq_ignore_ascii_case(&f.name));
                                    let badge = if is_proj { " [Proj]" } else { "" };
                                    let label = format!(
                                        "{}{}{}",
                                        if fav { "★ " } else { "" },
                                        f.name,
                                        badge
                                    );
                                    let chosen = f.name == state.selected;
                                    if ui
                                        .selectable_label(chosen, RichText::new(label).size(11.5))
                                        .on_hover_text(format!(
                                            "{} — {}",
                                            f.category.label(),
                                            f.description
                                        ))
                                        .clicked()
                                        && !chosen
                                    {
                                        state.selected = f.name.clone();
                                        state.type_name.clear();
                                        state.values.clear();
                                    }
                                }
                            });
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut state.new_family_name)
                                    .hint_text("Nome da nova família")
                                    .desired_width(142.0),
                            );
                            if secondary_button(ui, "+ Nova").clicked() {
                                let name = state.new_family_name.trim();
                                let final_name = if name.is_empty() {
                                    format!("Família personalizada {}", self.project.families.len() + 1)
                                } else {
                                    name.to_owned()
                                };
                                create_new_family = Some(final_name);
                                state.new_family_name.clear();
                            }
                        });
                    });

                    ui.separator();

                    // Right Workspace: Preview + Visual Authoring
                    ui.vertical(|ui| {
                        let Some(family) = all.iter().find(|f| f.name == state.selected).cloned() else {
                            return;
                        };
                        let is_project_family = self
                            .project
                            .families
                            .iter()
                            .any(|pf| pf.name.eq_ignore_ascii_case(&family.name));

                        // Header row: Name, Category, Type, ViewMode, LOD
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(&family.name)
                                        .strong()
                                        .size(14.0)
                                        .color(TEXT),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {}",
                                        family.category.label(),
                                        if is_project_family {
                                            "Editável no projeto"
                                        } else {
                                            "Biblioteca padrão (somente leitura)"
                                        }
                                    ))
                                    .size(10.5)
                                    .color(MUTED),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if !is_project_family
                                        && primary_button(ui, "Editar cópia no projeto").clicked()
                                    {
                                        copy_to_project = true;
                                    }
                                    let fav = favourites
                                        .iter()
                                        .any(|n| n.eq_ignore_ascii_case(&family.name));
                                    if secondary_button(
                                        ui,
                                        if fav { "★ Favorita" } else { "☆ Favoritar" },
                                    )
                                    .clicked()
                                    {
                                        toggle_favourite = Some((family.name.clone(), !fav));
                                    }
                                },
                            );
                        });

                        // Controls bar: Type + LOD + ViewMode
                        ui.horizontal(|ui| {
                            if !family.types.is_empty() {
                                egui::ComboBox::from_id_salt("family_type_combo")
                                    .selected_text(if state.type_name.is_empty() {
                                        family.types[0].name.clone()
                                    } else {
                                        state.type_name.clone()
                                    })
                                    .width(175.0)
                                    .show_ui(ui, |ui| {
                                        for t in &family.types {
                                            ui.selectable_value(
                                                &mut state.type_name,
                                                t.name.clone(),
                                                &t.name,
                                            );
                                        }
                                    });
                            }
                            ui.separator();
                            ui.label(RichText::new("LOD:").size(11.0).color(TEXT_2));
                            ui.selectable_value(&mut state.detail, Detail::Coarse, "Grosso");
                            ui.selectable_value(&mut state.detail, Detail::Medium, "Médio");
                            ui.selectable_value(&mut state.detail, Detail::Fine, "Fino");
                            ui.separator();
                            ui.selectable_value(&mut state.view_mode, ViewMode::Split, "2D + 3D");
                            ui.selectable_value(&mut state.view_mode, ViewMode::Only2D, "2D Planta");
                            ui.selectable_value(&mut state.view_mode, ViewMode::Only3D, "3D");
                        });

                        let evaluated = family.evaluate(
                            &state.type_name,
                            &state.values,
                            state.detail,
                            &|n| self.project.family_definition(n),
                        );

                        // Viewport area (2D Sketch + 3D Orbitable)
                        ui.add_space(4.0);
                        match state.view_mode {
                            ViewMode::Split => {
                                ui.horizontal(|ui| {
                                    paint_2d_sketch(
                                        ui,
                                        Vec2::new(322.0, 235.0),
                                        &family,
                                        state.detail,
                                        &evaluated,
                                    );
                                    paint_3d_preview(
                                        ui,
                                        Vec2::new(322.0, 235.0),
                                        &mut state,
                                        &evaluated,
                                    );
                                });
                            }
                            ViewMode::Only2D => {
                                paint_2d_sketch(
                                    ui,
                                    Vec2::new(652.0, 235.0),
                                    &family,
                                    state.detail,
                                    &evaluated,
                                );
                            }
                            ViewMode::Only3D => {
                                paint_3d_preview(
                                    ui,
                                    Vec2::new(652.0, 235.0),
                                    &mut state,
                                    &evaluated,
                                );
                            }
                        }

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.selectable_value(
                                &mut state.tab,
                                EditorTab::Parameters,
                                format!("Parâmetros ({})", family.parameters.len()),
                            );
                            ui.selectable_value(
                                &mut state.tab,
                                EditorTab::PlanesConstraints,
                                format!(
                                    "Planos & Restrições ({}/{})",
                                    family.planes.len(),
                                    family.constraints.len()
                                ),
                            );
                            ui.selectable_value(
                                &mut state.tab,
                                EditorTab::SolidsSymbol,
                                format!(
                                    "Sólidos & Símbolo 2D ({}/{})",
                                    family.solids.len(),
                                    family.symbol.len()
                                ),
                            );
                        });
                        ui.separator();

                        // Tab Body
                        egui::ScrollArea::vertical()
                            .id_salt("family_editor_tab_body")
                            .max_height(195.0)
                            .show(ui, |ui| match state.tab {
                                EditorTab::Parameters => {
                                    egui::Grid::new("family_params")
                                        .striped(true)
                                        .num_columns(3)
                                        .show(ui, |ui| {
                                            for (idx, p) in family.parameters.iter().enumerate() {
                                                ui.label(RichText::new(&p.name).size(11.5));
                                                let current = evaluated
                                                    .as_ref()
                                                    .ok()
                                                    .and_then(|e| e.values.get(&p.name).copied())
                                                    .unwrap_or(p.default);
                                                if p.instance && p.formula.is_none() {
                                                    let mut v = current;
                                                    if ui
                                                        .add(
                                                            egui::DragValue::new(&mut v)
                                                                .speed(10.0)
                                                                .suffix(" mm"),
                                                        )
                                                        .changed()
                                                    {
                                                        state
                                                            .values
                                                            .retain(|(n, _)| n != &p.name);
                                                        state.values.push((p.name.clone(), v));
                                                    }
                                                } else {
                                                    let how = match &p.formula {
                                                        Some(f) => format!("{current:.1} = {f}"),
                                                        None => format!("{current:.1} (tipo)"),
                                                    };
                                                    ui.label(
                                                        RichText::new(how)
                                                            .size(11.0)
                                                            .color(TEXT_2),
                                                    );
                                                }
                                                if is_project_family
                                                    && ui.small_button("×").clicked()
                                                {
                                                    let mut next = family.clone();
                                                    next.parameters.remove(idx);
                                                    updated_project_family = Some((
                                                        next,
                                                        format!("Parâmetro '{}' removido.", p.name),
                                                    ));
                                                } else {
                                                    ui.label("");
                                                }
                                                ui.end_row();
                                            }
                                        });
                                    if is_project_family {
                                        ui.add_space(6.0);
                                        ui.horizontal(|ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut state.new_param_name,
                                                )
                                                .hint_text("Nome do parâmetro")
                                                .desired_width(130.0),
                                            );
                                            ui.add(
                                                egui::DragValue::new(&mut state.new_param_default)
                                                    .speed(10.0)
                                                    .suffix(" mm"),
                                            );
                                            ui.checkbox(&mut state.new_param_instance, "Instância");
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut state.new_param_formula,
                                                )
                                                .hint_text("Fórmula opcional (ex: Largura / 2)")
                                                .desired_width(170.0),
                                            );
                                            if secondary_button(ui, "+ Parâmetro").clicked()
                                                && !state.new_param_name.trim().is_empty()
                                            {
                                                let mut next = family.clone();
                                                let name = state.new_param_name.trim().to_owned();
                                                let formula_txt =
                                                    state.new_param_formula.trim().to_owned();
                                                next.parameters.push(FamilyParameter {
                                                    name: name.clone(),
                                                    formula: (!formula_txt.is_empty())
                                                        .then_some(formula_txt),
                                                    instance: state.new_param_instance,
                                                    default: state.new_param_default,
                                                });
                                                state.new_param_name.clear();
                                                state.new_param_formula.clear();
                                                updated_project_family = Some((
                                                    next,
                                                    format!("Parâmetro '{name}' adicionado."),
                                                ));
                                            }
                                        });
                                    }
                                }
                                EditorTab::PlanesConstraints => {
                                    ui.label(
                                        RichText::new("Planos de referência").strong().size(11.5),
                                    );
                                    for (idx, plane) in family.planes.iter().enumerate() {
                                        ui.horizontal(|ui| {
                                            let solved = evaluated
                                                .as_ref()
                                                .ok()
                                                .and_then(|e| e.values.get(&plane.name).copied())
                                                .map(|v| format!("{v:.1} mm"))
                                                .unwrap_or_else(|| "livre".to_owned());
                                            ui.label(
                                                RichText::new(format!(
                                                    "• {} [{}] = {} (fórmula: {})",
                                                    plane.name,
                                                    axis_label(plane.axis),
                                                    solved,
                                                    plane.at.as_deref().unwrap_or("por restrição")
                                                ))
                                                .size(11.0),
                                            );
                                            if is_project_family && ui.small_button("×").clicked() {
                                                let mut next = family.clone();
                                                next.planes.remove(idx);
                                                updated_project_family = Some((
                                                    next,
                                                    format!("Plano '{}' removido.", plane.name),
                                                ));
                                            }
                                        });
                                    }
                                    if is_project_family {
                                        ui.horizontal(|ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut state.new_plane_name,
                                                )
                                                .hint_text("Nome plano")
                                                .desired_width(105.0),
                                            );
                                            egui::ComboBox::from_id_salt("new_plane_axis")
                                                .selected_text(axis_label(state.new_plane_axis))
                                                .width(140.0)
                                                .show_ui(ui, |ui| {
                                                    ui.selectable_value(
                                                        &mut state.new_plane_axis,
                                                        Axis::X,
                                                        axis_label(Axis::X),
                                                    );
                                                    ui.selectable_value(
                                                        &mut state.new_plane_axis,
                                                        Axis::Y,
                                                        axis_label(Axis::Y),
                                                    );
                                                    ui.selectable_value(
                                                        &mut state.new_plane_axis,
                                                        Axis::Z,
                                                        axis_label(Axis::Z),
                                                    );
                                                });
                                            ui.add(
                                                egui::TextEdit::singleline(&mut state.new_plane_at)
                                                    .hint_text("Posição (ex: Largura / 2 ou vazio)")
                                                    .desired_width(175.0),
                                            );
                                            if secondary_button(ui, "+ Plano").clicked()
                                                && !state.new_plane_name.trim().is_empty()
                                            {
                                                let mut next = family.clone();
                                                let name = state.new_plane_name.trim().to_owned();
                                                let at = state.new_plane_at.trim().to_owned();
                                                next.planes.push(RefPlane {
                                                    name: name.clone(),
                                                    axis: state.new_plane_axis,
                                                    at: (!at.is_empty()).then_some(at),
                                                });
                                                state.new_plane_name.clear();
                                                state.new_plane_at.clear();
                                                updated_project_family = Some((
                                                    next,
                                                    format!("Plano '{name}' adicionado."),
                                                ));
                                            }
                                        });
                                    }

                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new("Restrições entre planos (EQ / Lock)")
                                            .strong()
                                            .size(11.5),
                                    );
                                    for (idx, c) in family.constraints.iter().enumerate() {
                                        ui.horizontal(|ui| {
                                            let desc = match c {
                                                PlaneConstraint::Eq { planes } => {
                                                    format!("EQ({})", planes.join(", "))
                                                }
                                                PlaneConstraint::Lock { from, to, distance } => {
                                                    format!("LOCK {from} → {to} = {distance}")
                                                }
                                            };
                                            ui.label(RichText::new(format!("• {desc}")).size(11.0));
                                            if is_project_family && ui.small_button("×").clicked() {
                                                let mut next = family.clone();
                                                next.constraints.remove(idx);
                                                updated_project_family = Some((
                                                    next,
                                                    "Restrição removida.".to_owned(),
                                                ));
                                            }
                                        });
                                    }
                                    if is_project_family {
                                        ui.horizontal(|ui| {
                                            ui.selectable_value(
                                                &mut state.new_constraint_is_lock,
                                                true,
                                                "Lock",
                                            );
                                            ui.selectable_value(
                                                &mut state.new_constraint_is_lock,
                                                false,
                                                "EQ",
                                            );
                                            if state.new_constraint_is_lock {
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut state.new_lock_from,
                                                    )
                                                    .hint_text("De (plano)")
                                                    .desired_width(90.0),
                                                );
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut state.new_lock_to,
                                                    )
                                                    .hint_text("Para (plano)")
                                                    .desired_width(90.0),
                                                );
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut state.new_lock_dist,
                                                    )
                                                    .hint_text("Distância")
                                                    .desired_width(90.0),
                                                );
                                                if secondary_button(ui, "+ Lock").clicked()
                                                    && !state.new_lock_from.trim().is_empty()
                                                    && !state.new_lock_to.trim().is_empty()
                                                {
                                                    let mut next = family.clone();
                                                    next.constraints.push(PlaneConstraint::Lock {
                                                        from: state.new_lock_from.trim().to_owned(),
                                                        to: state.new_lock_to.trim().to_owned(),
                                                        distance: state
                                                            .new_lock_dist
                                                            .trim()
                                                            .to_owned(),
                                                    });
                                                    updated_project_family = Some((
                                                        next,
                                                        "Restrição Lock adicionada.".to_owned(),
                                                    ));
                                                }
                                            } else {
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut state.new_eq_planes,
                                                    )
                                                    .hint_text("Planos separados por vírgula (Esq, Centro, Dir)")
                                                    .desired_width(280.0),
                                                );
                                                if secondary_button(ui, "+ EQ").clicked() {
                                                    let planes: Vec<String> = state
                                                        .new_eq_planes
                                                        .split(',')
                                                        .map(|s| s.trim().to_owned())
                                                        .filter(|s| !s.is_empty())
                                                        .collect();
                                                    if planes.len() >= 3 {
                                                        let mut next = family.clone();
                                                        next.constraints
                                                            .push(PlaneConstraint::Eq { planes });
                                                        state.new_eq_planes.clear();
                                                        updated_project_family = Some((
                                                            next,
                                                            "Restrição EQ adicionada.".to_owned(),
                                                        ));
                                                    }
                                                }
                                            }
                                        });
                                    }
                                }
                                EditorTab::SolidsSymbol => {
                                    ui.label(
                                        RichText::new("Sólidos / Vazios 3D").strong().size(11.5),
                                    );
                                    for (idx, s) in family.solids.iter().enumerate() {
                                        ui.horizontal(|ui| {
                                            let kind = if s.void { "Vazio" } else { &s.material };
                                            ui.label(
                                                RichText::new(format!("• {} ({kind})", s.name))
                                                    .size(11.0),
                                            );
                                            if is_project_family && ui.small_button("×").clicked() {
                                                let mut next = family.clone();
                                                next.solids.remove(idx);
                                                updated_project_family = Some((
                                                    next,
                                                    format!("Sólido '{}' removido.", s.name),
                                                ));
                                            }
                                        });
                                    }
                                    if is_project_family {
                                        ui.horizontal(|ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut state.new_solid_name,
                                                )
                                                .hint_text("Nome")
                                                .desired_width(82.0),
                                            );
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut state.new_solid_material,
                                                )
                                                .hint_text("Material")
                                                .desired_width(72.0),
                                            );
                                            ui.checkbox(&mut state.new_solid_void, "Vazio");
                                            egui::ComboBox::from_id_salt("new_solid_plane")
                                                .selected_text(match state.new_solid_plane {
                                                    SketchPlane::Plan => "Planta",
                                                    SketchPlane::Front => "Frente",
                                                    SketchPlane::Side => "Lateral",
                                                })
                                                .width(68.0)
                                                .show_ui(ui, |ui| {
                                                    ui.selectable_value(
                                                        &mut state.new_solid_plane,
                                                        SketchPlane::Plan,
                                                        "Planta",
                                                    );
                                                    ui.selectable_value(
                                                        &mut state.new_solid_plane,
                                                        SketchPlane::Front,
                                                        "Frente",
                                                    );
                                                    ui.selectable_value(
                                                        &mut state.new_solid_plane,
                                                        SketchPlane::Side,
                                                        "Lateral",
                                                    );
                                                });
                                        });
                                        ui.horizontal(|ui| {
                                            // The far corner defaults to the parameter
                                            // names; 68 px clipped "Profundidade".
                                            let corner_width = field_width_for(ui, "Profundidade");
                                            ui.label(RichText::new("Perfil:").size(10.5));
                                            ui.add(egui::TextEdit::singleline(&mut state.new_solid_x0).desired_width(52.0));
                                            ui.add(egui::TextEdit::singleline(&mut state.new_solid_y0).desired_width(52.0));
                                            ui.label("→");
                                            ui.add(egui::TextEdit::singleline(&mut state.new_solid_x1).desired_width(corner_width));
                                            ui.add(egui::TextEdit::singleline(&mut state.new_solid_y1).desired_width(corner_width));
                                            ui.label(RichText::new("Extrusão:").size(10.5));
                                            ui.add(egui::TextEdit::singleline(&mut state.new_solid_start).desired_width(48.0));
                                            ui.label("..").on_hover_text("Início até fim");
                                            ui.add(egui::TextEdit::singleline(&mut state.new_solid_end).desired_width(56.0));
                                            if secondary_button(ui, "+ Sólido").clicked()
                                                && !state.new_solid_name.trim().is_empty()
                                            {
                                                let mut next = family.clone();
                                                let x0 = state.new_solid_x0.trim().to_owned();
                                                let y0 = state.new_solid_y0.trim().to_owned();
                                                let x1 = state.new_solid_x1.trim().to_owned();
                                                let y1 = state.new_solid_y1.trim().to_owned();
                                                let name = state.new_solid_name.trim().to_owned();
                                                next.solids.push(Solid {
                                                    name: name.clone(),
                                                    shape: SolidShape::Extrusion {
                                                        plane: state.new_solid_plane,
                                                        profile: vec![
                                                            [x0.clone(), y0.clone()],
                                                            [x1.clone(), y0],
                                                            [x1, y1.clone()],
                                                            [x0, y1],
                                                        ],
                                                        start: state.new_solid_start.trim().to_owned(),
                                                        end: state.new_solid_end.trim().to_owned(),
                                                    },
                                                    void: state.new_solid_void,
                                                    material: state.new_solid_material.trim().to_owned(),
                                                    visible: None,
                                                });
                                                updated_project_family = Some((
                                                    next,
                                                    format!("Sólido '{name}' adicionado."),
                                                ));
                                            }
                                        });
                                        ui.add_space(6.0);
                                        ui.label(
                                            RichText::new("Adicionar linha de símbolo 2D por LOD")
                                                .strong()
                                                .size(11.5),
                                        );
                                        ui.horizontal(|ui| {
                                            // Same as the solid's far corner: "Profundidade" by default.
                                            let corner_width = field_width_for(ui, "Profundidade");
                                            ui.add(egui::TextEdit::singleline(&mut state.new_sym_ax).desired_width(58.0));
                                            ui.add(egui::TextEdit::singleline(&mut state.new_sym_ay).desired_width(58.0));
                                            ui.label("→");
                                            ui.add(egui::TextEdit::singleline(&mut state.new_sym_bx).desired_width(corner_width));
                                            ui.add(egui::TextEdit::singleline(&mut state.new_sym_by).desired_width(corner_width));
                                            egui::ComboBox::from_id_salt("new_sym_detail")
                                                .selected_text(detail_label(state.new_sym_detail))
                                                .width(120.0)
                                                .show_ui(ui, |ui| {
                                                    ui.selectable_value(
                                                        &mut state.new_sym_detail,
                                                        Detail::Coarse,
                                                        detail_label(Detail::Coarse),
                                                    );
                                                    ui.selectable_value(
                                                        &mut state.new_sym_detail,
                                                        Detail::Medium,
                                                        detail_label(Detail::Medium),
                                                    );
                                                    ui.selectable_value(
                                                        &mut state.new_sym_detail,
                                                        Detail::Fine,
                                                        detail_label(Detail::Fine),
                                                    );
                                                });
                                            if secondary_button(ui, "+ Linha 2D").clicked() {
                                                let mut next = family.clone();
                                                next.symbol.push(SymbolLine {
                                                    a: [
                                                        state.new_sym_ax.trim().to_owned(),
                                                        state.new_sym_ay.trim().to_owned(),
                                                    ],
                                                    b: [
                                                        state.new_sym_bx.trim().to_owned(),
                                                        state.new_sym_by.trim().to_owned(),
                                                    ],
                                                    detail: state.new_sym_detail,
                                                    visible: None,
                                                });
                                                updated_project_family = Some((
                                                    next,
                                                    "Linha de símbolo 2D adicionada.".to_owned(),
                                                ));
                                            }
                                        });
                                    }
                                }
                            });
                    });
                });

                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Fechar").clicked() {
                        close = true;
                    }
                });
            });

        if let Some((name, fav)) = toggle_favourite {
            self.message = match family_project::set_favourite(&name, fav) {
                Ok(_) => format!("{name}: favoritos atualizados."),
                Err(e) => e,
            };
        }
        if let Some(new_name) = create_new_family {
            let previous = self.project.clone();
            let fam = starter_custom_family(&new_name);
            self.project
                .families
                .retain(|f| !f.name.eq_ignore_ascii_case(&fam.name));
            self.project.families.push(fam);
            self.record_change(previous);
            state.selected = new_name.clone();
            state.type_name.clear();
            state.values.clear();
            self.message = format!("Nova família '{new_name}' criada no projeto.");
        }
        if copy_to_project
            && let Some(family) = all.iter().find(|f| f.name == state.selected).cloned()
        {
            let previous = self.project.clone();
            self.project
                .families
                .retain(|f| !f.name.eq_ignore_ascii_case(&family.name));
            self.project.families.push(family);
            self.record_change(previous);
            self.message = "Família copiada para o projeto — edição visual liberada.".to_owned();
        }
        if let Some((updated, msg)) = updated_project_family {
            let previous = self.project.clone();
            self.project
                .families
                .retain(|f| !f.name.eq_ignore_ascii_case(&updated.name));
            self.project.families.push(updated);
            self.record_change(previous);
            self.message = msg;
        }
        ctx.data_mut(|d| d.insert_temp(id, state));
        if close || response.should_close() {
            self.active_doc_dialog = DocDialog::None;
        }
    }
}
