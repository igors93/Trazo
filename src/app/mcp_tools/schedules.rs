//! The configurable schedules tool (`tabelas`, T-18).

use serde_json::{Value, json};

use super::{
    Change, documents_dir, element_id, ensure_parent, file_stem, flag, resolve_path, text,
    unique_path,
};
use crate::{
    app::FloorPlanApp,
    domain::{
        graphics::{FilterOp, StyleCategory},
        model::Project,
        schedules::custom::{Cell, CustomSchedule, ScheduleField, ScheduleFilter, ScheduleSort},
    },
    io::office,
    mcp::ToolOutput,
};

/// The values an `.odt` template can use: the project information, the
/// areas and each schedule's totals.
pub(in crate::app) fn template_values(project: &Project) -> Vec<(String, String)> {
    let info = &project.info;
    let tb = &project.sheet.title_block;
    let pick = |own: &str, block: &str| {
        if own.trim().is_empty() {
            block.to_owned()
        } else {
            own.to_owned()
        }
    };
    let built: f64 = project
        .rooms
        .iter()
        .filter_map(|room| project.room_polygon(room))
        .map(|poly| crate::domain::geometry::polygon_area(&poly))
        .sum();
    let mut values = vec![
        ("obra".to_owned(), project.name.clone()),
        ("cliente".to_owned(), pick(&info.client, &tb.client)),
        ("endereco".to_owned(), pick(&info.address, &tb.address)),
        (
            "processo".to_owned(),
            pick(&info.permit_number, &tb.permit_number),
        ),
        ("autor".to_owned(), pick(&info.author, &tb.author)),
        (
            "registro".to_owned(),
            pick(&info.registration, &tb.registration),
        ),
        (
            "data".to_owned(),
            if info.date.trim().is_empty() {
                crate::io::report::today()
            } else {
                info.date.clone()
            },
        ),
        ("revisao".to_owned(), pick(&info.revision, &tb.revision)),
        (
            "area_comodos".to_owned(),
            format!("{built:.2}").replace('.', ","),
        ),
        ("comodos".to_owned(), project.rooms.len().to_string()),
        ("paredes".to_owned(), project.walls.len().to_string()),
        ("aberturas".to_owned(), project.openings.len().to_string()),
    ];
    for schedule in &project.schedules.custom {
        let result = project.compute_schedule(schedule);
        if let Some(totals) = &result.totals {
            for (heading, total) in result.headers.iter().zip(totals) {
                if let Some(total) = total {
                    values.push((
                        format!("{}.{}", schedule.name, heading),
                        format!("{total:.2}").replace('.', ","),
                    ));
                }
            }
        }
    }
    values
}

fn schedule_from(args: &Value) -> Result<CustomSchedule, String> {
    let name = text(args, "nome").ok_or("Informe 'nome' da tabela.")?;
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
    let fields = args
        .get("campos")
        .and_then(Value::as_array)
        .ok_or("Informe 'campos': [{parametro, titulo?} ou {formula, titulo}].")?
        .iter()
        .map(|field| {
            let heading = field
                .get("titulo")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let Some(expression) = field.get("formula").and_then(Value::as_str) {
                Ok(ScheduleField::Formula {
                    heading: heading.ok_or("Um campo calculado precisa de 'titulo'.")?,
                    expression: expression.to_owned(),
                })
            } else if let Some(name) = field.get("parametro").and_then(Value::as_str) {
                Ok(ScheduleField::Parameter {
                    name: name.to_owned(),
                    heading,
                })
            } else {
                Err("Cada campo precisa de 'parametro' ou 'formula'.".to_owned())
            }
        })
        .collect::<Result<Vec<_>, String>>()?;
    let filters = match args.get("filtros").and_then(Value::as_array) {
        Some(list) => list
            .iter()
            .map(|rule| {
                Ok(ScheduleFilter {
                    field: rule.get("campo").and_then(Value::as_str).ok_or("Cada filtro precisa de 'campo'.")?.to_owned(),
                    op: rule
                        .get("operador")
                        .and_then(Value::as_str)
                        .and_then(FilterOp::from_key)
                        .ok_or("Cada filtro precisa de 'operador' (igual, maior, contem... os 14 dos filtros de vista).")?,
                    value: match rule.get("valor") {
                        Some(Value::String(t)) => t.clone(),
                        Some(Value::Number(n)) => n.to_string(),
                        _ => String::new(),
                    },
                })
            })
            .collect::<Result<Vec<_>, String>>()?,
        None => Vec::new(),
    };
    let sort = match args.get("ordenar").and_then(Value::as_array) {
        Some(list) => list
            .iter()
            .filter_map(|key| {
                Some(ScheduleSort {
                    field: key.get("campo")?.as_str()?.to_owned(),
                    descending: key
                        .get("decrescente")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                })
            })
            .collect(),
        None => Vec::new(),
    };
    Ok(CustomSchedule {
        id: 0,
        name,
        categories,
        fields,
        filters,
        sort,
        group_by: text(args, "agrupar"),
        totals: args.get("totais").and_then(Value::as_bool).unwrap_or(true),
        on_sheet: flag(args, "na_prancha"),
    })
}

fn cell_json(cell: &Cell) -> Value {
    match cell {
        Cell::Number(value) => json!(value),
        Cell::Text(text) => json!(text),
        Cell::Empty => Value::Null,
        Cell::Error(error) => json!({ "erro": error }),
    }
}

