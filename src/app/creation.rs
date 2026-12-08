//! Creating elements on the canvas: the active tool, the two-click
//! creation flow, library placements, openings and typed numeric input.

use super::{CreationState, DocDialog, FloorPlanApp, Selection, Tool, tools};
use crate::domain::{fixtures::FixtureKind, geometry::Point, model::OpeningKind};

impl FloorPlanApp {
    #[allow(dead_code)]
    pub fn creation_state(&self) -> CreationState {
        self.creation_state
    }

    pub fn draft_start(&self) -> Option<Point> {
        match self.creation_state {
            // A free-shape room continues from its last corner.
            // A modify tool measures from its base point.
            CreationState::Idle => self
                .polygon_draft
                .last()
                .or(self.draw_points.last())
                .copied()
                .or(self.modify_anchor),
            CreationState::WaitingSecondPoint { start } => Some(start),
            CreationState::Dragging { start } => Some(start),
        }
    }

    pub fn cancel_creation(&mut self) {
        self.markup_state.cancel_draft();
        self.creation_state = CreationState::Idle;
        self.wall_chain_origin = None;
        self.wall_curved_end = None;
        self.polygon_draft.clear();
        self.draw_points.clear();
        self.measure_points.clear();
        self.draft_input.clear();
        self.modify_anchor = None;
        self.modify_target = None;
        self.modify_first_pick = None;
        self.stretch_window_end = None;
        self.constraint_pick = None;
    }

    /// Ends an element drag in progress, keeping what it moved as one undo
    /// step. Whatever interrupts a drag (a tool key, Delete) goes through
    /// here, so a move is never left outside the history and unsaved.
    pub(super) fn commit_item_drag(&mut self) {
        // A selection box cut short selects nothing.
        self.box_select = None;
        let drag = self.item_drag.take();
        let vertex = self.vertex_drag.take();
        let moved = drag.is_some_and(|d| d.moved) || vertex.is_some_and(|v| v.moved);
        if let Some(initial) = self.drag_initial_project.take()
            && moved
        {
            self.record_change(initial);
            self.sync_inspector_fields();
        }
    }

    pub(super) fn set_tool(&mut self, tool: Tool) {
        self.sync_markup_context();
        if matches!(tool, Tool::Markup(_)) && !matches!(self.tool, Tool::Markup(_)) {
            self.markup_state.context_elements = self.selected();
        }
        self.commit_item_drag();
        if matches!(tool, Tool::Opening(_)) && tool != self.tool {
            self.opening_tool_width = None;
            self.opening_tool_flip_side = false;
            self.opening_tool_flip_hinge = false;
        }
        self.tool = tool;
        self.fixture_preset = None;
        self.cancel_creation();
        self.markup_state.cancel_draft();
        // Moving, copying, turning, mirroring and zoom-window keep the selection.
        if !matches!(tool, Tool::ZoomWindow)
            && !matches!(tool, Tool::Modify(kind) if kind.uses_selection())
        {
            self.clear_selection();
        }
        self.message = match tool {
            Tool::Wall => "Clique em dois pontos para desenhar uma parede.",
            Tool::Room => "Clique em dois cantos opostos e dê um nome ao cômodo.",
            Tool::RoomPolygon => {
                "Clique em cada canto do cômodo (em L, U ou livre); feche no primeiro canto ou com Enter."
            }
            Tool::Terrain => {
                "Clique em dois cantos ou digite largura e comprimento para criar o terreno."
            }
            Tool::Move => "Clique para selecionar. Arraste parede, cômodo ou terreno para mover.",
            Tool::Opening(OpeningKind::Door) => "Clique em uma parede para colocar uma porta.",
            Tool::Opening(OpeningKind::Gate) => {
                "Clique no muro ou na parede da frente para colocar o portão (de correr, 3,00 m)."
            }
            Tool::Opening(OpeningKind::Window) => "Clique em uma parede para colocar uma janela.",
            Tool::Opening(OpeningKind::SaloonDoor) => {
                "Clique em uma parede para colocar uma porta vai-e-vem."
            }
            Tool::Opening(OpeningKind::Gap) => {
                "Clique em uma parede para abrir um vão livre; ajuste a largura no painel."
            }
            Tool::Fixture(kind) if !kind.mounts_on_wall() => {
                "Clique para escolher o ponto de inserção; G gira o objeto."
            }
            Tool::Fixture(_) => {
                "Clique para posicionar. Perto de uma parede o objeto encosta nela; G gira."
            }
            Tool::Draw(kind) => kind.hint(),
            Tool::Markup(None) => "Clique em uma marcação para selecionar; arraste para mover. Abra Lista e comentários para editar.",
            Tool::Markup(Some(crate::domain::markups::MarkupKind::Freehand)) => "Arraste sobre a planta para desenhar uma marcação. Esc cancela.",
            Tool::Markup(Some(_)) => "Clique em dois pontos ou arraste para criar uma marcação. Esc cancela.",
            Tool::Modify(kind) => kind.hint(),
            Tool::Constrain(kind) => kind.hint(),
            Tool::Measure => {
                "Clique em dois pontos para medir. Encaixa em cantos, faces e batentes; nada é alterado."
            }
            Tool::ZoomWindow => {
                "Arraste ou clique em dois cantos opostos para aproximar a janela desejada (ZW). Esc cancela."
            }
        }
        .to_owned();
    }

