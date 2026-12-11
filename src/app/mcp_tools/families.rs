//! Parametric families (`familias`, T-27).

use serde_json::{Value, json};

use super::{
    Change, documents_dir, element_id, file_stem, flag, number, resolve_path, round, text,
    to_model, unique_path, xy,
};
use crate::{
    app::FloorPlanApp,
    domain::families::{
        Detail, Family, FamilyParameter, catalog,
        project::{FaceHost, favourites, set_favourite},
    },
    mcp::ToolOutput,
};

fn values_arg(args: &Value) -> Result<Vec<(String, f64)>, String> {
    match args.get("valores") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(k, v)| {
                v.as_f64()
                    .map(|v| (k.clone(), v))
                    .ok_or(format!("'{k}' precisa de um número (mm)."))
            })
            .collect(),
        Some(_) => Err("'valores' é um objeto {parâmetro: valor em mm}.".to_owned()),
    }
}

fn family_json(family: &Family) -> Value {
    json!({
        "nome": family.name,
        "categoria": family.category.label(),
        "descricao": family.description,
        "parametros": family.parameters.iter().map(|p| json!({
            "nome": p.name, "formula": p.formula, "instancia": p.instance, "padrao": p.default,
        })).collect::<Vec<_>>(),
        "tipos": family.types.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
        "solidos": family.solids.iter().map(|s| json!({ "nome": s.name, "vazio": s.void, "material": s.material })).collect::<Vec<_>>(),
        "planos": family.planes.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
        "aninhadas": family.nested.iter().map(|n| n.family.clone()).collect::<Vec<_>>(),
        "conectores": family.connectors.iter().map(|c| json!({ "nome": c.name, "tipo": c.kind.label() })).collect::<Vec<_>>(),
        "recorta_parede": family.host_cut.is_some(),
    })
}

