//! The tools an AI assistant runs through MCP (see `crate::mcp`). They act
//! on the open project the way the interface does: each change is one undo
//! step, marks the project unsaved and feeds the recovery draft.
//!
//! The assistant sees plan coordinates in metres with X to the right and Y
//! up, as the status bar shows them; the model's Y grows downwards on
//! screen, so Y is flipped at this boundary.

use std::panic::{AssertUnwindSafe, catch_unwind};

use serde_json::{Value, json};

use super::{FloorPlanApp, OpenResult, Selection};

mod adaptive;
mod args;
mod batch;
mod classification;
mod codes;
mod comfort;
mod controls;
pub(super) use controls::{IdempotencyLog, without_nulls as drop_nulls};
mod construction_plan;
mod curtain;
mod drawings;
mod dry_run;
mod edit_operations;
mod editing;
mod editing_aids;
mod electrical;
mod electrical_advanced;
mod element_query;
mod exporting;
mod families;
#[cfg(test)]
mod gate_tests;
mod georef;
mod graphics;
mod ifc;
mod markups;
mod openings_fixtures;
mod parameters;
mod paths;
mod patterns;
mod phasing;
mod plan_image;
mod plumbing;
mod plumbing_network;
mod project_docs;
mod protection;
mod publishing;
mod receipts;
pub(super) use receipts::property_change_json;
mod resources;
mod roof_plan;
mod rooms_walls;
mod runs;
mod schedules;
mod spaces;
mod stairs_advanced;
pub(in crate::app) use schedules::template_values;
mod shapes;
mod site_model;
mod structure;
mod summary;
mod tabs;
mod targeted_edit;
#[cfg(test)]
mod targeted_p1_tests;
#[cfg(test)]
mod targeted_p2_tests;
#[cfg(test)]
mod targeted_tests;
pub(super) use targeted_edit::PreparedEdits;
mod telecom;
mod terrain;
#[cfg(test)]
mod tests;
mod view3d;
mod view_graphics;
mod wall_shapes;

use crate::{
    domain::{geometry::format_meters, model::Project},
    mcp::{ToolOutput, protocol},
};
pub(super) use args::optional_count;
use args::{
    element_id, flag, from_model, number, quarter_turns, required_number, round, square_metres,
    text, to_model, xy,
};
use paths::{documents_dir, file_stem, resolve_exact_path, resolve_path, unique_path};

/// What a successful change reports.
struct Change {
    message: String,
    selection: Option<Selection>,
    data: Option<Value>,
}

impl Change {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            selection: None,
            data: None,
        }
    }

    fn select(mut self, selection: Selection) -> Self {
        self.selection = Some(selection);
        self
    }

    fn data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
}

impl FloorPlanApp {
    /// Runs one tool for the assistant. A panic inside a tool leaves the
    /// plan as it was instead of taking the app down. The runner reads
    /// `chave_idempotencia` and `compacto` for every tool (see `controls`).
    pub(super) fn run_mcp_tool(&mut self, name: &str, args: &Value) -> ToolOutput {
        let compact = args.get("compacto") == Some(&Value::Bool(true));
        let (args, key) = match controls::split_key(args) {
            Ok(split) => split,
            Err(refused) => return refused,
        };
        // Only real edits are kept: reading changes nothing to repeat, and
        // a simulation applies nothing.
        let simulated = self.mcp_mode == crate::mcp::McpAccessMode::DryRun
            || args.get("dry_run").and_then(Value::as_bool) == Some(true);
        let key = key.filter(|_| !protocol::is_read_only(name) && !simulated);
        let project = self.active_project_id();
        if let Some(key) = &key {
            match self.idempotency.check(key, name, &args, project) {
                controls::Retry::New => {}
                controls::Retry::Same(output) => {
                    let mut output = controls::repeated(output);
                    if compact {
                        controls::compact(&mut output);
                    }
                    self.message = "IA · resposta repetida (chave_idempotencia).".to_owned();
                    return output;
                }
                controls::Retry::Reused { tool } => return controls::reused(key, &tool),
            }
        }
        let mut output = self.run_mcp_tool_once(name, &args);
        if let Some(key) = key
            && !output.is_error
        {
            self.idempotency
                .keep(key, name, args, project, output.clone());
        }
        if compact {
            controls::compact(&mut output);
        }
        output
    }

