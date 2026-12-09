use super::super::{FloorPlanApp, Selection, Tool, theme::*};
use super::icons::{self, Icon};
use super::widgets::{
    danger_button, field_width_for, primary_button, secondary_button, tip, toggle_pill,
};
use crate::domain::{geometry::format_meters, model::OpeningKind};
use eframe::egui::{self, Key, Pos2, Rect, RichText, Sense, Stroke, Ui, vec2};

mod drafting;
mod modify;

pub(super) fn tool_icon(tool: Tool) -> Icon {
    match tool {
        Tool::Move => Icon::Select,
        Tool::Terrain => Icon::Terrain,
        Tool::Wall => Icon::Wall,
        Tool::Room => Icon::Room,
        Tool::RoomPolygon => Icon::RoomPolygon,
        Tool::Opening(OpeningKind::Door) => Icon::Door,
        Tool::Opening(OpeningKind::Window) => Icon::Window,
        Tool::Opening(OpeningKind::SaloonDoor) => Icon::SaloonDoor,
        Tool::Opening(OpeningKind::Gap) => Icon::Gap,
        Tool::Opening(OpeningKind::Gate) => Icon::Gate,
        Tool::Fixture(kind) => Icon::Fixture(kind),
        Tool::Measure => Icon::Ruler,
        Tool::ZoomWindow => Icon::ZoomIn,
        Tool::Draw(kind) => Icon::Glyph(kind.glyph()),
        Tool::Markup(_) => Icon::TextNote,
        Tool::Modify(kind) => Icon::Glyph(kind.glyph()),
        Tool::Constrain(kind) => Icon::Glyph(kind.glyph()),
    }
}

pub(super) fn tool_name(tool: Tool) -> &'static str {
    match tool {
        Tool::Move => "Selecionar",
        Tool::Terrain => "Terreno",
        Tool::Wall => "Parede",
        Tool::Room => "Cômodo",
        Tool::RoomPolygon => "Cômodo livre",
        Tool::Opening(OpeningKind::Door) => "Porta",
        Tool::Opening(OpeningKind::Window) => "Janela",
        Tool::Opening(OpeningKind::SaloonDoor) => "Porta vai-e-vem",
        Tool::Opening(OpeningKind::Gap) => "Vão livre",
        Tool::Opening(OpeningKind::Gate) => "Portão",
        Tool::Fixture(kind) => kind.label(),
        Tool::Measure => "Medir",
        Tool::ZoomWindow => "Zoom janela",
        Tool::Draw(kind) => kind.label(),
        Tool::Markup(_) => "Marcações",
        Tool::Modify(kind) => kind.label(),
        Tool::Constrain(kind) => kind.label(),
    }
}

fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(13.0, 22.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.center().x, rect.top()),
            Pos2::new(rect.center().x, rect.bottom()),
        ],
        Stroke::new(1.0, BORDER),
    );
}

fn caption(ui: &mut Ui, text: &str) {
    let text_tr = crate::i18n::tr_text(text);
    let text: &str = &text_tr;
    ui.label(RichText::new(text).color(MUTED).size(12.0));
}

fn chip(ui: &mut Ui, text: &str) -> egui::Response {
    let text_tr = crate::i18n::tr_text(text);
    let text: &str = &text_tr;
    egui::Frame::new()
        .fill(PANEL_ALT)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(TEXT_2).size(12.0));
        })
        .response
}

impl FloorPlanApp {
    pub(super) fn options_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            // Fixed 26 px height across ALL tools so switching tools never shifts the canvas.
            ui.set_min_height(26.0);
            ui.set_max_height(26.0);
            ui.spacing_mut().item_spacing.x = 6.0;

            let tool = self.tool;
            let aided = matches!(
                tool,
                Tool::Wall
                    | Tool::Room
                    | Tool::RoomPolygon
                    | Tool::Terrain
                    | Tool::Measure
                    | Tool::Draw(_)
            ) || matches!(tool, Tool::Modify(kind) if kind.uses_selection());

            // Reserve exact right-hand width for drafting aids so left tool options
            // scroll cleanly instead of ever colliding on 1000–1280 px viewports.
            let right_reserve = if aided { 268.0 } else { 0.0 };
            let left_max_w = (ui.available_width() - right_reserve).max(160.0);