    pub(super) fn fixture_tool_size(&self, kind: FixtureKind) -> (f64, f64) {
        self.fixture_preset
            .as_ref()
            .filter(|item| item.base_kind == Some(kind))
            .map(|item| (item.width_m, item.depth_m))
            .unwrap_or_else(|| kind.default_size())
    }

    pub(super) fn start_library_placement(&mut self, item: crate::domain::library::LibraryItem) {
        let Some(kind) = item.base_kind else {
            return;
        };
        if !crate::domain::fixtures::valid_size(kind, item.width_m, item.depth_m) {
            self.message = "O modelo da biblioteca tem dimensões inválidas.".to_owned();
            return;
        }
        self.set_tool(Tool::Fixture(kind));
        let dimensions = format!("{:.2} × {:.2} m", item.width_m, item.depth_m).replace('.', ",");
        self.message = format!(
            "{} · {dimensions}. Clique para posicionar; G gira.",
            item.name
        );
        self.fixture_preset = Some(item);
        self.active_doc_dialog = DocDialog::None;
    }

    pub(super) fn complete_creation(&mut self, start: Point, end: Point) {
        if matches!(self.tool, Tool::Terrain | Tool::Wall | Tool::Room)
            && !self.discipline.allows_architecture_edit()
        {
            self.message = self.architecture_edit_blocked_message();
            return;
        }
        match self.tool {
            Tool::Terrain => {
                let previous = self.project.clone();
                if let Some(id) = self.project.set_terrain(start, end) {
                    if !self.record_change(previous) {
                        return;
                    }
                    self.set_selection(Some(Selection::Terrain(id)));
                    if let Some(terrain) = &self.project.terrain {
                        self.terrain_width_text =
                            format!("{:.2}", terrain.width()).replace('.', ",");
                        self.terrain_height_text =
                            format!("{:.2}", terrain.height()).replace('.', ",");
                    }
                    self.fit_view_requested();
                    self.message =
                        "Terreno criado. Ajuste as medidas à direita se desejar.".to_owned();
                } else {
                    self.message = "Dimensões do terreno muito pequenas. Mínimo 0,25 m.".to_owned();
                }
            }
            Tool::Wall => {
                let effective_thickness = if self.wall_use_role_preset {
                    self.wall_role.default_thickness_m()
                } else {
                    self.project.masonry.thickness()
                };
                let (wall_start, wall_end) =
                    self.wall_reference
                        .offset_segment(start, end, effective_thickness);
                let previous = self.project.clone();
                match self
                    .project
                    .add_wall_connected_checked(wall_start, wall_end)
                {
                    Ok(wall_id) => {
                        let _ = self.project.set_wall_role(
                            wall_id,
                            self.wall_role,
                            self.wall_use_role_preset,
                        );
                        let detected_count = if self.auto_detect_rooms {
                            self.project.create_rooms_from_enclosed_walls()
                        } else {
                            0
                        };
                        if !self.record_change(previous) {
                            return;
                        }
                        self.message = if detected_count > 0 {
                            format!(
                                "Parede criada · {detected_count} cômodo(s) detectado(s) automaticamente."
                            )
                        } else if self.wall_reference
                            == crate::domain::wall_reference::WallReference::Center
                        {
                            if self.wall_chain {
                                "Parede criada (modo cadeia: clique no próximo ponto ou Esc para encerrar)."
                                    .to_owned()
                            } else {
                                "Parede criada.".to_owned()
                            }
                        } else {
                            format!(
                                "Parede criada ({}).",
                                self.wall_reference.label().to_lowercase()
                            )
                        };
                    }
                    Err(error) => {
                        self.message = error;
                    }
                }
            }
            Tool::Room => {
                if (start.x - end.x).abs() >= 0.5 && (start.y - end.y).abs() >= 0.5 {
                    let Some((min, max)) = self.wall_reference.offset_rect(
                        start,
                        end,
                        self.project.masonry.thickness(),
                    ) else {
                        self.message =
                            "Dimensões do cômodo muito pequenas para a referência escolhida."
                                .to_owned();
                        return;
                    };
                    self.pending_room = Some(vec![
                        min,
                        Point::new(max.x, min.y),
                        max,
                        Point::new(min.x, max.y),
                    ]);
                    self.room_name.clear();
                    self.room_dialog_focus = true;
                    self.message = "Digite o nome do cômodo para concluir.".to_owned();
                } else {
                    self.message = "Dimensões do cômodo muito pequenas. Mínimo 0,50 m.".to_owned();
                }
            }
            Tool::Measure => {
                self.measurements.push((start, end));
                let (dx, dy) = ((end.x - start.x).abs(), (end.y - start.y).abs());
                self.message = format!(
                    "Medida: {}{}. Meça de novo ou Esc para limpar.",
                    self.project.units.format_length(start.distance(end)),
                    if dx > 0.005 && dy > 0.005 {
                        format!(
                            " (Δx {} · Δy {})",
                            self.project.units.format_length(dx),
                            self.project.units.format_length(dy)
                        )
                    } else {
                        String::new()
                    }
                );
            }
            Tool::ZoomWindow => {
                let zoomed = self.zoom_window(start, end);
                if zoomed {
                    self.tool = Tool::Move;
                }
            }
            _ => {}
        }
    }

