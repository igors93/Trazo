//! Starting the editor and keeping its background services running:
//! the constructor, the update check, the MCP server, recovery drafts,
//! interface settings, the window title and background analysis.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Instant;

use eframe::egui;

use super::{
    CreationState, DocDialog, FloorPlanApp, McpStatus, RibbonTab, Tool, ai_activity, key_sequences,
    markups, mcp_tools, pacing, plan_sync, selection, tabs, theme, ui,
};
use crate::{
    domain::{fixtures::FixtureKind, history::History, model::Project},
    io::{
        recovery,
        settings::{self, Settings},
    },
    mcp::{self, server::ToolCall},
};

/// Combines the active-tab crash draft (if any) with background-tab drafts so
/// unsaved background tabs are still offered for recovery even when the active
/// tab was clean at crash time, without duplicating the promoted first tab.
pub(super) fn split_recovery_drafts(
    main: Option<Project>,
    mut tabs: Vec<Project>,
) -> (Option<Project>, Vec<Project>) {
    match main {
        Some(primary) => (Some(primary), tabs),
        None if !tabs.is_empty() => {
            let first = tabs.remove(0);
            (Some(first), tabs)
        }
        None => (None, Vec::new()),
    }
}

/// A plugin command running off the interface thread (review 8.1).
pub(super) struct PluginRun {
    pub(super) plugin_id: String,
    /// The project it was started on: its changes go nowhere else.
    project_id: crate::app::tabs::ProjectId,
    started: Instant,
    control: trazo_plugins::RunControl,
    outcome: mpsc::Receiver<Result<trazo_plugins::PluginResponse, String>>,
}

impl FloorPlanApp {
    pub fn new(context: &egui::Context) -> Self {
        Self::new_with_file(context, None)
    }

