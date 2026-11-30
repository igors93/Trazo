//! Adaptive components (`componente_adaptativo`, T-28).

use serde_json::{Value, json};

use super::{
    Change, documents_dir, element_id, ensure_parent, file_stem, resolve_path, round, text,
    to_model, unique_path,
};
use crate::{
    app::FloorPlanApp,
    domain::adaptive::{AdaptiveFamily, catalogue},
    mcp::ToolOutput,
};

fn points_3d(args: &Value) -> Result<Vec<[f64; 3]>, String> {
    args.get("pontos")
        .and_then(Value::as_array)
        .ok_or("Informe 'pontos': [{x, y, z}] em m, na ordem dos pontos do componente.")?
        .iter()
        .map(|p| {
            let x = p
                .get("x")
                .and_then(Value::as_f64)
                .ok_or("Cada ponto precisa de x.")?;
            let y = p
                .get("y")
                .and_then(Value::as_f64)
                .ok_or("Cada ponto precisa de y.")?;
            let z = p.get("z").and_then(Value::as_f64).unwrap_or(0.0);
            let m = to_model(x, y);
            Ok([m.x, m.y, z])
        })
        .collect()
}

fn values(args: &Value) -> Result<Vec<(String, f64)>, String> {
    match args.get("valores") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(k, v)| {
                v.as_f64()
                    .map(|v| (k.clone(), v))
                    .ok_or(format!("'{k}' precisa de número."))
            })
            .collect(),
        Some(_) => Err("'valores' é um objeto {parâmetro: valor}.".to_owned()),
    }
}

impl FloorPlanApp {
    pub(in crate::app::mcp_tools) fn tool_adaptive(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "catalogo".to_owned())
            .to_lowercase();
        let row = |project: &crate::domain::model::Project, id: u64| -> Result<Value, String> {
            let inst = project
                .adaptive_instances
                .iter()
                .find(|i| i.id == id)
                .ok_or("Componente não encontrado.")?;
            let r = project.adaptive_result(id)?;
            Ok(json!({
                "id": id, "familia": inst.family,
                "paineis": r.panels, "area_paineis_m2": round(r.panel_area_m2),
                "pecas": r.members, "comprimento_pecas_m": round(r.member_length_m),
                "volume_m3": round(r.volume_m3), "triangulos": r.triangles.len(),
            }))
        };
        match action.as_str() {
            "catalogo" => {
                let mut list: Vec<Value> = self
                    .project
                    .adaptive_families
                    .iter()
                    .map(|f| json!({ "nome": f.name, "pontos": f.template.len(), "descricao": f.description, "origem": "projeto" }))
                    .collect();
                for f in catalogue() {
                    list.push(json!({ "nome": f.name, "pontos": f.template.len(), "descricao": f.description, "parametros": f.parameters, "origem": "catálogo" }));
                }
                Ok(
                    ToolOutput::ok(format!("{} componente(s) adaptativo(s).", list.len()))
                        .with_structured(json!({ "componentes": list })),
                )
            }
            "inserir" => {
                let family = text(args, "familia").ok_or("Informe 'familia'.")?;
                let points = points_3d(args)?;
                let values = values(args)?;
                self.apply_change(None, |project| {
                    let id = project.place_adaptive(&family, points, values)?;
                    let data = row(project, id)?;
                    Ok(
                        Change::new(format!("{family} colocado nos pontos (componente {id})."))
                            .data(data),
                    )
                })
            }
            "alterar" => {
                let id = element_id(args, "id")?;
                let new_points = if args.get("pontos").is_some() {
                    Some(points_3d(args)?)
                } else {
                    None
                };
                let new_values = values(args)?;
                self.apply_change(Some("O componente já era assim."), |project| {
                    let inst = project
                        .adaptive_instances
                        .iter_mut()
                        .find(|i| i.id == id)
                        .ok_or("Componente não encontrado.")?;
                    if let Some(p) = new_points {
                        inst.points = p;
                    }
                    for (k, v) in new_values {
                        inst.values.retain(|(n, _)| !n.eq_ignore_ascii_case(&k));
                        inst.values.push((k, v));
                    }
                    let data = row(project, id)?;
                    Ok(Change::new("Componente atualizado.").data(data))
                })
            }
            "remover" => {
                let id = element_id(args, "id")?;
                self.apply_change(Some("Componente não encontrado."), |project| {
                    project.adaptive_instances.retain(|i| i.id != id);
                    Ok(Change::new(format!("Componente {id} removido.")))
                })
            }
            "tabela" => {
                let rows = self
                    .project
                    .adaptive_instances
                    .iter()
                    .map(|i| row(&self.project, i.id))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(ToolOutput::ok(format!("{} componente(s).", rows.len()))
                    .with_structured(json!({ "componentes": rows })))
            }
            "obj" => {
                let mut obj = String::from("# Trazo — componentes adaptativos\n");
                let mut base = 1;
                for inst in &self.project.adaptive_instances {
                    let r = self.project.adaptive_result(inst.id)?;
                    obj.push_str(&format!(
                        "o {}_{}\n",
                        inst.family.replace(' ', "_"),
                        inst.id
                    ));
                    for t in &r.triangles {
                        for p in t {
                            obj.push_str(&format!("v {:.4} {:.4} {:.4}\n", p[0], p[2], p[1]));
                        }
                    }
                    for k in 0..r.triangles.len() {
                        let i = base + 3 * k;
                        obj.push_str(&format!("f {} {} {}\n", i, i + 1, i + 2));
                    }
                    base += 3 * r.triangles.len();
                }
                let path = match text(args, "caminho") {
                    Some(input) => resolve_path(&input, "obj"),
                    None => unique_path(
                        documents_dir()
                            .join(format!("{}-adaptativos.obj", file_stem(&self.project.name))),
                    ),
                };
                ensure_parent(&path)?;
                crate::io::publish::atomic_write(&path, obj.as_bytes())?;
                Ok(ToolOutput::ok(format!(
                    "Componentes salvos em {}",
                    path.display()
                )))
            }
            "definir" => {
                let raw = args
                    .get("definicao")
                    .ok_or("Informe 'definicao' (JSON do componente).")?;
                let family: AdaptiveFamily = serde_json::from_value(raw.clone())
                    .map_err(|e| format!("Definição inválida: {e}"))?;
                let probe: Vec<[f64; 3]> = family
                    .template
                    .iter()
                    .map(|p| [p[0] / 1000.0, p[1] / 1000.0, p[2] / 1000.0])
                    .collect();
                family.evaluate(&probe, &[])?;
                let name = family.name.clone();
                self.apply_change(None, |project| {
                    project
                        .adaptive_families
                        .retain(|f| !f.name.eq_ignore_ascii_case(&family.name));
                    project.adaptive_families.push(family);
                    Ok(Change::new(format!(
                        "Componente adaptativo {name} definido."
                    )))
                })
            }
            _ => Err(
                "Informe 'acao': catalogo, inserir, alterar, remover, tabela, obj ou definir."
                    .to_owned(),
            ),
        }
    }
}