impl FloorPlanApp {
    pub(in crate::app::mcp_tools) fn tool_schedules(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "listar".to_owned())
            .to_lowercase();
        match action.as_str() {
            "listar" => {
                let list: Vec<Value> = self
                    .project
                    .schedules
                    .custom
                    .iter()
                    .map(|s| {
                        json!({
                            "id": s.id, "nome": s.name,
                            "categorias": s.categories.iter().map(|c| c.key()).collect::<Vec<_>>(),
                            "campos": s.fields.iter().map(|f| f.heading()).collect::<Vec<_>>(),
                            "na_prancha": s.on_sheet,
                        })
                    })
                    .collect();
                Ok(
                    ToolOutput::ok(format!("{} tabela(s) configurável(is).", list.len()))
                        .with_structured(json!({ "tabelas": list })),
                )
            }
            "criar" => {
                let schedule = schedule_from(args)?;
                self.apply_change(None, |project| {
                    let id = project.add_schedule(schedule)?;
                    Ok(
                        Change::new(format!("Tabela {id} criada; calcule com acao calcular."))
                            .data(json!({ "id": id })),
                    )
                })
            }
            "remover" => {
                let id = element_id(args, "id")?;
                self.apply_change(None, |project| {
                    if !project.remove_schedule(id) {
                        return Err("Tabela não encontrada.".to_owned());
                    }
                    Ok(Change::new(format!("Tabela {id} removida.")))
                })
            }
            "calcular" => {
                let id = element_id(args, "id")?;
                let schedule = self
                    .project
                    .schedules
                    .custom
                    .iter()
                    .find(|s| s.id == id)
                    .ok_or("Tabela não encontrada.")?
                    .clone();
                let result = self.project.compute_schedule(&schedule);
                let rows: Vec<Value> = result
                    .rows
                    .iter()
                    .zip(&result.elements)
                    .map(|(row, element)| json!({ "id": element.id(), "valores": row.iter().map(cell_json).collect::<Vec<_>>() }))
                    .collect();
                Ok(ToolOutput::ok(format!("{}: {} linha(s).", result.title, rows.len()))
                    .with_structured(json!({
                        "colunas": result.headers,
                        "linhas": rows,
                        "grupos": result.groups.iter().map(|g| json!({ "nome": g.name, "subtotais": g.subtotals })).collect::<Vec<_>>(),
                        "totais": result.totals,
                    })))
            }
            "exportar" => {
                let id = element_id(args, "id")?;
                let format = text(args, "formato")
                    .unwrap_or_else(|| "xlsx".to_owned())
                    .to_lowercase();
                let schedule = self
                    .project
                    .schedules
                    .custom
                    .iter()
                    .find(|s| s.id == id)
                    .ok_or("Tabela não encontrada.")?
                    .clone();
                let result = self.project.compute_schedule(&schedule);
                let bytes = match format.as_str() {
                    "xlsx" => office::schedule_xlsx(&result)?,
                    "ods" => office::schedule_ods(&result)?,
                    "odt" => office::odt_document(
                        &self.project.name,
                        &[],
                        std::slice::from_ref(&result),
                    )?,
                    "csv" => result.csv().into_bytes(),
                    other => {
                        return Err(format!(
                            "'formato' deve ser xlsx, ods, odt ou csv, não {other}."
                        ));
                    }
                };
                let path = match text(args, "caminho") {
                    Some(input) => resolve_path(&input, &format),
                    None => unique_path(documents_dir().join(format!(
                        "{}-{}.{format}",
                        file_stem(&self.project.name),
                        file_stem(&schedule.name)
                    ))),
                };
                ensure_parent(&path)?;
                std::fs::write(&path, bytes)
                    .map_err(|error| format!("Não foi possível gravar: {error}"))?;
                Ok(
                    ToolOutput::ok(format!("Tabela exportada em {}", path.display()))
                        .with_structured(json!({ "caminho": path.display().to_string() })),
                )
            }
            "preencher_modelo" => {
                let input = text(args, "modelo")
                    .ok_or("Informe 'modelo': caminho do .odt com {{chaves}}.")?;
                let template_path = std::path::PathBuf::from(input.trim());
                let size = std::fs::metadata(&template_path)
                    .map_err(|e| format!("Não foi possível ler o modelo: {e}"))?
                    .len();
                if size > 32 * 1024 * 1024 {
                    return Err("Modelo grande demais (mais de 32 MB).".to_owned());
                }
                let template = std::fs::read(&template_path)
                    .map_err(|e| format!("Não foi possível ler o modelo: {e}"))?;
                let values = template_values(&self.project);
                let (document, missing) = office::fill_odt_template(&template, &values)?;
                let path = match text(args, "caminho") {
                    Some(input) => resolve_path(&input, "odt"),
                    None => unique_path(
                        documents_dir()
                            .join(format!("{}-documento.odt", file_stem(&self.project.name))),
                    ),
                };
                ensure_parent(&path)?;
                std::fs::write(&path, document)
                    .map_err(|error| format!("Não foi possível gravar: {error}"))?;
                Ok(ToolOutput::ok(format!(
                    "Documento preenchido em {}{}",
                    path.display(),
                    if missing.is_empty() {
                        String::new()
                    } else {
                        format!("; sem valor: {}", missing.join(", "))
                    }
                ))
                .with_structured(json!({
                    "caminho": path.display().to_string(),
                    "chaves_sem_valor": missing,
                    "chaves_disponiveis": values.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>(),
                })))
            }
            _ => Err(
                "Informe 'acao': listar, criar, remover, calcular, exportar ou preencher_modelo."
                    .to_owned(),
            ),
        }
    }
}