    pub fn new_with_file(context: &egui::Context, initial_file: Option<PathBuf>) -> Self {
        theme::apply(context);
        let (recovered, recovered_tabs) = if cfg!(test) || initial_file.is_some() {
            (None, Vec::new())
        } else {
            split_recovery_drafts(recovery::load(), recovery::load_tabs())
        };
        let show_start_page = !cfg!(test) && initial_file.is_none();
        let (initial_project, pending_recovery, pending_recovery_tabs, immediate_tabs, restored) =
            if show_start_page {
                (
                    Project::default(),
                    recovered,
                    recovered_tabs,
                    Vec::new(),
                    false,
                )
            } else {
                let has = recovered.is_some();
                (
                    recovered.unwrap_or_default(),
                    None,
                    Vec::new(),
                    recovered_tabs,
                    has,
                )
            };
        let user_templates = if cfg!(test) {
            crate::io::templates::UserTemplates::default()
        } else {
            crate::io::templates::UserTemplates::load()
        };
        let recent_files = if cfg!(test) {
            crate::io::templates::RecentFiles::default()
        } else {
            crate::io::templates::RecentFiles::load()
        };
        // Tests start from the defaults but keep the language their thread
        // already shows (the source), so the app and its saved preferences
        // agree from the first frame.
        let preferences = if cfg!(test) {
            Settings {
                language: crate::i18n::language(),
                ..Settings::default()
            }
        } else {
            settings::load()
        };
        let language = preferences.language;
        crate::i18n::set_language(language);
        let tunnel_token = mcp::server::TunnelToken::new();
        let mcp_events = mcp::events::EventHub::new();
        let (mcp_calls, mcp_status) = if cfg!(test) {
            (None, McpStatus::Off)
        } else {
            Self::start_mcp(context, tunnel_token.clone(), mcp_events.clone())
        };
        let mut app = Self {
            project: initial_project,
            history: History::new(),
            file_path: None,
            dirty: restored,
            recovery_pending: false,
            pending_action: None,
            tool: Tool::Move,
            markup_state: markups::MarkupUiState::default(),
            creation_state: CreationState::Idle,
            selection: None,
            selection_extra: Vec::new(),
            selection_origin: selection::SelectionOrigin::default(),
            selection_filter: preferences.selection_filter,
            box_select: None,
            item_drag: None,
            vertex_drag: None,
            drag_initial_project: None,
            pending_room: None,
            polygon_draft: Vec::new(),
            draw_points: Vec::new(),
            polygon_sides: 6,
            arc_mode: super::tools::ArcMode::default(),
            circle_mode: super::tools::CircleMode::default(),
            draft_input: String::new(),
            draft_aim: None,
            drawing_radius_text: String::new(),
            room_name: String::new(),
            room_dialog_focus: false,
            opening_drag: None,
            scale: 60.0,
            pan: egui::Vec2::ZERO,
            last_canvas_center: None,
            fit_pending: restored,
            snap_enabled: preferences.snap_enabled,
            osnap: preferences.osnap,
            wall_reference: preferences.wall_reference,
            wall_role: crate::domain::wall_layers::WallRole::default(),
            wall_use_role_preset: false,
            wall_curved: false,
            wall_curved_end: None,
            wall_chain: true,
            auto_detect_rooms: false,
            wall_chain_origin: None,
            opening_tool_width: None,
            opening_tool_door_type: crate::domain::openings::DoorType::Swing,
            opening_tool_window_type: crate::domain::openings::WindowType::Sliding,
            opening_tool_flip_side: false,
            opening_tool_flip_hinge: false,
            terrain_width_text: "5,00".to_owned(),
            terrain_height_text: "10,00".to_owned(),
            wall_length_text: String::new(),
            room_name_text: String::new(),
            room_width_text: String::new(),
            room_height_text: String::new(),
            opening_width_text: String::new(),
            opening_offset_text: String::new(),
            message: if restored {
                "Rascunho recuperado. Salve o projeto para mantê-lo.".to_owned()
            } else {
                "Selecione uma ferramenta ou clique em um elemento para começar.".to_owned()
            },
            ribbon_tab: RibbonTab::Architecture,
            ribbon_collapsed: preferences.ribbon_collapsed,
            show_grid: preferences.show_grid,
            ortho_enabled: preferences.ortho_enabled,
            angle_guides_enabled: preferences.angle_guides,
            dimension_edit: None,
            temp_dimension_edit: None,
            thin_lines: false,
            graphics_draft: Default::default(),
            temporary_view: Default::default(),
            reveal_hidden: false,
            views_draft: Default::default(),
            phasing_draft: Default::default(),
            parameters_draft: Default::default(),
            schedules_draft: Default::default(),
            publish_task: None,
            publish_draft: Default::default(),
            keymap: crate::io::keymap::load(&key_sequences::DEFAULT_KEYMAP),
            key_sequence: None,
            deferred_key: None,
            editing_group: None,
            show_minimap: preferences.show_minimap,
            show_rulers: preferences.show_rulers,
            autosave_interval_secs: preferences.autosave_interval_secs,
            last_recovery_save: None,
            language,
            ui_scale: (f32::from(preferences.ui_scale_percent) / 100.0).clamp(0.8, 1.6),
            properties_floating: preferences.properties_floating,
            palette_recent: Vec::new(),
            show_browser: preferences.show_browser,
            show_properties: preferences.show_properties,
            show_help: false,
            show_report_dialog: false,
            report_summary: String::new(),
            report_include_log: true,
            show_updates_dialog: false,
            check_updates_on_start: preferences.check_updates,
            light_mode: preferences
                .light_mode
                .unwrap_or_else(|| !cfg!(test) && crate::io::memory::is_modest_computer()),
            light_mode_chosen: preferences.light_mode,
            update_status: crate::io::updates::UpdateStatus::Idle,
            update_receiver: None,
            active_doc_dialog: DocDialog::None,
            print_state: ui::PrintDialogState::default(),
            underlay_state: ui::UnderlayUiState::default(),
            xref_manager: crate::io::xref::XrefManager::default(),
            compare_state: ui::CompareUiState::default(),
            background: crate::domain::background::BackgroundAnalyzer::new(),
            background_wake_ready: false,
            new_layer_name: String::new(),
            layer_group_filter: crate::domain::layers::LayerGroup::default(),
            new_note_text: String::new(),
            new_revision_text: String::new(),
            release_reviewer: String::new(),
            release_registration: String::new(),
            release_date: String::new(),
            library_search: String::new(),
            library_category_filter: None,
            new_library_name: String::new(),
            new_library_width: 1.20,
            new_library_depth: 0.60,
            new_library_base: Some(FixtureKind::Counter),
            personal_library: crate::io::personal_library::load(),
            library_tab: 0,
            save_item_to_personal: true,
            new_block_name: String::new(),
            new_block_category: "Blocos".to_owned(),
            new_block_attr_key: "CODIGO".to_owned(),
            new_block_attr_default: String::new(),
            new_block_attrs: vec![crate::domain::blocks::BlockAttribute::new(
                "CODIGO", "Código", "BL-01",
            )],
            save_block_to_personal: true,
            block_insert_overrides: Vec::new(),
            block_insert_target: None,
            show_ergonomics: false,
            discipline: Default::default(),
            ergonomics_min_passage: 0.70,
            show_code_badges: true,
            municipal_code_draft: None,
            browser_filter: String::new(),
            browser_hover: None,
            cursor_world: None,
            zoom_target: None,
            window_title: String::new(),
            saved_settings: preferences,
            mcp_actions: 0,
            mcp_calls,
            mcp_status,
            mcp_mode: crate::mcp::McpAccessMode::ReadWrite,
            show_mcp_dialog: false,
            show_assistant_dock: false,
            assistant: super::assistant::AssistantState::default(),
            collab: crate::collab::CollabSession::default(),
            plugins: {
                let mut reg = trazo_plugins::PluginRegistry::new();
                reg.discover_in_dir(std::path::Path::new("plugins"));
                reg
            },
            pending_plugin_prompt: None,
            plugin_run: None,
            pending_city_georeference: None,
            mcp_feedback: None,
            tunnel: None,
            tunnel_token,
            fixture_turns: 0,
            fixture_preset: None,
            fixture_width_text: String::new(),
            fixture_depth_text: String::new(),
            fixture_load_text: String::new(),
            measurements: Vec::new(),
            measure_mode: super::MeasureMode::default(),
            measure_points: Vec::new(),
            modulation_enabled: preferences.modulation,
            show_dimensions: preferences.dimensions,
            masonry_width_text: String::new(),
            masonry_length_text: String::new(),
            masonry_joint_text: String::new(),
            masonry_plaster_text: String::new(),
            wall_height_text: String::new(),
            opening_height_text: String::new(),
            opening_sill_text: String::new(),
            clipboard: None,
            system_clipboard_note: None,
            paste_count: 0,
            context_point: None,
            modify_anchor: None,
            modify_target: None,
            modify_first_pick: None,
            stretch_window_end: None,
            modify_keep: false,
            offset_distance_text: "0,15".to_owned(),
            fillet_radius_text: "0,50".to_owned(),
            chamfer_dist1_text: "0,50".to_owned(),
            chamfer_dist2_text: "0,50".to_owned(),
            split_parts: 1,
            repeat_form: None,
            editing_block_instance: None,
            group_name_text: String::new(),
            edit_notice: None,
            ai_activity: ai_activity::AiActivity::default(),
            frame_pacer: pacing::FramePacer::default(),
            follow_ai: preferences.follow_ai,
            last_canvas_rect: None,
            batch_depth: 0,
            mcp_events,
            plan_log: plan_sync::PlanLog::default(),
            mcp_running: None,
            mcp_simulating: false,
            prepared_edits: mcp_tools::PreparedEdits::default(),
            idempotency: mcp_tools::IdempotencyLog::default(),
            constraint_pick: None,
            constraint_texts: std::collections::HashMap::new(),
            tabs: vec![None],
            active_tab: 0,
            active_tab_id: 1,
            active_tab_title: None,
            tab_rename: None,
            active_tab_floor_id: None,
            active_hidden_layers: Vec::new(),
            active_project_id: 1,
            projects: std::collections::HashMap::new(),
            close_discarded_projects: std::collections::HashSet::new(),
            next_project_id: 2,
            next_tab_id: 2,
            active_pane: tabs::TabPane::Left,
            split_tab: None,
            split_ratio: 0.5,
            sync_report: crate::domain::dependencies::DependencySyncReport::default(),
            show_start_page,
            pending_recovery,
            pending_recovery_tabs,
            user_templates,
            recent_files,
            thumbnail_cache: std::collections::HashMap::new(),
            show_command_palette: false,
            command_palette_query: String::new(),
            command_palette_selected: 0,
            wgpu_render_state: None,
            retained_canvas: super::canvas::retained::RetainedPlanCache::default(),
            section_view: super::section_worker::SectionViewState::default(),
            view3d: super::view3d::View3DState::default(),
        };
        if restored {
            app.restore_tab_projects(immediate_tabs);
        }
        app.sync_masonry_fields();
        // Light mode lowers the undo memory of every project (#164).
        if app.light_mode {
            app.apply_light_mode();
        }
        if let Some(path) = initial_file {
            app.open_file(&path);
        }
        if !cfg!(test) && app.check_updates_on_start {
            app.start_update_check(context);
        }
        app
    }

