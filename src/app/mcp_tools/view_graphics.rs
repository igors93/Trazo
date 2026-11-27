//! Plan views, `VV`, filters and view templates in `graficos_vista` (T-14).

use serde_json::{Value, json};

use super::graphics::parse_color;
use super::{Change, element_id, flag, optional_count, text};
use crate::{
    app::FloorPlanApp,
    domain::{
        graphics::{
            DetailLevel, FilterOp, FilterRule, GraphicOverride, GraphicsTarget, StyleCategory,
            ViewFilter,
        },
        sheet::DrawingScale,
    },
    mcp::ToolOutput,
};

fn scale_from(value: f64) -> DrawingScale {
    DrawingScale::STANDARD
        .into_iter()
        .find(|scale| (scale.denominator() - value).abs() < 1e-6)
        .unwrap_or(DrawingScale::Custom { denominator: value })
}

fn optional_scale(args: &Value) -> Result<Option<DrawingScale>, String> {
    let raw = match args.get("escala") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(text)) => text
            .trim()
            .trim_start_matches("1:")
            .replace(',', ".")
            .parse::<f64>()
            .unwrap_or(0.0),
        Some(_) => 0.0,
    };
    if !(1.0..=10_000.0).contains(&raw) {
        return Err("Escala inválida; use 50, 100 ou \"1:100\".".to_owned());
    }
    Ok(Some(scale_from(raw)))
}

/// The override described by `cor`, `pena`, `padrao`, `meio_tom` and
/// `transparencia`.
fn override_from(args: &Value) -> Result<GraphicOverride, String> {
    let pen = match optional_count(args, "pena")? {
        Some(pen) if pen > 16 => return Err("'pena' vai de 0 a 16.".to_owned()),
        other => other.map(|pen| pen as u8),
    };
    let transparency = match optional_count(args, "transparencia")? {
        Some(value) if value > 100 => return Err("'transparencia' vai de 0 a 100.".to_owned()),
        other => other.unwrap_or(0) as u8,
    };
    Ok(GraphicOverride {
        color: text(args, "cor")
            .map(|value| parse_color(&value))
            .transpose()?,
        pen,
        pattern: text(args, "padrao"),
        halftone: flag(args, "meio_tom"),
        transparency,
    })
}

fn visible(args: &Value) -> bool {
    args.get("visivel").and_then(Value::as_bool).unwrap_or(true)
}

impl FloorPlanApp {
    /// Where a `VV` change goes: `modelo_id` or `vista_id` (the active view
    /// when neither is given).
    fn graphics_target(&self, args: &Value) -> Result<GraphicsTarget, String> {
        if let Some(id) = optional_count(args, "modelo_id")? {
            return Ok(GraphicsTarget::Template(id));
        }
        optional_count(args, "vista_id")?
            .or(self.project.graphics.active_view)
            .map(GraphicsTarget::View)
            .ok_or("Informe 'vista_id' ou 'modelo_id' (ou ative uma vista).".to_owned())
    }