    fn run_mcp_tool_once(&mut self, name: &str, args: &Value) -> ToolOutput {
        self.sync_markup_context();
        // The element query reads the committed plan and leaves a drag in
        // progress on screen alone; every other tool commits it first.
        if name != "consultar_elementos" {
            self.commit_item_drag();
        }
        let is_ro_tool = protocol::is_read_only(name);
        if self.mcp_mode == crate::mcp::McpAccessMode::ReadOnly && !is_ro_tool {
            let output = ToolOutput::error(format!(
                "Modo MCP somente leitura ativo: a ferramenta de edição '{name}' foi bloqueada."
            ));
            self.message = format!("IA · {}", output.text);
            return output;
        }
        let dry_run = !is_ro_tool
            && (self.mcp_mode == crate::mcp::McpAccessMode::DryRun
                || args.get("dry_run").and_then(Value::as_bool) == Some(true));
        if dry_run {
            return self.simulate_tool(name, args);
        }

        let before = self.project.clone();
        let before_selection = self.selected();
        let before_selection_origin = self.selection_origin;
        // Changes made now are the assistant's, in the plan's log.
        self.mcp_running = Some(name.to_owned());
        let outcome = catch_unwind(AssertUnwindSafe(|| self.dispatch_tool(name, args)));
        let output = match outcome {
            Ok(Ok(output)) => output,
            Ok(Err(message)) => ToolOutput::error(message),
            Err(_) => {
                // Putting the plan back is a change too, for whoever follows it.
                let broken = std::mem::replace(&mut self.project, before.clone());
                self.batch_depth = 0;
                self.note_plan_change(&broken, false);
                self.set_selection_set(before_selection.clone());
                self.selection_origin = before_selection_origin;
                ToolOutput::error(
                    "Erro interno do Trazo ao executar a ferramenta; a planta foi mantida como estava.",
                )
            }
        };
        let output = self.report_protection(&before, output);
        self.revalidate_selection();
        self.sync_inspector_fields();
        self.mcp_running = None;
        self.mcp_actions += 1;
        // Shown on the plan: the highlight, the badge and the log.
        self.note_ai_action(name, &output, &before);
        // Translated here: the status line cannot match a catalog entry
        // once the "IA · " prefix is in front of the tool's message.
        let ai = crate::i18n::tr("IA");
        self.message = if output.is_error {
            format!("{ai} · {}", crate::i18n::tr_text(&output.text))
        } else if protocol::is_read_only(name) {
            "IA consultou a planta.".to_owned()
        } else {
            let first = output.text.lines().next().unwrap_or_default();
            format!("{ai} · {}", crate::i18n::tr_text(first))
        };
        output
    }