    /// Connects eframe's `wgpu` device/queue to the retained 2D GPU canvas (T-31)
    /// and future native 3D renderer (T-33).
    pub fn attach_wgpu(
        &mut self,
        render_state: eframe::egui_wgpu::RenderState,
        context: &egui::Context,
    ) {
        self.retained_canvas.attach_wgpu(&render_state, context);
        self.view3d.attach_wgpu(&render_state);
        self.wgpu_render_state = Some(render_state);
    }

    pub(crate) fn start_update_check(&mut self, context: &egui::Context) {
        let waker = context.clone();
        self.update_status = crate::io::updates::UpdateStatus::Checking;
        self.update_receiver = Some(crate::io::updates::spawn_check(
            crate::io::crash_log::app_version(),
            move || waker.request_repaint(),
        ));
    }

    pub(super) fn poll_update_check(&mut self) {
        let Some(receiver) = &self.update_receiver else {
            return;
        };
        let status = match receiver.try_recv() {
            Ok(status) => status,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => crate::io::updates::UpdateStatus::Failed(
                "A verificação de atualizações foi interrompida.".to_owned(),
            ),
        };
        if let crate::io::updates::UpdateStatus::Available(ref release) = status {
            self.message = format!(
                "Nova versão disponível: Trazo {} (Ajuda → Verificar atualizações).",
                release.tag
            );
        }
        self.update_status = status;
        self.update_receiver = None;
    }