    /// The plan view, `VV`, filter and template actions; `None` when the
    /// action is not one of them.
    pub(in crate::app::mcp_tools) fn view_graphics_action(
        &mut self,
        action: &str,
        args: &Value,
    ) -> Option<Result<ToolOutput, String>> {
        let result = match action {
            "vistas" => Ok(self.plan_views_listing()),
            "criar_vista" => self.create_plan_view(args),
            "editar_vista" => self.edit_plan_view(args),
            "remover_vista" => element_id(args, "vista_id").and_then(|id| {
                self.apply_change(None, |project| {
                    if !project.graphics.remove_view(id) {
                        return Err("Vista não encontrada.".to_owned());
                    }
                    Ok(Change::new(format!("Vista {id} removida.")))
                })
            }),
            "ativar_vista" => optional_count(args, "vista_id")
                .and_then(|id| self.activate_plan_view(id).map(ToolOutput::ok)),
            "vv_categoria" => self.vv_category(args),
            "vv_elemento" => self.vv_element(args),
            "criar_filtro" => self.create_view_filter(args),
            "remover_filtro" => element_id(args, "filtro_id").and_then(|id| {
                self.apply_change(None, |project| {
                    if !project.graphics.remove_filter(id) {
                        return Err("Filtro não encontrado.".to_owned());
                    }
                    Ok(Change::new(format!(
                        "Filtro {id} removido (e tirado das vistas e modelos)."
                    )))
                })
            }),
            "aplicar_filtro" => self.use_view_filter(args),
            "criar_modelo" => self.create_view_template(args),
            "aplicar_modelo" => self.link_view_template(args),
            "incluir_no_modelo" => self.template_includes(args),
            "remover_modelo" => element_id(args, "modelo_id").and_then(|id| {
                self.apply_change(None, |project| {
                    if !project.graphics.remove_template(id) {
                        return Err("Modelo de vista não encontrado.".to_owned());
                    }
                    Ok(Change::new(format!(
                        "Modelo {id} removido; as vistas ficaram com os próprios ajustes."
                    )))
                })
            }),
            _ => return None,
        };
        Some(result)
    }