    fn dispatch_tool(&mut self, name: &str, args: &Value) -> Result<ToolOutput, String> {
        // Optional safety guard: when an assistant passes `projeto_id` on a
        // project-scoped tool, refuse if it does not match the active project
        // so edits never land in another project by mistake.
        if !matches!(name, "abas" | "novo_projeto" | "abrir_projeto")
            && let Some(target_pid) = optional_count(args, "projeto_id")?
            && target_pid != self.active_project_id()
        {
            return Err(format!(
                "O projeto ativo é {} (aba {}), mas a ferramenta pediu projeto_id={target_pid}. Troque primeiro com abas(acao='trocar', projeto_id={target_pid}).",
                self.active_project_id(),
                self.active_tab() + 1
            ));
        }
        match name {
            "obter_planta" => {
                let mut summary = self.plan_summary();
                if let Some(wanted) = args.get("secoes").filter(|value| !value.is_null()) {
                    use crate::mcp::protocol::contract::{PLAN_CONTEXT, PLAN_SECTIONS};
                    let wanted: Vec<&str> = wanted
                        .as_array()
                        .map(|items| items.iter().filter_map(Value::as_str).collect())
                        .unwrap_or_default();
                    if wanted.is_empty() {
                        return Err(format!(
                            "'secoes' é uma lista com partes da planta: {}.",
                            PLAN_SECTIONS.join(", ")
                        ));
                    }
                    if let Some(unknown) = wanted
                        .iter()
                        .find(|section| !PLAN_SECTIONS.contains(section))
                    {
                        return Err(format!(
                            "Seção desconhecida '{unknown}'. Seções: {}.",
                            PLAN_SECTIONS.join(", ")
                        ));
                    }
                    if let Value::Object(map) = &mut summary {
                        map.retain(|key, _| {
                            PLAN_CONTEXT.contains(&key.as_str()) || wanted.contains(&key.as_str())
                        });
                    }
                }
                let text = serde_json::to_string_pretty(&summary).unwrap_or_default();
                Ok(ToolOutput::ok(text).with_structured(summary))
            }
            "imagem_da_planta" => self.tool_plan_image(args),
            "definir_terreno" => self.tool_terrain(args),
            "criar_comodo" => self.tool_create_room(args),
            "criar_parede" => self.tool_create_wall(args),
            "inserir_abertura" => self.tool_insert_opening(args),
            "editar_comodo" => self.tool_edit_room(args),
            "editar_parede" => {
                let id = element_id(args, "id")?;
                let length = number(args, "comprimento")?;
                let height = number(args, "altura_m")?;
                let height_end = number(args, "altura_fim_m")?;
                let storey_height = args
                    .get("altura_padrao")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if length.is_none() && height.is_none() && height_end.is_none() && !storey_height {
                    return Err(
                        "Informe 'comprimento', 'altura_m' e/ou 'altura_fim_m', ou 'altura_padrao': true."
                            .to_owned(),
                    );
                }
                self.require(
                    id,
                    |selection| matches!(selection, Selection::Wall(_)),
                    "parede",
                )?;
                self.apply_change(None, |project| {
                    let mut said = Vec::new();
                    if let Some(length) = length {
                        project.resize_wall_length(id, length)?;
                        said.push(format!("tem {}", format_meters(length)));
                    }
                    if storey_height {
                        project.set_wall_height(id, None, None)?;
                        said.push("segue o pé-direito".to_owned());
                    } else if height.is_some() || height_end.is_some() {
                        // Only the end given: the start keeps its height.
                        let start = height.or_else(|| {
                            project
                                .walls
                                .iter()
                                .find(|w| w.id == id)
                                .map(|w| w.heights(project.wall_height).0)
                        });
                        project.set_wall_height(id, start, height_end)?;
                    }
                    let storey = project.wall_height;
                    let (start, end) = project
                        .walls
                        .iter()
                        .find(|w| w.id == id)
                        .map_or((storey, storey), |w| w.heights(storey));
                    if height.is_some() || height_end.is_some() {
                        said.push(if (start - end).abs() < 0.005 {
                            format!("tem {} de altura", format_meters(start))
                        } else {
                            format!(
                                "tem topo inclinado de {} a {}",
                                format_meters(start),
                                format_meters(end)
                            )
                        });
                    }
                    Ok(
                        Change::new(format!("Parede {id} agora {}.", said.join(" e ")))
                            .select(Selection::Wall(id))
                            .data(json!({
                                "altura_inicio_m": start,
                                "altura_fim_m": end,
                            })),
                    )
                })
            }
            "editar_abertura" => self.tool_edit_opening(args),
            "inserir_objeto" => self.tool_insert_fixture(args),
            "inserir_ponto_eletrico" => self.tool_insert_electrical(args),
            "editar_ponto_eletrico" => self.tool_edit_electrical(args),
            "projeto_eletrico" => self.tool_electrical_design(args),
            "quadro_de_cargas" => self.tool_load_schedule(),
            "instalacoes_hidraulicas" => self.tool_plumbing_report(),
            "projeto_hidraulico" => self.tool_plumbing_design(args),
            "rede_hidraulica" => self.tool_plumbing_network(args),
            "eletrica_avancada" => self.tool_electrical_advanced(args),
            "projeto_estrutural" => self.tool_structural_design(args),
            "pre_dimensionamento" => self.tool_presizing(),
            "abas" => self.tool_tabs(args),
            "pavimentos" => self.tool_floors(args),
            "dependencias" => self.tool_dependencies(args),
            "quantitativos" => self.tool_quantities(args),
            "planejamento_obra" => self.tool_construction_plan(args),
            "ergonomia" => self.tool_ergonomics(args),
            "camadas" => self.tool_layers(args),
            "anotacoes" => self.tool_notes(args),
            "obter_marcacoes" => self.tool_read_markups(args),
            "marcacoes" => self.tool_markups(args),
            "biblioteca" => self.tool_library(args),
            "blocos" => self.tool_blocks(args),
            "referencias" => self.tool_references(args),
            "documentacao" => self.tool_documentation(args),
            "modelos" => self.tool_templates(args),
            "acabamentos" => self.tool_finishes(args),
            "terreno" => self.tool_site(args),
            "cotas" => self.tool_dimensions(args),
            "graficos_vista" => self.tool_view_graphics(args),
            "fases" => self.tool_phasing(args),
            "parametros" => self.tool_parameters(args),
            "tabelas" => self.tool_schedules(args),
            "hachuras" => self.tool_patterns(args),
            "colar_elementos" => self.tool_paste(args),
            "publicar" => self.tool_publishing(args),
            "edicao_avancada" => self.tool_editing_aids(args),
            "forma_parede" => self.tool_wall_shapes(args),
            "fachada_cortina" => self.tool_curtain(args),
            "cobertura_livre" => self.tool_free_roof(args),
            "caimentos" => self.tool_falls(args),
            "shaft" => self.tool_shaft(args),
            "separador_ambientes" => self.tool_room_separator(args),
            "forma_piso" => self.tool_shape_edit(args),
            "acabamentos_automaticos" => self.tool_auto_finishes(args),
            "escada_avancada" => self.tool_advanced_stair(args),
            "familias" => self.tool_families(args),
            "trechos" => self.tool_runs(args),
            "cabeamento_estruturado" => self.tool_telecom(args),
            "classificacao_bim" => self.tool_classification(args),
            "componente_adaptativo" => self.tool_adaptive(args),
            "massa" => self.tool_mass(args),
            "relevo_terreno" => self.tool_terrain_3d(args),
            "limite_propriedade" => self.tool_property_line(args),
            "georreferenciamento" => self.tool_georef(args),
            "estudo_solar" => self.tool_solar_study(args),
            "desempenho_termico" => self.tool_thermal_performance(args),
            "iluminacao_ventilacao" => self.tool_daylight_ventilation(args),
            "desempenho_acustico" => self.tool_acoustic_estimate(args),
            "estimativa_energia" => self.tool_energy_estimate(args),
            "vista_tridimensional" => self.tool_view_3d(args),
            "circulacao" => self.tool_circulation(args),
            "codigos_normativos" => self.tool_building_codes(args),
            "guia_de_obra" => self.tool_building_guide(),
            "revisar_projeto" => self.tool_review_project(),
            "detectar_colisoes" => self.tool_detect_clashes_3d(args),
            "design_generativo" => self.tool_generative_design(args),
            "local_clima" => self.tool_site_climate(args),
            "verificar_normas" => self.tool_check_codes(args),
            "vistas_tecnicas" => self.tool_views(args),
            "prancha" => self.tool_sheet(args),
            "desenhar" => self.tool_draw(args),
            "definir_alvenaria" => self.tool_masonry(args),
            "editar_objeto" => self.tool_edit_fixture(args),
            "mover_elemento" => self.tool_move(args),
            "selecionar" => self.tool_select(args),
            "executar_lote" => self.tool_batch(args),
            "consultar_elementos" => self.tool_query_elements(args),
            "preparar_edicao" => self.tool_prepare_edit(args),
            "aplicar_edicao" => self.tool_apply_edit(args),
            "mudancas_desde" => {
                let data = self.plan_changes_since(args)?;
                let count = data["mudancas"].as_array().map_or(0, Vec::len);
                Ok(ToolOutput::ok(format!(
                    "Revisão atual {}: {count} mudança(s) depois da revisão {} ({} do usuário).",
                    data["revisao_atual"], data["desde"], data["mudancas_do_usuario"]
                ))
                .with_structured(data))
            }
            "transformar" => self.tool_transform(args),
            "alinhar" => self.tool_arrange(args, false),
            "distribuir" => self.tool_arrange(args, true),
            "agrupar" => self.tool_group(args, false),
            "desagrupar" => self.tool_group(args, true),
            "repetir" => self.tool_repeat(args),
            "editar_geometria" => self.tool_geometry(args),
            "unir" => self.tool_join(args),
            "restringir" => self.tool_constrain(args),
            "remover_restricao" => self.tool_remove_constraint(args),
            "excluir_elemento" => {
                let id = element_id(args, "id")?;
                let selection = self.find_element(id)?;
                let label = Self::element_label(selection);
                self.apply_change(Some("Nada foi excluído."), |project| {
                    match selection {
                        Selection::Wall(id) => project.delete_wall(id),
                        Selection::Room(id) => {
                            project.delete_room(id);
                        }
                        Selection::Opening(id) => {
                            project.delete_opening(id);
                        }
                        Selection::Terrain(id) => {
                            project.delete_terrain(id);
                        }
                        Selection::Fixture(id) => {
                            project.delete_fixture(id);
                        }
                        Selection::Drawing(id) => {
                            project.delete_drawing(id);
                        }
                        Selection::Run(id) => {
                            project.delete_run(id);
                        }
                    }
                    Ok(Change::new(format!("{label} {id} excluído(a).")))
                })
            }
            "desfazer" | "refazer" => {
                let steps = number(args, "passos")?.unwrap_or(1.0).clamp(1.0, 50.0) as usize;
                let undo = name == "desfazer";
                let mut done = 0;
                for _ in 0..steps {
                    let possible = if undo {
                        self.history.can_undo()
                    } else {
                        self.history.can_redo()
                    };
                    if !possible {
                        break;
                    }
                    if undo {
                        self.undo();
                    } else {
                        self.redo();
                    }
                    done += 1;
                }
                if done == 0 {
                    return Err(if undo {
                        "Não há ações para desfazer.".to_owned()
                    } else {
                        "Não há ações para refazer.".to_owned()
                    });
                }
                Ok(ToolOutput::ok(format!(
                    "{} {done} ação(ões).",
                    if undo { "Desfeita(s)" } else { "Refeita(s)" }
                )))
            }
            "centralizar_planta" => {
                if self.project.terrain.is_none() {
                    return Err("Não há terreno: crie um com definir_terreno.".to_owned());
                }
                if !self.project.content_fits_terrain() {
                    return Err(
                        "A planta não cabe no terreno; aumente o terreno primeiro.".to_owned()
                    );
                }
                let output =
                    self.apply_change(Some("A planta já está centralizada."), |project| {
                        project.center_content_on_terrain();
                        Ok(Change::new("Planta centralizada no terreno."))
                    })?;
                self.fit_view_requested();
                Ok(output)
            }
            "novo_projeto" => {
                self.new_project();
                if let Some(name) = text(args, "nome")
                    && self.project.name != name
                {
                    self.project.name = name;
                    self.mark_edited_outside_history();
                }
                self.fit_view_requested();
                Ok(ToolOutput::ok(format!(
                    "Nova planta \"{}\" criada.",
                    self.project.name
                )))
            }
            "abrir_projeto" => {
                let input =
                    text(args, "caminho").ok_or("Informe 'caminho' do arquivo .trazo ou .json.")?;
                let path = resolve_path(&input, "trazo")?;
                if !path.is_file() {
                    return Err(format!("Arquivo não encontrado: {}", path.display()));
                }
                let already_open = self.find_open_project_by_path(&path).is_some();
                match self.open_in_tab(&path) {
                    OpenResult::Success => {
                        let pid = self.active_project_id();
                        let linked_tabs: Vec<usize> = (0..self.tab_count())
                            .filter(|&i| self.tab_project_id(i) == Some(pid))
                            .map(|i| i + 1)
                            .collect();
                        let msg = if already_open {
                            format!(
                                "Projeto \"{}\" já estava aberto (projeto {pid}, aba {}).",
                                self.project.name,
                                self.active_tab() + 1
                            )
                        } else {
                            format!(
                                "Projeto \"{}\" aberto de {} (projeto {pid}, {} aba(s) vinculada(s)).",
                                self.project.name,
                                path.display(),
                                linked_tabs.len()
                            )
                        };
                        Ok(ToolOutput::ok(msg).with_structured(json!({
                            "projeto_id": pid,
                            "aba_ativa": self.active_tab() + 1,
                            "abas_vinculadas": linked_tabs,
                            "ja_estava_aberto": already_open,
                            "caminho": path.display().to_string(),
                        })))
                    }
                    _ => Err(self.message.clone()),
                }
            }
            "salvar_projeto" => {
                let path = match text(args, "caminho") {
                    Some(input) => resolve_path(&input, "trazo")?,
                    None => match &self.file_path {
                        Some(path) => path.clone(),
                        None => unique_path(
                            documents_dir()
                                .join(format!("{}.trazo", file_stem(&self.project.name))),
                        ),
                    },
                };
                self.prepare_output(&path)?;
                if self.write_project(path.clone()) {
                    Ok(
                        ToolOutput::ok(format!("Projeto salvo em {}", path.display()))
                            .with_structured(json!({
                                "projeto_id": self.active_project_id(),
                                "caminho": path.display().to_string(),
                            })),
                    )
                } else {
                    Err(self.message.clone())
                }
            }
            "exportar_planta" => self.tool_export(args),
            "ifc" => self.tool_ifc(args),
            "importar_dxf" => {
                let input = text(args, "caminho").ok_or("Informe 'caminho' do arquivo DXF.")?;
                let path = resolve_path(&input, "dxf")?;
                let previous = self.project.clone();
                match crate::io::dxf::import_file(&mut self.project, &path) {
                    Ok(report) => {
                        if report.total_imported() > 0 || report.layers > 0 {
                            self.record_change(previous);
                            self.fit_view_requested();
                        }
                        self.message = report.summary_pt();
                        Ok(ToolOutput::ok(report.summary_pt()).with_structured(json!({
                            "caminho": path.display().to_string(),
                            "paredes": report.walls,
                            "desenhos": report.drawings,
                            "textos": report.notes,
                            "cotas": report.dimensions,
                            "camadas": report.layers,
                            "terreno": report.terrain_imported,
                            "unidades": report.units_label,
                        })))
                    }
                    Err(error) => {
                        self.project = previous;
                        Err(error)
                    }
                }
            }
            _ => Err(format!("Ferramenta desconhecida: {name}")),
        }
    }