    /// Width used when placing a new opening of `kind` from the canvas tool.
    pub(super) fn effective_opening_tool_width(&self, kind: OpeningKind) -> f64 {
        self.opening_tool_width
            .unwrap_or_else(|| kind.default_width())
            .clamp(kind.min_width(), kind.max_width())
    }

    /// Computes a snapped opening ghost `(wall_id, Opening, valid)` on the nearest wall
    /// for `cursor`, applying center snap, standard 0.10/0.15 m *boneca* corner snap,
    /// and 0.05 m step snap along the wall axis.
    pub(super) fn preview_opening_at(
        &self,
        cursor: Point,
        kind: OpeningKind,
    ) -> Option<(u64, crate::domain::model::Opening, bool)> {
        let (wall_id, raw_t) = self.project.nearest_wall(cursor, 0.40)?;
        let wall = self.project.walls.iter().find(|w| w.id == wall_id)?;
        let len = wall.length();
        let width = self.effective_opening_tool_width(kind);
        if len < 0.25 {
            return None;
        }
        let half_w = width * 0.5;
        let end_margin = 0.08;
        let min_center = half_w + end_margin;
        let max_center = len - half_w - end_margin;
        let mut center_d = raw_t * len;
        let fits_len = max_center >= min_center - 1e-4;
        if fits_len {
            center_d = center_d.clamp(min_center, max_center);
            if self.snap_enabled {
                let mid = len * 0.5;
                if (center_d - mid).abs() <= 0.10 {
                    center_d = mid;
                } else if (center_d - (0.10 + half_w)).abs() <= 0.04 {
                    center_d = 0.10 + half_w;
                } else if (center_d - (0.15 + half_w)).abs() <= 0.04 {
                    center_d = 0.15 + half_w;
                } else if ((len - center_d) - (0.10 + half_w)).abs() <= 0.04 {
                    center_d = len - (0.10 + half_w);
                } else if ((len - center_d) - (0.15 + half_w)).abs() <= 0.04 {
                    center_d = len - (0.15 + half_w);
                } else {
                    let left_jamb = ((center_d - half_w) / 0.05).round() * 0.05;
                    center_d = (left_jamb + half_w).clamp(min_center, max_center);
                }
            }
        }
        let t = (center_d / len).clamp(0.0, 1.0);
        let dir = wall.end.minus(wall.start);
        let cross = dir.x * (cursor.y - wall.start.y) - dir.y * (cursor.x - wall.start.x);
        let cursor_flip = cross < 0.0;
        let flip_side = if kind.is_door() {
            cursor_flip ^ self.opening_tool_flip_side
        } else {
            self.opening_tool_flip_side
        };
        let mut valid = fits_len;
        if valid {
            for other in &self.project.openings {
                if other.wall_id == wall_id {
                    let dist_along = (other.t - t).abs() * len;
                    let min_dist = (width + other.width()) * 0.5 + 0.10;
                    if dist_along + 1e-4 < min_dist {
                        valid = false;
                        break;
                    }
                }
            }
        }
        let door_type = if matches!(kind, OpeningKind::Door | OpeningKind::Gate)
            && self.opening_tool_door_type != crate::domain::openings::DoorType::Swing
        {
            Some(self.opening_tool_door_type)
        } else {
            None
        };
        let window_type = if kind == OpeningKind::Window
            && self.opening_tool_window_type != crate::domain::openings::WindowType::Sliding
        {
            Some(self.opening_tool_window_type)
        } else {
            None
        };
        let ghost = crate::domain::model::Opening {
            id: 0,
            wall_id,
            kind,
            t,
            width: Some(width),
            flip_side,
            flip_hinge: self.opening_tool_flip_hinge,
            height: None,
            sill: None,
            door_type,
            window_type,
            window_open_graphic: false,
        };
        Some((wall_id, ghost, valid))
    }