    /// Starts the MCP server. A busy port (another Trazo window, say) only
    /// leaves MCP off; the editor works as usual.
    pub(super) fn start_mcp(
        context: &egui::Context,
        tunnel_token: mcp::server::TunnelToken,
        events: mcp::events::EventHub,
    ) -> (Option<mpsc::Receiver<ToolCall>>, McpStatus) {
        let (sender, receiver) = mpsc::channel();
        let waker = context.clone();
        // Each window has its own port (7799, 7800, ...), so an assistant can
        // work on several projects at once.
        let port = crate::io::instance::mcp_port(mcp::port());
        match mcp::server::start_with_token(port, sender, tunnel_token, events, move || {
            waker.request_repaint()
        }) {
            Ok(port) => (Some(receiver), McpStatus::Listening(port)),
            Err(error) => (None, McpStatus::Failed(error)),
        }
    }

    /// Opens another Trazo window for a second project.
    pub(super) fn open_new_window(&mut self) {
        self.message = match crate::io::instance::open_new_window() {
            Ok(()) => {
                "Nova janela aberta: cada janela edita um projeto, com servidor de IA próprio."
                    .to_owned()
            }
            Err(error) => error,
        };
    }

    /// Runs the tool calls the MCP server has queued, answering each.
    pub(super) fn process_mcp_calls(&mut self) {
        let Some(calls) = &self.mcp_calls else {
            return;
        };
        let pending: Vec<ToolCall> = calls.try_iter().collect();
        for call in pending {
            if Instant::now() > call.deadline {
                // The client gave up waiting; running it now would surprise it.
                continue;
            }
            let result = self.run_mcp_tool(&call.name, &call.arguments).to_result();
            let _ = call.reply.send(result);
        }
    }