    /// Runs `change` on a copy of the project and keeps the result only when
    /// it succeeds, as one undo step. When nothing changed, the change is
    /// either reported as such or, with `unchanged`, turned into that error.
    fn apply_change(
        &mut self,
        unchanged: Option<&str>,
        change: impl FnOnce(&mut Project) -> Result<Change, String>,
    ) -> Result<ToolOutput, String> {
        let mut draft = self.project.clone();
        let outcome = change(&mut draft)?;
        if draft == self.project {
            return match unchanged {
                Some(message) => Err(message.to_owned()),
                None => Ok(ToolOutput::ok(format!(
                    "{} (nenhuma alteração era necessária)",
                    outcome.message
                ))),
            };
        }
        let was_empty = self.project.walls.is_empty()
            && self.project.rooms.is_empty()
            && self.project.terrain.is_none();
        let previous = std::mem::replace(&mut self.project, draft);
        // The plan's constraints hold for the assistant's edits too.
        if !self.record_change(previous) {
            return Err(self.message.clone());
        }
        if was_empty {
            self.fit_view_requested();
        }
        if let Some(selection) = outcome.selection {
            self.set_selection(Some(selection));
        }
        let mut output = ToolOutput::ok(outcome.message);
        if let Some(data) = outcome.data {
            output = output.with_structured(data);
        }
        Ok(output)
    }