    pub(super) fn add_opening_at(&mut self, point: Point, kind: OpeningKind) {
        if !self.discipline.allows_architecture_edit() {
            self.message = self.architecture_edit_blocked_message();
            return;
        }
        if let Some((wall_id, ghost, _)) = self.preview_opening_at(point, kind) {
            let previous = self.project.clone();
            if let Some(id) =
                self.project
                    .add_opening_sized(wall_id, kind, ghost.t, Some(ghost.width()))
            {
                if let Some(op) = self.project.openings.iter_mut().find(|o| o.id == id) {
                    op.flip_side = ghost.flip_side;
                    op.flip_hinge = ghost.flip_hinge;
                    op.door_type = ghost.door_type;
                    op.window_type = ghost.window_type;
                }
                if !self.record_change(previous) {
                    return;
                }
                self.message = if kind.is_door() {
                    format!(
                        "{} adicionada ({}). Espaço/I inverte lado; Shift+I, dobradiça.",
                        kind.label(),
                        crate::domain::geometry::format_meters(ghost.width())
                    )
                } else {
                    format!(
                        "{} adicionada ({}).",
                        kind.label(),
                        crate::domain::geometry::format_meters(ghost.width())
                    )
                };
            } else {
                self.message = "Sem espaço suficiente nesta parede.".to_owned();
            }
        } else {
            self.message = "Clique ou solte o elemento sobre uma parede.".to_owned();
        }
    }

    pub(crate) fn supports_numeric_input(&self) -> bool {
        matches!(
            self.tool,
            Tool::Wall
                | Tool::Room
                | Tool::RoomPolygon
                | Tool::Terrain
                | Tool::Measure
                | Tool::Draw(_)
                | Tool::Modify(
                    tools::ModifyKind::Move
                        | tools::ModifyKind::Copy
                        | tools::ModifyKind::Rotate
                        | tools::ModifyKind::Mirror
                        | tools::ModifyKind::Offset
                        | tools::ModifyKind::Fillet
                        | tools::ModifyKind::Chamfer
                        | tools::ModifyKind::Stretch
                )
        )
    }