    /// Drains incoming peer-to-peer LAN collaboration operations (Phase 6.4).
    pub(super) fn process_collab_events(&mut self, ctx: &egui::Context) {
        if !self.collab.is_active() {
            return;
        }
        let events = self.collab.poll_incoming(&self.project);
        for ev in events {
            match ev {
                crate::collab::CollabEvent::PeerJoined(peer) => {
                    self.message = format!("Colaborador conectado na LAN: {}.", peer.name);
                }
                crate::collab::CollabEvent::PeerLeft { name } => {
                    self.message = format!("Colaborador desconectado: {name}.");
                }
                crate::collab::CollabEvent::CursorUpdated => {}
                crate::collab::CollabEvent::LockChanged {
                    element_guid,
                    owner,
                } => {
                    self.message = match owner {
                        Some(who) => format!("Elemento {element_guid} bloqueado por {who}."),
                        None => format!("Bloqueio liberado em {element_guid}."),
                    };
                }
                crate::collab::CollabEvent::ProjectUpdated {
                    author,
                    summary,
                    project,
                } => {
                    let previous = self.project.clone();
                    self.project = *project;
                    self.note_plan_change(&previous, false);
                    self.mark_edited_outside_history();
                    self.message = format!("Sincronizado de {author}: {summary}");
                }
                crate::collab::CollabEvent::ConflictDetected(conflict) => {
                    self.message = format!(
                        "Conflito P2P em {}: {}",
                        conflict.element_guid, conflict.resolution
                    );
                }
                crate::collab::CollabEvent::Disconnected { reason } => {
                    self.message = reason;
                }
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(120));
    }

    /// Runs a plugin command or prompts the user to approve its requested
    /// read/write capabilities first (`ROADMAP T-51 / T-52`, Phase 6.7).
    pub(super) fn request_plugin_command(&mut self, plugin_id: &str, command_id: &str) {
        match self.plugins.permission_state(plugin_id) {
            trazo_plugins::PermissionState::PromptRequired => {
                self.pending_plugin_prompt = Some((plugin_id.to_owned(), command_id.to_owned()));
            }
            trazo_plugins::PermissionState::Denied => {
                self.message =
                    format!("Plugin '{plugin_id}' bloqueado (permissões recusadas nesta sessão).");
            }
            trazo_plugins::PermissionState::Approved => {
                self.execute_approved_plugin(plugin_id, command_id);
            }
        }
    }

    /// Starts an already-approved plugin command on a thread of its own
    /// (review 8.1): the window keeps working, and the person can cancel it
    /// while [`Self::poll_plugin_run`] waits for its answer.
    pub(super) fn execute_approved_plugin(&mut self, plugin_id: &str, command_id: &str) {
        if let Some(run) = &self.plugin_run {
            self.message = format!(
                "Aguarde: o plugin '{}' ainda está em execução.",
                run.plugin_id
            );
            return;
        }
        let summary = self.plan_summary();
        let wasm_args = [
            self.project.rooms.len() as i32,
            self.project.walls.len() as i32,
        ];
        let registry = self.plugins.clone();
        let control = trazo_plugins::RunControl::default();
        let worker_control = control.clone();
        let (tx, rx) = mpsc::channel();
        let (worker_plugin, worker_command) = (plugin_id.to_owned(), command_id.to_owned());
        let spawned = std::thread::Builder::new()
            .name("trazo-plugin".to_owned())
            .spawn(move || {
                let outcome = registry.execute_command(
                    &worker_plugin,
                    &worker_command,
                    summary,
                    &wasm_args,
                    &worker_control,
                );
                let _ = tx.send(outcome);
            });
        if let Err(error) = spawned {
            self.message = format!("Não foi possível iniciar o plugin '{plugin_id}': {error}");
            return;
        }
        self.plugin_run = Some(PluginRun {
            plugin_id: plugin_id.to_owned(),
            project_id: self.active_project_id(),
            started: Instant::now(),
            control,
            outcome: rx,
        });
        self.message = format!("Plugin '{plugin_id}' em execução…");
    }

    /// Takes the answer of the running plugin when it has come, and applies
    /// the changes it asks for to the project it was started on. While it
    /// runs, a small window shows it and lets the person cancel it.
    pub(super) fn poll_plugin_run(&mut self, ctx: &egui::Context) {
        let Some(run) = &self.plugin_run else {
            return;
        };
        let outcome = match run.outcome.try_recv() {
            Ok(outcome) => outcome,
            Err(mpsc::TryRecvError::Empty) => {
                let mut cancel = false;
                egui::Window::new("Plugin em execução")
                    .id(egui::Id::unique("trazo_plugin_running"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::RIGHT_BOTTOM, [-12.0, -36.0])
                    .show(ctx, |ui| {
                        ui.label(format!(
                            "'{}' · {} s",
                            run.plugin_id,
                            run.started.elapsed().as_secs()
                        ));
                        cancel = ui.button("Cancelar").clicked();
                    });
                if cancel {
                    run.control.cancel();
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("o plugin parou sem responder.".to_owned())
            }
        };
        let Some(run) = self.plugin_run.take() else {
            return;
        };
        let plugin_id = run.plugin_id;
        match outcome {
            Ok(resp)
                if !resp.tool_calls.is_empty() && self.active_project_id() != run.project_id =>
            {
                self.message = format!(
                    "Plugin '{plugin_id}': {} (alterações não aplicadas: o projeto ativo mudou durante a execução).",
                    resp.message
                );
            }
            Ok(resp) => {
                let mut applied = 0usize;
                for call in &resp.tool_calls {
                    let out = self.run_mcp_tool(&call.tool, &call.arguments);
                    let is_err = out
                        .to_result()
                        .get("isError")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if !is_err {
                        applied += 1;
                    }
                }
                if applied > 0 {
                    self.message = format!(
                        "Plugin '{plugin_id}': {} ({applied} ação(ões) aplicada(s)).",
                        resp.message
                    );
                } else {
                    self.message = format!("Plugin '{plugin_id}': {}", resp.message);
                }
            }
            Err(err) => {
                self.message = format!("Erro no plugin '{plugin_id}': {err}");
            }
        }
    }

    /// Renders the interactive read/write permission confirmation prompt when
    /// a user invokes an unapproved WASM or Python plugin (Phase 6.7).
    pub(super) fn plugin_permission_modal(&mut self, ctx: &egui::Context) {
        let Some((plugin_id, command_id)) = self.pending_plugin_prompt.clone() else {
            return;
        };
        let Some(manifest) = self.plugins.find(&plugin_id).cloned() else {
            self.pending_plugin_prompt = None;
            return;
        };

        let mut decision: Option<bool> = None;
        egui::Window::new("Permissões do Plugin")
            .id(egui::Id::unique("trazo_plugin_permission_modal"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(
                    egui::RichText::new(format!(
                        "{} v{} ({})",
                        manifest.name,
                        manifest.version,
                        manifest.runtime.label()
                    ))
                    .strong(),
                );
                if !manifest.description.is_empty() {
                    ui.label(&manifest.description);
                }
                // A Python plugin is a program with the person's own access
                // to the computer (review 8.3): say so before approval.
                if let Some(warning) = manifest.runtime.trust_warning() {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(warning).color(super::theme::WARNING));
                }
                ui.add_space(6.0);
                ui.label("Permissões solicitadas ao Trazo:");
                if manifest.permissions.is_empty() {
                    ui.label("• Nenhum acesso ao projeto");
                } else {
                    for perm in &manifest.permissions {
                        ui.label(format!("• {}", perm.label()));
                    }
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Aprovar e executar").clicked() {
                        decision = Some(true);
                    }
                    if ui.button("Recusar").clicked() {
                        decision = Some(false);
                    }
                });
            });

        if let Some(approved) = decision {
            self.pending_plugin_prompt = None;
            if approved {
                self.plugins.approve(&plugin_id);
                self.execute_approved_plugin(&plugin_id, &command_id);
            } else {
                self.plugins.deny(&plugin_id);
                self.message = format!("Permissões recusadas para o plugin '{}'.", manifest.name);
            }
        }
    }