    fn find_element(&self, id: u64) -> Result<Selection, String> {
        let project = &self.project;
        if project.walls.iter().any(|wall| wall.id == id) {
            Ok(Selection::Wall(id))
        } else if project.rooms.iter().any(|room| room.id == id) {
            Ok(Selection::Room(id))
        } else if project.openings.iter().any(|opening| opening.id == id) {
            Ok(Selection::Opening(id))
        } else if project.fixtures.iter().any(|fixture| fixture.id == id) {
            Ok(Selection::Fixture(id))
        } else if project.drawing(id).is_some() {
            Ok(Selection::Drawing(id))
        } else if project.runs.iter().any(|run| run.id == id) {
            Ok(Selection::Run(id))
        } else if project
            .terrain
            .as_ref()
            .is_some_and(|terrain| terrain.id == id)
        {
            Ok(Selection::Terrain(id))
        } else {
            Err(format!(
                "Não existe elemento com id {id}. Use obter_planta para ver os ids."
            ))
        }
    }

    fn require(
        &self,
        id: u64,
        is_kind: impl Fn(Selection) -> bool,
        kind: &str,
    ) -> Result<Selection, String> {
        let selection = self.find_element(id)?;
        if is_kind(selection) {
            Ok(selection)
        } else {
            Err(format!(
                "O elemento {id} é um(a) {}, não um(a) {kind}.",
                Self::element_label(selection).to_lowercase()
            ))
        }
    }

    fn element_label(selection: Selection) -> &'static str {
        match selection {
            Selection::Wall(_) => "Parede",
            Selection::Room(_) => "Cômodo",
            Selection::Opening(_) => "Abertura",
            Selection::Terrain(_) => "Terreno",
            Selection::Fixture(_) => "Objeto",
            Selection::Drawing(_) => "Desenho",
            Selection::Run(_) => "Trecho",
        }
    }
}