    fn plan_views_listing(&self) -> ToolOutput {
        let graphics = &self.project.graphics;
        let views: Vec<Value> = graphics
            .views
            .iter()
            .map(|view| {
                let effective = graphics.effective_view(view.id);
                let hidden = self
                    .project
                    .resolve_view(view.id)
                    .map(|resolved| resolved.hidden.len())
                    .unwrap_or(0);
                json!({
                    "id": view.id,
                    "nome": view.name,
                    "pavimento_id": view.floor_id,
                    "escala": effective.as_ref().map(|e| e.scale.label()),
                    "detalhe": effective.as_ref().map(|e| e.detail.label()),
                    "modelo_id": view.template_id,
                    "ativa": graphics.active_view == Some(view.id),
                    "categorias": view.visibility.categories,
                    "elementos": view.visibility.elements,
                    "filtros": view.filters,
                    "elementos_ocultos": hidden,
                })
            })
            .collect();
        let templates: Vec<Value> = graphics
            .templates
            .iter()
            .map(|template| {
                json!({
                    "id": template.id,
                    "nome": template.name,
                    "escala": template.scale.label(),
                    "detalhe": template.detail.label(),
                    "inclui": {
                        "escala": template.includes.scale,
                        "detalhe": template.includes.detail,
                        "visibilidade": template.includes.visibility,
                        "intervalo_vista": template.includes.view_range,
                        "filtros": template.includes.filters,
                    },
                    "categorias": template.visibility.categories,
                    "filtros": template.filters,
                    "vistas": graphics.views.iter().filter(|v| v.template_id == Some(template.id)).map(|v| v.id).collect::<Vec<_>>(),
                })
            })
            .collect();
        let filters: Vec<Value> = graphics
            .filters
            .iter()
            .map(|filter| {
                json!({
                    "id": filter.id,
                    "nome": filter.name,
                    "categorias": filter.categories.iter().map(|c| c.key()).collect::<Vec<_>>(),
                    "regras": filter.rules.iter().map(|rule| json!({
                        "parametro": rule.parameter,
                        "operador": rule.op.key(),
                        "valor": rule.value,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        ToolOutput::ok(format!(
            "{} vista(s) de planta, {} modelo(s) de vista e {} filtro(s).",
            views.len(),
            templates.len(),
            filters.len()
        ))
        .with_structured(json!({
            "vistas": views,
            "modelos": templates,
            "filtros": filters,
            "vista_ativa": graphics.active_view,
            "operadores": FilterOp::ALL.iter().map(|op| op.key()).collect::<Vec<_>>(),
            "niveis_detalhe": DetailLevel::ALL.iter().map(|level| level.label()).collect::<Vec<_>>(),
        }))
    }

    fn create_plan_view(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let name = text(args, "nome").ok_or("Informe 'nome' da vista.")?;
        let floor = optional_count(args, "pavimento_id")?.or(self.project.floors.active_floor_id);
        let scale = optional_scale(args)?.unwrap_or(self.project.sheet.scale);
        self.apply_change(None, |project| {
            let id = project.graphics.add_view(&name, floor, scale)?;
            Ok(Change::new(format!("Vista \"{name}\" criada ({id}).")).data(json!({ "id": id })))
        })
    }

    fn edit_plan_view(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let id = element_id(args, "vista_id")?;
        let name = text(args, "nome");
        let scale = optional_scale(args)?;
        let detail = match text(args, "detalhe") {
            Some(key) => Some(
                DetailLevel::from_key(&key).ok_or("'detalhe' deve ser baixo, medio ou alto.")?,
            ),
            None => None,
        };
        self.apply_change(Some("A vista já estava assim."), |project| {
            let view = project
                .graphics
                .views
                .iter_mut()
                .find(|view| view.id == id)
                .ok_or("Vista não encontrada.")?;
            if let Some(name) = name.filter(|name| !name.trim().is_empty()) {
                view.name = name.trim().to_owned();
            }
            if let Some(scale) = scale {
                view.scale = scale;
            }
            if let Some(detail) = detail {
                view.detail = detail;
            }
            Ok(Change::new(format!("Vista {id} atualizada.")))
        })
    }

    fn vv_category(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let target = self.graphics_target(args)?;
        let category = text(args, "categoria")
            .and_then(|key| StyleCategory::from_key(&key))
            .ok_or("Informe 'categoria' (paredes, esquadrias, comodos, mobiliario...).")?;
        let graphics = override_from(args)?;
        let shown = visible(args);
        self.apply_change(Some("A categoria já estava assim na vista."), |project| {
            project
                .graphics
                .set_category_graphics(target, category, shown, graphics)?;
            Ok(Change::new(format!(
                "{}: {} na {}.",
                category.label(),
                if shown { "visível" } else { "oculta" },
                match target {
                    GraphicsTarget::View(id) => format!("vista {id}"),
                    GraphicsTarget::Template(id) => format!("modelo {id} (e nas vistas ligadas)"),
                }
            )))
        })
    }

    fn vv_element(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let view = optional_count(args, "vista_id")?
            .or(self.project.graphics.active_view)
            .ok_or("Informe 'vista_id' (ou ative uma vista).")?;
        let id = element_id(args, "id")?;
        let element = self.find_element(id)?;
        let graphics = override_from(args)?;
        let shown = visible(args);
        self.apply_change(Some("O elemento já estava assim na vista."), |project| {
            project
                .graphics
                .set_element_graphics(view, element, shown, graphics)?;
            Ok(Change::new(format!(
                "Elemento {id} {} na vista {view}.",
                if shown {
                    "com gráficos próprios"
                } else {
                    "oculto"
                }
            )))
        })
    }

    fn create_view_filter(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let name = text(args, "nome").ok_or("Informe 'nome' do filtro.")?;
        let categories = match args.get("categorias").and_then(Value::as_array) {
            Some(list) => list
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .and_then(StyleCategory::from_key)
                        .ok_or(format!("Categoria inválida: {value}."))
                })
                .collect::<Result<Vec<_>, _>>()?,
            None => Vec::new(),
        };
        let rules = match args.get("regras").and_then(Value::as_array) {
            Some(list) => list
                .iter()
                .map(|rule| {
                    let parameter = rule
                        .get("parametro")
                        .and_then(Value::as_str)
                        .ok_or("Cada regra precisa de 'parametro'.")?;
                    let op = rule
                        .get("operador")
                        .and_then(Value::as_str)
                        .and_then(FilterOp::from_key)
                        .ok_or("Cada regra precisa de 'operador' válido (igual, diferente, maior, maior_igual, menor, menor_igual, contem, nao_contem, comeca, nao_comeca, termina, nao_termina, tem_valor, sem_valor).")?;
                    let value = match rule.get("valor") {
                        Some(Value::String(text)) => text.clone(),
                        Some(Value::Number(n)) => n.to_string(),
                        Some(Value::Bool(b)) => b.to_string(),
                        _ => String::new(),
                    };
                    Ok(FilterRule {
                        parameter: parameter.to_owned(),
                        op,
                        value,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?,
            None => Vec::new(),
        };
        self.apply_change(None, |project| {
            let id = project.graphics.add_filter(ViewFilter {
                id: 0,
                name: name.clone(),
                categories,
                rules,
            })?;
            let matching = project
                .elements()
                .into_iter()
                .filter(|element| {
                    project
                        .graphics
                        .filters
                        .iter()
                        .find(|filter| filter.id == id)
                        .is_some_and(|filter| project.element_matches_filter(*element, filter))
                })
                .count();
            Ok(Change::new(format!(
                "Filtro \"{name}\" criado ({id}); {matching} elemento(s) passam por ele agora."
            ))
            .data(json!({ "id": id, "elementos": matching })))
        })
    }

    fn use_view_filter(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let target = self.graphics_target(args)?;
        let filter = element_id(args, "filtro_id")?;
        let usage = if flag(args, "remover") {
            None
        } else {
            Some((visible(args), override_from(args)?))
        };
        self.apply_change(Some("O filtro já estava assim."), |project| {
            project.graphics.set_filter_use(target, filter, usage)?;
            Ok(Change::new(format!("Filtro {filter} aplicado.")))
        })
    }

    fn create_view_template(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let view = element_id(args, "vista_id")?;
        let name = text(args, "nome").ok_or("Informe 'nome' do modelo.")?;
        let link = args.get("aplicar").and_then(Value::as_bool).unwrap_or(true);
        self.apply_change(None, |project| {
            let id = project.graphics.template_from_view(view, &name)?;
            if link {
                project.graphics.set_view_template(view, Some(id))?;
            }
            Ok(
                Change::new(format!("Modelo de vista \"{name}\" criado ({id})."))
                    .data(json!({ "id": id })),
            )
        })
    }

    fn link_view_template(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let view = element_id(args, "vista_id")?;
        let template = optional_count(args, "modelo_id")?;
        self.apply_change(Some("A vista já usava esse modelo."), |project| {
            project.graphics.set_view_template(view, template)?;
            Ok(Change::new(match template {
                Some(id) => format!("A vista {view} agora segue o modelo {id}."),
                None => format!("A vista {view} deixou de seguir um modelo."),
            }))
        })
    }

    fn template_includes(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let id = element_id(args, "modelo_id")?;
        let pick = |key: &str| args.get(key).and_then(Value::as_bool);
        let groups = (
            pick("inclui_escala"),
            pick("inclui_detalhe"),
            pick("inclui_visibilidade"),
            pick("inclui_intervalo"),
            pick("inclui_filtros"),
        );
        self.apply_change(Some("O modelo já incluía isso."), |project| {
            let template = project
                .graphics
                .templates
                .iter_mut()
                .find(|template| template.id == id)
                .ok_or("Modelo de vista não encontrado.")?;
            let includes = &mut template.includes;
            if let Some(value) = groups.0 {
                includes.scale = value;
            }
            if let Some(value) = groups.1 {
                includes.detail = value;
            }
            if let Some(value) = groups.2 {
                includes.visibility = value;
            }
            if let Some(value) = groups.3 {
                includes.view_range = value;
            }
            if let Some(value) = groups.4 {
                includes.filters = value;
            }
            Ok(Change::new(format!("Grupos do modelo {id} atualizados.")))
        })
    }
}