    pub(crate) fn apply_canvas_point(&mut self, point: Point) {
        if matches!(
            self.tool,
            Tool::Wall | Tool::Room | Tool::Terrain | Tool::RoomPolygon | Tool::Draw(_)
        ) && !self.discipline.allows_architecture_edit()
        {
            self.creation_state = CreationState::Idle;
            self.message = self.architecture_edit_blocked_message();
            return;
        }
        match self.tool {
            Tool::Wall => match self.creation_state {
                CreationState::Idle => {
                    self.creation_state = CreationState::WaitingSecondPoint { start: point };
                    self.wall_chain_origin = Some(point);
                    self.wall_curved_end = None;
                    self.message = if self.wall_curved {
                        "Clique no ponto final da parede curva (3º clique define o arco)."
                            .to_owned()
                    } else {
                        "Clique no segundo ponto ou digite a medida (ex.: 3,47 · 3,5<45) e Enter."
                            .to_owned()
                    };
                }
                CreationState::WaitingSecondPoint { start } | CreationState::Dragging { start } => {
                    if self.wall_curved {
                        if let Some(end) = self.wall_curved_end.take() {
                            let effective_thickness = if self.wall_use_role_preset {
                                self.wall_role.default_thickness_m()
                            } else {
                                self.project.masonry.thickness()
                            };
                            let (wall_start, wall_end) =
                                self.wall_reference
                                    .offset_segment(start, end, effective_thickness);
                            let sagitta = crate::domain::wall_shapes::sagitta_from_three_points(
                                wall_start, wall_end, point,
                            );
                            let previous = self.project.clone();
                            match self
                                .project
                                .add_wall_connected_checked(wall_start, wall_end)
                            {
                                Ok(wall_id) => {
                                    let _ = self.project.set_wall_role(
                                        wall_id,
                                        self.wall_role,
                                        self.wall_use_role_preset,
                                    );
                                    if sagitta.abs() > 1e-4 {
                                        let _ = self.project.set_wall_arc(wall_id, sagitta);
                                    }
                                    if self.record_change(previous) {
                                        let closed_loop =
                                            self.wall_chain_origin.is_some_and(|origin| {
                                                end.near(
                                                    origin,
                                                    crate::domain::geometry::JOIN_TOLERANCE,
                                                ) && !start.near(
                                                    origin,
                                                    crate::domain::geometry::JOIN_TOLERANCE,
                                                )
                                            });
                                        if self.wall_chain && !closed_loop {
                                            self.creation_state =
                                                CreationState::WaitingSecondPoint { start: end };
                                            self.message =
                                                "Parede curva criada (modo cadeia: clique no próximo fim)."
                                                    .to_owned();
                                        } else {
                                            self.creation_state = CreationState::Idle;
                                            self.wall_chain_origin = None;
                                            self.message = "Parede curva criada.".to_owned();
                                        }
                                    }
                                }
                                Err(error) => {
                                    self.creation_state = CreationState::Idle;
                                    self.message = error;
                                }
                            }
                        } else if start.distance(point) >= 0.25 {
                            self.wall_curved_end = Some(point);
                            self.creation_state = CreationState::WaitingSecondPoint { start };
                            self.message =
                                "Clique no 3º ponto para definir a curvatura do arco. Esc cancela."
                                    .to_owned();
                        } else {
                            self.message = "A parede precisa ter pelo menos 0,25 m.".to_owned();
                        }
                        return;
                    }
                    let prev_walls = self.project.walls.len();
                    self.complete_creation(start, point);
                    let closed_loop = self.wall_chain_origin.is_some_and(|origin| {
                        point.near(origin, crate::domain::geometry::JOIN_TOLERANCE)
                            && !start.near(origin, crate::domain::geometry::JOIN_TOLERANCE)
                    });
                    if self.wall_chain && self.project.walls.len() > prev_walls && !closed_loop {
                        self.creation_state = CreationState::WaitingSecondPoint { start: point };
                    } else {
                        self.creation_state = CreationState::Idle;
                        self.wall_chain_origin = None;
                        if closed_loop {
                            self.message =
                                "Contorno de paredes fechado. Use Detectar cômodos ou clique para iniciar nova parede."
                                    .to_owned();
                        }
                    }
                }
            },
            Tool::Room | Tool::Terrain | Tool::ZoomWindow => match self.creation_state {
                CreationState::Idle => {
                    self.creation_state = CreationState::WaitingSecondPoint { start: point };
                    self.message = if self.tool == Tool::ZoomWindow {
                        "Clique no canto oposto da janela de zoom. Esc cancela.".to_owned()
                    } else {
                        "Clique no segundo ponto ou digite a medida (ex.: 3,47 · 3,5<45 · 3x4) e Enter."
                                .to_owned()
                    };
                }
                CreationState::WaitingSecondPoint { start } | CreationState::Dragging { start } => {
                    self.complete_creation(start, point);
                    self.creation_state = CreationState::Idle;
                }
            },
            Tool::Measure => self.add_measure_point(point),
            Tool::RoomPolygon => self.add_polygon_point(point),
            Tool::Draw(kind) => self.add_draw_point(kind, point),
            Tool::Modify(kind) => self.modify_click(kind, point),
            _ => {}
        }
    }