            ui.allocate_ui_with_layout(
                vec2(left_max_w, 26.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().scroll = egui::style::ScrollStyle::thin();
                    egui::ScrollArea::horizontal()
                        .id_salt("options_bar_left")
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                        )
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.set_min_height(26.0);
                                ui.spacing_mut().item_spacing.x = 6.0;

                                // Active tool pill
                                let name = crate::i18n::tr(tool_name(tool));
                                let galley = ui.painter().layout_no_wrap(
                                    name.to_owned(),
                                    strong(12.5),
                                    ACCENT_TEXT,
                                );
                                let (rect, _) = ui.allocate_exact_size(
                                    vec2(galley.size().x + 30.0, 24.0),
                                    Sense::hover(),
                                );
                                let painter = ui.painter();
                                painter.rect_filled(rect, 5, ACCENT_SOFT);
                                icons::paint(
                                    painter,
                                    Rect::from_center_size(
                                        Pos2::new(rect.left() + 13.0, rect.center().y),
                                        vec2(15.0, 15.0),
                                    ),
                                    tool_icon(tool),
                                    ACCENT_TEXT,
                                    ACCENT,
                                );
                                painter.galley(
                                    Pos2::new(
                                        rect.left() + 25.0,
                                        rect.center().y - galley.size().y / 2.0,
                                    ),
                                    galley,
                                    ACCENT_TEXT,
                                );
                                divider(ui);

                                if self.project.floors.levels.len() > 1 {
                                    let mut switch_to = None;
                                    let active_id = self.project.floors.active_floor_id;
                                    for level in &self.project.floors.levels {
                                        if toggle_pill(
                                            ui,
                                            &level.name,
                                            Some(level.id) == active_id,
                                            &level.label_with_elevation(),
                                        )
                                        .clicked()
                                        {
                                            switch_to = Some(level.id);
                                        }
                                    }
                                    if let Some(id) = switch_to
                                        && self.project.switch_floor(id).is_ok()
                                    {
                                        self.active_tab_floor_id =
                                            self.project.floors.active_floor_id;
                                        self.clear_selection();
                                        self.sync_inspector_fields();
                                    }
                                    divider(ui);
                                }

                                match tool {
                                    Tool::Terrain => self.terrain_options(ui),
                                    Tool::Wall => {
                                        caption(ui, "Função");
                                        for role in crate::domain::wall_layers::WallRole::ALL {
                                            let active = self.wall_role == role
                                                && self.wall_use_role_preset;
                                            if toggle_pill(ui, role.short_label(), active, role.hint())
                                                .clicked()
                                            {
                                                if active {
                                                    self.wall_use_role_preset = false;
                                                } else {
                                                    self.wall_role = role;
                                                    self.wall_use_role_preset = true;
                                                }
                                            }
                                        }
                                        divider(ui);
                                        caption(ui, "Ref.");
                                        for reference in
                                            crate::domain::wall_reference::WallReference::ALL
                                        {
                                            if toggle_pill(
                                                ui,
                                                reference.short_label(),
                                                self.wall_reference == reference,
                                                "Alinhamento da parede ao desenhar (Tab alterna)",
                                            )
                                            .clicked()
                                            {
                                                self.wall_reference = reference;
                                            }
                                        }
                                        divider(ui);
                                        if toggle_pill(
                                            ui,
                                            "Curva",
                                            self.wall_curved,
                                            "Desenha parede curva em arco por 3 pontos (início → fim → curvatura)",
                                        )
                                        .clicked()
                                        {
                                            self.wall_curved = !self.wall_curved;
                                            self.wall_curved_end = None;
                                        }
                                        if toggle_pill(
                                            ui,
                                            "Cadeia",
                                            self.wall_chain,
                                            "Conecta automaticamente a próxima parede no fim da anterior (Esc encerra)",
                                        )
                                        .clicked()
                                        {
                                            self.wall_chain = !self.wall_chain;
                                        }
                                        if toggle_pill(
                                            ui,
                                            "Auto-cômodos",
                                            self.auto_detect_rooms,
                                            "Detecta e cria cômodos automaticamente ao fechar ou dividir circuitos de paredes",
                                        )
                                        .clicked()
                                        {
                                            self.auto_detect_rooms = !self.auto_detect_rooms;
                                        }
                                        divider(ui);
                                        self.masonry_options(ui);
                                    }
                                    Tool::Room => self.masonry_options(ui),
                                    Tool::Draw(kind) => self.draw_options(ui, kind),
                                    Tool::Markup(_) => { ui.label(crate::i18n::tr("Marque, comente e acompanhe as pendências da planta.")); },
                                    Tool::Modify(kind) => self.modify_options(ui, kind),
                                    Tool::Constrain(kind) => self.constrain_options(ui, kind),
                                    Tool::RoomPolygon => {
                                        self.masonry_options(ui);
                                        divider(ui);
                                        let corners = self.polygon_draft.len();
                                        chip(
                                            ui,
                                            &match corners {
                                                0 => "nenhum canto".to_owned(),
                                                1 => "1 canto".to_owned(),
                                                count => format!("{count} cantos"),
                                            },
                                        );
                                        caption(
                                            ui,
                                            "Feche no 1º canto ou Enter · Backspace desfaz",
                                        );
                                    }
                                    Tool::Opening(kind) => {
                                        let width = self.effective_opening_tool_width(kind);
                                        caption(ui, "Largura");
                                        let presets: &[f64] = match kind {
                                            OpeningKind::Door => &[0.70, 0.80, 0.90, 1.00, 1.20],
                                            OpeningKind::Window => &[0.60, 1.00, 1.20, 1.50, 2.00],
                                            OpeningKind::Gate => &[1.00, 2.50, 3.00, 3.50, 4.00],
                                            OpeningKind::SaloonDoor => &[0.80, 1.00, 1.20, 1.60],
                                            OpeningKind::Gap => &[0.90, 1.20, 1.60, 2.00, 2.50],
                                        };
                                        egui::ComboBox::from_id_salt("opening_tool_width_combo")
                                            .width(74.0)
                                            .selected_text(
                                                RichText::new(format_meters(width)).size(12.0),
                                            )
                                            .show_ui(ui, |ui| {
                                                for &preset in presets {
                                                    if ui
                                                        .selectable_label(
                                                            (width - preset).abs() < 1e-3,
                                                            format_meters(preset),
                                                        )
                                                        .clicked()
                                                    {
                                                        self.opening_tool_width = Some(preset);
                                                    }
                                                }
                                            });
                                        if matches!(kind, OpeningKind::Door | OpeningKind::Gate) {
                                            caption(ui, "Tipo");
                                            let current = self.opening_tool_door_type;
                                            egui::ComboBox::from_id_salt("opening_tool_door_type")
                                                .width(120.0)
                                                .selected_text(
                                                    RichText::new(current.short_label()).size(12.0),
                                                )
                                                .show_ui(ui, |ui| {
                                                    for dt in crate::domain::openings::DoorType::ALL
                                                    {
                                                        if ui
                                                            .selectable_label(
                                                                current == dt,
                                                                dt.label(),
                                                            )
                                                            .clicked()
                                                        {
                                                            self.opening_tool_door_type = dt;
                                                        }
                                                    }
                                                });
                                        } else if kind == OpeningKind::Window {
                                            caption(ui, "Tipo");
                                            let current = self.opening_tool_window_type;
                                            egui::ComboBox::from_id_salt("opening_tool_window_type")
                                                .width(115.0)
                                                .selected_text(
                                                    RichText::new(current.short_label()).size(12.0),
                                                )
                                                .show_ui(ui, |ui| {
                                                    for wt in
                                                        crate::domain::openings::WindowType::ALL
                                                    {
                                                        if ui
                                                            .selectable_label(
                                                                current == wt,
                                                                wt.label(),
                                                            )
                                                            .clicked()
                                                        {
                                                            self.opening_tool_window_type = wt;
                                                        }
                                                    }
                                                });
                                        }
                                        if kind.is_door()
                                            && tip(
                                                secondary_button(ui, "Inverter (Espaço)"),
                                                "Inverte o lado de abertura da porta antes de clicar (Shift+I troca a dobradiça)",
                                            )
                                            .clicked()
                                        {
                                            self.flip_selected_door(true, false);
                                        }
                                        divider(ui);
                                        caption(
                                            ui,
                                            "Encaixe automático no centro e bonecas (10/15 cm).",
                                        );
                                    }
                                    Tool::Fixture(kind) => {
                                        let (width, depth) = self.fixture_tool_size(kind);
                                        if let Some(item) = &self.fixture_preset {
                                            caption(ui, &item.name);
                                            divider(ui);
                                        }
                                        caption(ui, "Tamanho");
                                        chip(
                                            ui,
                                            &format!("{width:.2} × {depth:.2} m").replace('.', ","),
                                        );
                                        caption(ui, "Giro");
                                        chip(ui, &format!("{}°", self.fixture_turns as u32 * 90));
                                        if tip(
                                            secondary_button(ui, "Girar (G)"),
                                            "Gira o próximo objeto colocado longe das paredes",
                                        )
                                        .clicked()
                                        {
                                            self.fixture_turns = (self.fixture_turns + 1) % 4;
                                        }
                                        divider(ui);
                                        let wall_cm =
                                            (self.project.masonry.thickness() * 100.0).round()
                                                as i32;
                                        if matches!(
                                            kind,
                                            crate::domain::fixtures::FixtureKind::Column
                                                | crate::domain::fixtures::FixtureKind::Footing
                                                | crate::domain::fixtures::FixtureKind::PileCap
                                        ) {
                                            caption(ui, "Encaixa nos encontros e eixos das paredes.");
                                        } else if kind.mounts_on_wall() {
                                        caption(
                                            ui,
                                            &format!(
                                                "Encosta automaticamente na face da parede ({wall_cm} cm)."
                                            ),
                                        );
                                        } else {
                                            caption(ui,"Posição livre · clique para inserir · G gira.");
                                        }
                                    }
                                    Tool::Move => self.selection_options(ui),
                                    Tool::Measure => {
                                        for mode in super::super::MeasureMode::ALL {
                                            if toggle_pill(
                                                ui,
                                                mode.label(),
                                                self.measure_mode == mode,
                                                mode.hint(),
                                            )
                                            .clicked()
                                            {
                                                self.measure_mode = mode;
                                                self.measure_points.clear();
                                                self.creation_state =
                                                    super::super::CreationState::Idle;
                                            }
                                        }
                                        divider(ui);
                                        caption(ui, "Medidas");
                                        chip(ui, &self.measurements.len().to_string());
                                        if ui
                                            .add_enabled_ui(
                                                !self.measurements.is_empty()
                                                    || !self.measure_points.is_empty(),
                                                |ui| secondary_button(ui, "Limpar"),
                                            )
                                            .inner
                                            .clicked()
                                        {
                                            self.measurements.clear();
                                            self.measure_points.clear();
                                        }
                                        divider(ui);
                                        caption(
                                            ui,
                                            "Enter conclui polígonos · F8 orto · Esc limpa.",
                                        );
                                    }
                                    Tool::ZoomWindow => {
                                        caption(
                                            ui,
                                            "Arraste ou clique em dois cantos para aproximar · Esc cancela.",
                                        );
                                    }
                                }
                            });
                        });
                },
            );

            if aided {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if matches!(tool, Tool::Wall | Tool::Room | Tool::RoomPolygon)
                        && toggle_pill(
                            ui,
                            "Modulação",
                            self.modulation_enabled,
                            "Comprimentos em múltiplos de meio bloco (bloco + junta)",
                        )
                        .clicked()
                    {
                        self.modulation_enabled = !self.modulation_enabled;
                    }
                    if matches!(
                        tool,
                        Tool::Wall
                            | Tool::RoomPolygon
                            | Tool::Measure
                            | Tool::Draw(_)
                            | Tool::Modify(_)
                    ) {
                        if toggle_pill(
                            ui,
                            "Guias",
                            self.angle_guides_enabled,
                            "Guias magnéticas de ângulo (5°/15°/30°/45°/90°) e régua graduada (F9)",
                        )
                        .clicked()
                        {
                            self.toggle_angle_guides();
                        }
                        if toggle_pill(
                            ui,
                            "Orto",
                            self.ortho_enabled,
                            "Restringe a parede à horizontal ou vertical (F8)",
                        )
                        .clicked()
                        {
                            self.toggle_ortho();
                        }
                    }
                    if self.snap_enabled {
                        let osnap_btn = toggle_pill(
                            ui,
                            "OSNAP ▾",
                            self.osnap.any_enabled(),
                            "Configurar encaixes avançados (ponta, meio, interseção, centro, perpendicular, tangente e prolongamento)",
                        );
                        egui::Popup::menu(&osnap_btn).show(|ui| self.osnap_menu(ui));
                    }
                    if toggle_pill(
                        ui,
                        "Encaixe",
                        self.snap_enabled,
                        "Encaixe magnético: grade e encaixes geométricos OSNAP (F3)",
                    )
                    .clicked()
                    {
                        self.toggle_snap();
                    }
                });
            }
        });
    }

    /// The brick or block walls are drawn with, chosen while drawing.
    fn masonry_options(&mut self, ui: &mut Ui) {
        let current = self.project.masonry.clone();
        caption(ui, "Material");
        let mut chosen = None;
        egui::ComboBox::from_id_salt("masonry_preset")
            .width(200.0)
            .selected_text(RichText::new(&current.name).size(12.0))
            .show_ui(ui, |ui| {
                for preset in crate::domain::masonry::Masonry::presets() {
                    let selected = preset.name == current.name;
                    if ui.selectable_label(selected, preset.label()).clicked() {
                        chosen = Some(preset);
                    }
                }
            });
        if let Some(preset) = chosen {
            self.set_masonry(preset);
        }
        // Wide enough for "11,5" and "100": the default plaster "1,5" was
        // already clipped at 34 px.
        let field_width = field_width_for(ui, "11,5");
        let field = |ui: &mut Ui, text: &mut String, hint: &str| {
            ui.add(
                egui::TextEdit::singleline(text)
                    .desired_width(field_width)
                    .align(egui::Align2::RIGHT_CENTER),
            )
            .on_hover_text(hint)
        };
        caption(ui, "Bloco");
        let width = field(
            ui,
            &mut self.masonry_width_text,
            "Largura do bloco (cm): a espessura bruta",
        );
        caption(ui, "×");
        let length = field(
            ui,
            &mut self.masonry_length_text,
            "Comprimento do bloco (cm): o módulo da parede",
        );
        caption(ui, "cm  Junta");
        let joint = field(ui, &mut self.masonry_joint_text, "Junta de argamassa (cm)");
        caption(ui, "Reboco");
        let plaster = field(
            ui,
            &mut self.masonry_plaster_text,
            "Reboco em cada face (cm)",
        );
        let typed = [width, length, joint, plaster]
            .iter()
            .any(|response| response.lost_focus());
        if typed {
            self.apply_masonry_fields();
        }
        caption(ui, "=");
        chip(
            ui,
            &format!("parede {:.1} cm", current.thickness() * 100.0)
                .replace(".0 ", " ")
                .replace('.', ","),
        )
        .on_hover_text(crate::i18n::tr(
            "Espessura acabada: bloco + reboco nas duas faces",
        ));
        divider(ui);
        caption(ui, "Referência");
        egui::ComboBox::from_id_salt("wall_reference")
            .width(104.0)
            .selected_text(RichText::new(self.wall_reference.label()).size(12.0))
            .show_ui(ui, |ui| {
                for reference in crate::domain::wall_reference::WallReference::ALL {
                    let selected = self.wall_reference == reference;
                    if ui.selectable_label(selected, reference.label()).clicked() {
                        self.wall_reference = reference;
                        self.message =
                            format!("Referência da parede: {} (Tab alterna).", reference.label());
                    }
                }
            })
            .response
            .on_hover_text(
                "Alinha a parede pelo eixo, pela face externa ou pela face interna (Tab alterna)",
            );
    }

    fn terrain_options(&mut self, ui: &mut Ui) {
        caption(ui, "Largura");
        let width = ui.add(
            egui::TextEdit::singleline(&mut self.terrain_width_text)
                .desired_width(64.0)
                .align(egui::Align2::RIGHT_CENTER),
        );
        caption(ui, "m");
        caption(ui, "Comprimento");
        let height = ui.add(
            egui::TextEdit::singleline(&mut self.terrain_height_text)
                .desired_width(64.0)
                .align(egui::Align2::RIGHT_CENTER),
        );
        caption(ui, "m");
        let valid = self.terrain_dimensions().is_some();
        let label = if self.project.terrain.is_some() {
            "Aplicar"
        } else {
            "Criar terreno"
        };
        let clicked = ui
            .add_enabled_ui(valid, |ui| primary_button(ui, label))
            .inner
            .clicked();
        let enter = ui.input(|input| input.key_pressed(Key::Enter));
        if valid && (clicked || ((width.lost_focus() || height.lost_focus()) && enter)) {
            self.create_terrain_from_dimensions();
        }
        if let Some((w, h)) = self.terrain_dimensions() {
            divider(ui);
            caption(ui, "Área");
            chip(ui, &format!("{:.2} m²", w * h).replace('.', ","));
        } else {
            ui.label(
                RichText::new(crate::i18n::tr("Use valores entre 0,25 e 10.000 m."))
                    .color(DANGER)
                    .size(12.0),
            );
        }
    }

    /// The selection filter as a pill with its menu.
    fn selection_filter_pill(&mut self, ui: &mut Ui) {
        let label = if self.selection_filter.is_open() {
            "Filtro ▾"
        } else {
            "Filtro ativo ▾"
        };
        let pill = toggle_pill(
            ui,
            label,
            !self.selection_filter.is_open(),
            "Tipos de elemento que a seleção por janela, por cruzamento e Ctrl+A pegam",
        );
        egui::Popup::menu(&pill).show(|ui| self.selection_filter_menu(ui));
    }

    fn selection_options(&mut self, ui: &mut Ui) {
        if self.is_multi_selection() {
            caption(ui, "Selecionados:");
            chip(ui, &self.selection_summary());
            divider(ui);
            if tip(
                secondary_button(ui, "Aproximar"),
                "Aproximar a vista de todos os selecionados",
            )
            .clicked()
                && let Some(primary) = self.selection
            {
                self.zoom_to_selection(primary);
            }
            if tip(
                danger_button(ui, "Excluir"),
                "Excluir todos os selecionados (Delete)",
            )
            .clicked()
            {
                self.delete_selection();
            }
            divider(ui);
            self.selection_filter_pill(ui);
            return;
        }
        let Some(selection) = self.selection else {
            caption(
                ui,
                "Clique para selecionar · Shift+clique soma · arraste no vazio: → janela, ← cruzamento.",
            );
            if tip(
                secondary_button(ui, "Selecionar tudo"),
                "Seleciona todos os elementos que o filtro deixa passar (Ctrl+A)",
            )
            .clicked()
            {
                self.select_all();
            }
            self.selection_filter_pill(ui);
            return;
        };
        let (label, detail) = match selection {
            Selection::Wall(id) => (
                "Parede",
                self.project
                    .walls
                    .iter()
                    .find(|wall| wall.id == id)
                    .map(|wall| format_meters(wall.length()))
                    .unwrap_or_default(),
            ),
            Selection::Room(id) => (
                "Cômodo",
                self.project
                    .rooms
                    .iter()
                    .find(|room| room.id == id)
                    .map(|room| {
                        let area = self
                            .project
                            .room_area(room)
                            .map(|area| format!(" · {area:.2} m²").replace('.', ","))
                            .unwrap_or_default();
                        format!("{}{area}", room.display_name())
                    })
                    .unwrap_or_default(),
            ),
            Selection::Terrain(_) => (
                "Terreno",
                self.project
                    .terrain
                    .as_ref()
                    .map(|terrain| {
                        format!(
                            "{} × {} · {:.2} m²",
                            format_meters(terrain.width()),
                            format_meters(terrain.height()),
                            terrain.area()
                        )
                        .replace('.', ",")
                        .replace(" m ×", " ×")
                    })
                    .unwrap_or_default(),
            ),
            Selection::Drawing(id) => {
                let shape = self.project.drawing(id).map(|drawing| &drawing.shape);
                (
                    shape.map(|shape| shape.label()).unwrap_or("Desenho"),
                    shape
                        .map(|shape| format_meters(shape.length()))
                        .unwrap_or_default(),
                )
            }
            Selection::Run(id) => {
                let run = self.project.runs.iter().find(|r| r.id == id);
                (
                    run.map_or("Trecho", |r| r.kind.label()),
                    run.map(|r| {
                        let ty = self.project.resolve_run_type(r);
                        let g = crate::domain::runs::RunGeom::of(
                            self.project.active_floor_z_m(),
                            r,
                            &ty,
                        );
                        format_meters(g.length())
                    })
                    .unwrap_or_default(),
                )
            }
            Selection::Fixture(id) => {
                let fixture = self.project.fixtures.iter().find(|f| f.id == id);
                (
                    fixture.map(|f| f.kind.label()).unwrap_or("Objeto"),
                    fixture
                        .map(|f| format!("{:.2} × {:.2} m", f.width, f.depth).replace('.', ","))
                        .unwrap_or_default(),
                )
            }
            Selection::Opening(id) => {
                let opening = self.project.openings.iter().find(|o| o.id == id);
                (
                    opening.map(|o| o.kind.label()).unwrap_or("Abertura"),
                    opening
                        .map(|o| format_meters(o.width()))
                        .unwrap_or_default(),
                )
            }
        };
        caption(ui, "Selecionado:");
        ui.label(
            RichText::new(crate::i18n::tr(label))
                .font(strong(13.0))
                .color(TEXT),
        );
        chip(ui, &detail);
        divider(ui);
        if tip(
            secondary_button(ui, "Aproximar"),
            "Aproximar a vista deste elemento",
        )
        .clicked()
        {
            self.zoom_to_selection(selection);
        }
        if tip(
            danger_button(ui, "Excluir"),
            "Excluir o elemento selecionado (Delete)",
        )
        .clicked()
        {
            self.delete_selection();
        }
    }
}