impl FloorPlanApp {
    pub(in crate::app::mcp_tools) fn tool_families(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "catalogo".to_owned())
            .to_lowercase();
        match action.as_str() {
            "catalogo" => {
                let favs = favourites();
                let mut list: Vec<Value> = self
                    .project
                    .families
                    .iter()
                    .map(|f| json!({ "nome": f.name, "categoria": f.category.label(), "origem": "projeto" }))
                    .collect();
                for f in catalog::families() {
                    if !self.project.families.iter().any(|g| g.name.eq_ignore_ascii_case(&f.name)) {
                        list.push(json!({ "nome": f.name, "categoria": f.category.label(), "origem": "catálogo CC0" }));
                    }
                }
                Ok(ToolOutput::ok(format!("{} família(s); {} favorita(s).", list.len(), favs.len()))
                    .with_structured(json!({ "familias": list, "favoritas": favs })))
            }
            "info" => {
                let name = text(args, "familia").ok_or("Informe 'familia'.")?;
                let family = self.project.family_definition(&name).ok_or("Família não encontrada.")?;
                let values = values_arg(args)?;
                let ev = family.evaluate(&text(args, "tipo").unwrap_or_default(), &values, Detail::Fine, &|n| self.project.family_definition(n))?;
                let mut data = family_json(&family);
                data["valores"] = json!(ev.values.iter().map(|(k, v)| (k.clone(), json!(round(*v)))).collect::<serde_json::Map<_, _>>());
                data["triangulos"] = json!(ev.triangles().count());
                data["recorte_mm"] = json!(ev.cut.map(|c| [round(c.0), round(c.1), round(c.2)]));
                Ok(ToolOutput::ok(format!("{}: {} parâmetro(s), {} sólido(s).", family.name, family.parameters.len(), family.solids.len())).with_structured(data))
            }
            "inserir" => {
                let name = text(args, "familia").ok_or("Informe 'familia'.")?;
                let type_name = text(args, "tipo").unwrap_or_default();
                let values = values_arg(args)?;
                let x = number(args, "x")?;
                let y = number(args, "y")?;
                let wall = args.get("parede").and_then(Value::as_u64);
                let face = text(args, "face");
                let at = x.zip(y).map(|(x, y)| to_model(x, y));
                let t = number(args, "t")?;
                let rotation = -number(args, "rotacao")?.unwrap_or(0.0);
                let outside = flag(args, "lado_externo");
                self.apply_change(None, |project| {
                    let id = match (face.as_deref(), wall) {
                        (Some("teto"), _) => project.place_family_on_face(&name, &type_name, FaceHost::Ceiling, at.ok_or("Informe x e y.")?, values)?,
                        (Some("piso"), _) => project.place_family_on_face(&name, &type_name, FaceHost::Floor, at.ok_or("Informe x e y.")?, values)?,
                        (Some("parede"), Some(w)) => project.place_family_on_face(&name, &type_name, FaceHost::WallSide { wall: w, outside }, at.ok_or("Informe x e y.")?, values)?,
                        (_, Some(w)) => {
                            let t = match (t, at) {
                                (Some(t), _) => t,
                                (None, Some(p)) => {
                                    let wall = project.walls.iter().find(|x| x.id == w).ok_or("Parede não encontrada.")?;
                                    crate::domain::geometry::nearest_point_on_segment(p, wall.start, wall.end).1
                                }
                                (None, None) => 0.5,
                            };
                            project.place_family_in_wall(&name, &type_name, w, t, values)?
                        }
                        _ => project.place_family(&name, &type_name, at.ok_or("Informe x e y (ou a parede).")?, rotation, values)?,
                    };
                    Ok(Change::new(format!("{name} inserida (instância {id}).")).data(json!({ "id": id })))
                })
            }
            "alterar" => {
                let id = element_id(args, "id")?;
                let values = values_arg(args)?;
                let type_name = text(args, "tipo");
                self.apply_change(Some("A instância já era assim."), |project| {
                    project.set_family_instance(id, type_name, values)?;
                    Ok(Change::new("Instância atualizada: geometria, símbolo, vão na parede e tabela acompanham."))
                })
            }
            "remover" => {
                let id = element_id(args, "id")?;
                self.apply_change(Some("Instância não encontrada."), |project| {
                    project.remove_family_instance(id);
                    Ok(Change::new(format!("Instância {id} removida.")))
                })
            }
            "tabela" => {
                let rows: Vec<Value> = self
                    .project
                    .family_rows()
                    .iter()
                    .map(|r| json!({
                        "id": r.id, "familia": r.family, "tipo": r.type_name, "categoria": r.category.label(),
                        "valores": r.values.iter().map(|(k, v)| (k.clone(), json!(round(*v)))).collect::<serde_json::Map<_, _>>(),
                    }))
                    .collect();
                Ok(ToolOutput::ok(format!("{} instância(s) de família.", rows.len())).with_structured(json!({ "instancias": rows })))
            }
            "conectores" => {
                let id = element_id(args, "id")?;
                let inst = self
                    .project
                    .family_instances
                    .iter()
                    .find(|i| i.id == id)
                    .ok_or("Instância não encontrada.")?;
                let list: Vec<Value> = self
                    .project
                    .instance_connectors(inst)?
                    .iter()
                    .map(|wc| {
                        let c = &wc.placed;
                        json!({
                            "id": c.id,
                            "nome": c.name,
                            "tipo": c.kind.label(),
                            "sistema": c.system.map(|s| s.label()),
                            "dominio": c.domain.map(|d| d.label()),
                            "fluxo": c.flow.label(),
                            "local_mm": c.at_mm.map(|at| [round(at[0]), round(at[1]), round(at[2])]),
                            "mundo_m": wc.position_m.zip(wc.z_m).map(|(p, z)| {
                                let p_ext = super::from_model(p);
                                [round(p_ext.0), round(p_ext.1), round(z)]
                            }),
                            "direcao": wc.direction.map(|d| [d[0], -d[1], d[2]]),
                            "bitola": c.size_mm.map(round),
                            "polos": c.poles,
                            "tensao_v": c.voltage.map(round),
                            "carga_va": c.load_va.map(round),
                            "carga_por_fase_va": (!c.load_va_by_phase.is_empty()).then(|| {
                                c.load_va_by_phase.iter().copied().map(round).collect::<Vec<_>>()
                            }),
                            "fp": c.power_factor.map(|v| (v * 1000.0).round() / 1000.0),
                            "classificacao": (!c.classification.is_empty()).then_some(c.classification.as_str()),
                            "pset_ifc": c.ifc_property_entries().into_iter().collect::<std::collections::BTreeMap<_, _>>(),
                        })
                    })
                    .collect();
                Ok(ToolOutput::ok(format!("{} conector(es).", list.len())).with_structured(json!({ "conectores": list, "posicao": xy(inst.position) })))
            }
            "obj" => {
                let obj = self.project.family_obj(&[])?;
                let path = match text(args, "caminho") {
                    Some(input) => resolve_path(&input, "obj")?,
                    None => unique_path(documents_dir().join(format!("{}-familias.obj", file_stem(&self.project.name)))),
                };
                self.prepare_output(&path)?;
                crate::io::publish::atomic_write(&path, obj.as_bytes())?;
                Ok(ToolOutput::ok(format!("Modelo 3D das famílias salvo em {}", path.display())))
            }
            "salvar_trazof" => {
                let name = text(args, "familia").ok_or("Informe 'familia'.")?;
                let family = self.project.family_definition(&name).ok_or("Família não encontrada.")?;
                let path = match text(args, "caminho") {
                    Some(input) => resolve_path(&input, "trazof")?,
                    None => unique_path(documents_dir().join(format!("{}.trazof", file_stem(&family.name)))),
                };
                self.prepare_output(&path)?;
                crate::io::publish::atomic_write(&path, family.to_trazof()?.as_bytes())?;
                Ok(ToolOutput::ok(format!("Família salva em {}", path.display())))
            }
            "abrir_trazof" => {
                let path = resolve_path(&text(args, "caminho").ok_or("Informe 'caminho' do .trazof.")?, "trazof")?;
                let raw = super::paths::read_bounded_string(&path, super::paths::MAX_MCP_IMPORT_BYTES)?;
                let family = Family::from_trazof(&raw)?;
                let name = family.name.clone();
                self.apply_change(None, |project| {
                    project.families.retain(|f| !f.name.eq_ignore_ascii_case(&family.name));
                    project.families.push(family);
                    let problems = project.sync_family_openings();
                    Ok(Change::new(format!("Família {name} carregada no projeto.{}", if problems.is_empty() { String::new() } else { format!(" Não acompanharam: {}", problems.join("; ")) })))
                })
            }
            "definir" => {
                let raw = args.get("definicao").ok_or("Informe 'definicao': a família em JSON (formato .trazof).")?;
                let family: Family = serde_json::from_value(raw.clone()).map_err(|e| format!("Definição inválida: {e}"))?;
                family.check()?;
                family.evaluate("", &[], Detail::Fine, &|n| self.project.family_definition(n))?;
                let name = family.name.clone();
                self.apply_change(None, |project| {
                    project.families.retain(|f| !f.name.eq_ignore_ascii_case(&family.name));
                    project.families.push(family);
                    project.sync_family_openings();
                    Ok(Change::new(format!("Família {name} definida no projeto.")))
                })
            }
            "parametro" => {
                let name = text(args, "familia").ok_or("Informe 'familia'.")?;
                let param = text(args, "nome").ok_or("Informe 'nome' do parâmetro.")?;
                let formula = text(args, "formula");
                let default = number(args, "valor")?;
                let instance = args.get("instancia").and_then(Value::as_bool);
                let mut family = self.project.family_definition(&name).ok_or("Família não encontrada.")?;
                match family.parameters.iter_mut().find(|p| p.name.eq_ignore_ascii_case(&param)) {
                    Some(p) => {
                        if formula.is_some() || flag(args, "sem_formula") {
                            p.formula = formula.filter(|f| !f.trim().is_empty());
                        }
                        if let Some(v) = default {
                            p.default = v;
                        }
                        if let Some(i) = instance {
                            p.instance = i;
                        }
                    }
                    None => family.parameters.push(FamilyParameter {
                        name: param.clone(),
                        formula,
                        instance: instance.unwrap_or(true),
                        default: default.unwrap_or(0.0),
                    }),
                }
                family.evaluate("", &[], Detail::Fine, &|n| self.project.family_definition(n))?;
                self.apply_change(None, |project| {
                    project.families.retain(|f| !f.name.eq_ignore_ascii_case(&family.name));
                    project.families.push(family);
                    let problems = project.sync_family_openings();
                    Ok(Change::new(format!("Parâmetro {param} atualizado; as instâncias acompanham.{}", if problems.is_empty() { String::new() } else { format!(" Não acompanharam: {}", problems.join("; ")) })))
                })
            }
            "favorito" => {
                let name = text(args, "familia").ok_or("Informe 'familia'.")?;
                self.forbid_in_simulation("a lista de famílias favoritas")?;
                let list = set_favourite(&name, args.get("valor").and_then(Value::as_bool).unwrap_or(true))?;
                Ok(ToolOutput::ok(format!("{} favorita(s).", list.len())).with_structured(json!({ "favoritas": list })))
            }
            _ => Err("Informe 'acao': catalogo, info, inserir, alterar, remover, tabela, conectores, obj, salvar_trazof, abrir_trazof, definir, parametro ou favorito.".to_owned()),
        }
    }
}