    pub(super) fn commit_numeric_input(&mut self) {
        let raw = self.draft_input.trim().to_owned();
        // An angle to turn by, or the offset distance.
        if self.commit_modify_input(&raw) {
            return;
        }
        let Some(spec) =
            tools::numeric_input::parse_numeric_input_with_unit(&raw, self.project.units.length)
        else {
            self.message = format!(
                "Entrada \"{raw}\" inválida. Use ex.: 3,47 · 150cm · 3,5<45 · 3,5x4,0 · @2;1"
            );
            return;
        };
        let start = self.draft_start();
        let aim = self.draft_aim.or(self.cursor_world);
        let Some(point) = spec.resolve_in_ucs(&self.project.units, start, aim) else {
            self.message =
                "Defina o primeiro ponto (ou digite coordenadas X;Y) antes da distância ou ângulo."
                    .to_owned();
            return;
        };
        self.draft_input.clear();
        self.apply_canvas_point(point);
    }

    /// Handles a click in `Tool::Measure` across Distance, Perimeter, Angle,
    /// Area, and 3D Volume modes.
    pub(super) fn add_measure_point(&mut self, point: Point) {
        use super::MeasureMode;
        match self.measure_mode {
            MeasureMode::Distance => match self.creation_state {
                CreationState::Idle => {
                    self.creation_state = CreationState::WaitingSecondPoint { start: point };
                    self.message = "Clique no segundo ponto para medir a distância.".to_owned();
                }
                CreationState::WaitingSecondPoint { start } | CreationState::Dragging { start } => {
                    self.complete_creation(start, point);
                    self.creation_state = CreationState::Idle;
                }
            },
            MeasureMode::Angle => {
                self.measure_points.push(point);
                match self.measure_points.len() {
                    1 => {
                        self.message =
                            "Vértice marcado. Clique no primeiro lado do ângulo.".to_owned();
                    }
                    2 => {
                        self.message = "Primeiro lado marcado. Clique no segundo lado.".to_owned();
                    }
                    _ => {
                        let pts = std::mem::take(&mut self.measure_points);
                        let v1 = pts[1].minus(pts[0]).normalized();
                        let v2 = pts[2].minus(pts[0]).normalized();
                        if let (Some(a), Some(b)) = (v1, v2) {
                            let deg = a.dot(b).clamp(-1.0, 1.0).acos().to_degrees();
                            self.message = format!(
                                "Ângulo medido: {:.2}° (complementar: {:.2}°).",
                                deg,
                                (180.0 - deg).max(0.0)
                            )
                            .replace('.', ",");
                        } else {
                            self.message = "Os pontos do ângulo precisam ser distintos.".to_owned();
                        }
                    }
                }
            }
            MeasureMode::Perimeter | MeasureMode::Area | MeasureMode::Volume => {
                let closes = matches!(self.measure_mode, MeasureMode::Area | MeasureMode::Volume)
                    && self.measure_points.len() >= 3
                    && self
                        .measure_points
                        .first()
                        .is_some_and(|first| first.near(point, self.screen_metres(10.0).max(0.05)));
                if closes {
                    self.finish_measure_draft();
                    return;
                }
                self.measure_points.push(point);
                self.message = format!(
                    "{} ponto(s). Clique no próximo ponto ou Enter/duplo clique para concluir.",
                    self.measure_points.len()
                );
            }
        }
    }