    pub(super) fn save_recovery_if_pending(&mut self) {
        if !self.recovery_pending {
            return;
        }
        let interval = std::time::Duration::from_secs(u64::from(self.autosave_interval_secs));
        let due = interval.is_zero()
            || self
                .last_recovery_save
                .is_none_or(|last| last.elapsed() >= interval);
        if !due {
            return;
        }
        match recovery::save(&self.project) {
            Ok(()) => {
                self.recovery_pending = false;
                self.last_recovery_save = Some(Instant::now());
            }
            Err(error) => self.message = format!("Não foi possível proteger o rascunho: {error}"),
        }
    }

    pub(super) fn current_settings(&self) -> Settings {
        Settings {
            show_grid: self.show_grid,
            snap_enabled: self.snap_enabled,
            osnap: self.osnap,
            wall_reference: self.wall_reference,
            ortho_enabled: self.ortho_enabled,
            angle_guides: self.angle_guides_enabled,
            ui_scale_percent: (self.ui_scale * 100.0).round().clamp(80.0, 160.0) as u16,
            show_minimap: self.show_minimap,
            show_rulers: self.show_rulers,
            autosave_interval_secs: self.autosave_interval_secs,
            properties_floating: self.properties_floating,
            show_browser: self.show_browser,
            show_properties: self.show_properties,
            ribbon_collapsed: self.ribbon_collapsed,
            modulation: self.modulation_enabled,
            dimensions: self.show_dimensions,
            selection_filter: self.selection_filter,
            follow_ai: self.follow_ai,
            check_updates: self.check_updates_on_start,
            light_mode: self.light_mode_chosen,
            language: self.language,
        }
    }

    /// Writes the interface preferences when they change. It is best
    /// effort: preferences are a convenience, so a failing disk is neither
    /// reported nor retried every frame.
    pub(super) fn persist_settings(&mut self) {
        let current = self.current_settings();
        if current != self.saved_settings {
            if !cfg!(test) {
                let _ = settings::save(&current);
            }
            self.saved_settings = current;
        }
    }

    /// Keeps the window title in step with the document and its state.
    pub(super) fn update_window_title(&mut self, context: &egui::Context) {
        let title = format!(
            "{}{} — Trazo",
            if self.dirty { "• " } else { "" },
            self.document_name()
        );
        if title != self.window_title {
            context.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    /// Pre-warms structural and electrical caches in the background thread
    /// whenever relevant elements exist, so dialogs and plan overlays stay responsive (#108).
    pub(super) fn schedule_background_analysis(&self) {
        if !self.project.structure.beams.is_empty()
            || !self.project.structure.slabs.is_empty()
            || self.project.fixtures.iter().any(|f| f.kind.is_structural())
        {
            self.background.schedule_structure(&self.project);
        }
        if !self.project.conduits.is_empty()
            || self.project.fixtures.iter().any(|f| f.kind.is_electrical())
        {
            self.background.schedule_electrical(&self.project);
        }
    }
}