    pub(super) fn finish_measure_draft(&mut self) {
        use super::MeasureMode;
        let pts = std::mem::take(&mut self.measure_points);
        match self.measure_mode {
            MeasureMode::Perimeter => {
                if pts.len() < 2 {
                    self.message =
                        "Clique em pelo menos 2 pontos para medir o perímetro.".to_owned();
                    return;
                }
                let total: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
                self.message = format!(
                    "Perímetro medido ({} trechos): {}.",
                    pts.len() - 1,
                    self.project.units.format_length(total)
                );
            }
            MeasureMode::Area => {
                if pts.len() < 3 {
                    self.message = "Clique em pelo menos 3 cantos para medir a área.".to_owned();
                    return;
                }
                let area = crate::domain::geometry::polygon_area(&pts);
                let perim = crate::domain::geometry::polygon_perimeter(&pts);
                self.message = format!(
                    "Área medida: {} (perímetro: {}).",
                    self.project.units.format_area(area),
                    self.project.units.format_length(perim)
                );
            }
            MeasureMode::Volume => {
                if pts.len() < 3 {
                    self.message =
                        "Clique em pelo menos 3 cantos da base para medir o volume 3D.".to_owned();
                    return;
                }
                let area = crate::domain::geometry::polygon_area(&pts);
                let height = self.project.wall_height;
                let vol_m3 = area * height;
                let vol_str = if self.project.units.length.uses_imperial() {
                    format!("{:.2} ft³", vol_m3 * 35.314_666_7)
                } else {
                    format!("{:.2} m³", vol_m3).replace('.', ",")
                };
                self.message = format!(
                    "Volume 3D estimado: {vol_str} (base {} × pé-direito {}).",
                    self.project.units.format_area(area),
                    self.project.units.format_length(height)
                );
            }
            MeasureMode::Distance | MeasureMode::Angle => {}
        }
    }

    pub(super) fn undo_measure_point(&mut self) {
        if self.measure_points.pop().is_some() {
            self.message = format!(
                "Último ponto de medição desfeito; restam {}.",
                self.measure_points.len()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::MeasureMode;
    use eframe::egui;

    #[test]
    fn measure_modes_compute_angle_perimeter_area_and_volume() {
        let context = egui::Context::default();
        let mut app = FloorPlanApp::new(&context);
        app.set_tool(Tool::Measure);

        app.measure_mode = MeasureMode::Angle;
        app.add_measure_point(Point::ORIGIN);
        app.add_measure_point(Point::new(3.0, 0.0));
        app.add_measure_point(Point::new(0.0, 3.0));
        assert!(app.message.contains("90,00°"), "{}", app.message);

        app.measure_mode = MeasureMode::Area;
        for pt in [
            Point::new(0.0, 0.0),
            Point::new(4.0, 0.0),
            Point::new(4.0, 3.0),
            Point::new(0.0, 3.0),
        ] {
            app.add_measure_point(pt);
        }
        app.finish_measure_draft();
        assert!(app.message.contains("12,00 m²"), "{}", app.message);

        app.measure_mode = MeasureMode::Volume;
        app.project.wall_height = 3.0;
        for pt in [
            Point::new(0.0, 0.0),
            Point::new(2.0, 0.0),
            Point::new(2.0, 2.0),
            Point::new(0.0, 2.0),
        ] {
            app.add_measure_point(pt);
        }
        app.finish_measure_draft();
        assert!(app.message.contains("12,00 m³"), "{}", app.message);
    }
}
