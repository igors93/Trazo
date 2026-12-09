//! The custom parameters and project information tool (`parametros`, T-17).

use serde_json::{Value, json};

use super::{
    Change, documents_dir, element_id, ensure_parent, file_stem, resolve_path, text, unique_path,
};
use crate::{
    app::FloorPlanApp,
    domain::{
        graphics::StyleCategory,
        parameters::{
            ParamKind, ParamScope, ParameterDef, ProjectInformation, parse_dictionary,
            parse_revit_shared_parameters,
        },
    },
    mcp::ToolOutput,
};

/// Largest dictionary or CSV file read, in bytes.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

fn read_small_file(path: &std::path::Path) -> Result<String, String> {
    let size = std::fs::metadata(path)
        .map_err(|error| format!("Não foi possível ler {}: {error}", path.display()))?
        .len();
    if size > MAX_FILE_BYTES {
        return Err("Arquivo grande demais (mais de 8 MB).".to_owned());
    }
    std::fs::read_to_string(path).map_err(|error| format!("Não foi possível ler: {error}"))
}

impl FloorPlanApp {
    fn output_path(
        &self,
        args: &Value,
        extension: &str,
        suffix: &str,
    ) -> Result<std::path::PathBuf, String> {
        let path = match text(args, "caminho") {
            Some(input) => resolve_path(&input, extension),
            None => unique_path(documents_dir().join(format!(
                "{}{suffix}.{extension}",
                file_stem(&self.project.name)
            ))),
        };
        ensure_parent(&path)?;
        Ok(path)
    }

    pub(in crate::app::mcp_tools) fn tool_parameters(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "listar".to_owned())
            .to_lowercase();
        match action.as_str() {
            "listar" => {
                let definitions: Vec<Value> = self
                    .project
                    .parameters
                    .definitions
                    .iter()
                    .map(|def| {
                        json!({
                            "guid": def.guid,
                            "nome": def.name,
                            "tipo": def.kind.key(),
                            "escopo": match def.scope { ParamScope::Instance => "instancia", ParamScope::Type => "tipo" },
                            "categorias": def.categories.iter().map(|c| c.key()).collect::<Vec<_>>(),
                            "grupo": def.group,
                        })
                    })
                    .collect();
                let info = &self.project.info;
                Ok(ToolOutput::ok(format!("{} parâmetro(s) customizado(s).", definitions.len()))
                    .with_structured(json!({
                        "parametros": definitions,
                        "informacoes_projeto": {
                            "obra": info.work, "cliente": info.client, "endereco": info.address,
                            "processo": info.permit_number, "autor": info.author,
                            "registro": info.registration, "data": info.date, "revisao": info.revision,
                        },
                        "tipos": ParamKind::ALL.iter().map(|k| k.key()).collect::<Vec<_>>(),
                    })))
            }
            "criar" => {
                let name = text(args, "nome").ok_or("Informe 'nome' do parâmetro.")?;
                let kind = text(args, "tipo")
                    .map(|key| ParamKind::from_key(&key).ok_or("'tipo' inválido (texto, inteiro, numero, comprimento, area, volume, angulo, sim_nao)."))
                    .transpose()?
                    .unwrap_or(ParamKind::Text);
                let scope = match text(args, "escopo").as_deref() {
                    None | Some("instancia") => ParamScope::Instance,
                    Some("tipo") => ParamScope::Type,
                    Some(other) => return Err(format!("'escopo' deve ser instancia ou tipo, não {other}.")),
                };
                let categories = match args.get("categorias").and_then(Value::as_array) {
                    Some(list) => list
                        .iter()
                        .map(|value| value.as_str().and_then(StyleCategory::from_key).ok_or(format!("Categoria inválida: {value}.")))
                        .collect::<Result<Vec<_>, _>>()?,
                    None => Vec::new(),
                };
                let def = ParameterDef {
                    guid: text(args, "guid").unwrap_or_default(),
                    name,
                    kind,
                    scope,
                    categories,
                    group: text(args, "grupo").unwrap_or_default(),
                    description: text(args, "descricao").unwrap_or_default(),
                    formula: text(args, "formula").unwrap_or_default(),
                };
                self.apply_change(None, |project| {
                    let name = def.name.clone();
                    let guid = project.parameters.define(def)?;
                    Ok(Change::new(format!("Parâmetro \"{name}\" criado ({guid}); edite-o nas propriedades ou com definir_valor."))
                        .data(json!({ "guid": guid })))
                })
            }
            "remover" => {
                let key = text(args, "guid").or_else(|| text(args, "nome")).ok_or("Informe 'nome' ou 'guid'.")?;
                self.apply_change(None, |project| {
                    let guid = project
                        .parameters
                        .by_guid(&key)
                        .or_else(|| project.parameters.by_name(&key))
                        .map(|def| def.guid.clone())
                        .ok_or("Parâmetro não encontrado.")?;
                    project.parameters.remove(&guid);
                    Ok(Change::new("Parâmetro e seus valores removidos.".to_owned()))
                })
            }
            "definir_valor" => {
                let id = element_id(args, "id")?;
                let element = self.find_element(id)?;
                let name = text(args, "nome").ok_or("Informe 'nome' do parâmetro.")?;
                let value = match args.get("valor") {
                    Some(Value::String(text)) => text.clone(),
                    Some(Value::Number(n)) => n.to_string(),
                    Some(Value::Bool(b)) => if *b { "sim".to_owned() } else { "não".to_owned() },
                    _ => String::new(),
                };
                self.apply_change(Some("O valor já era esse."), |project| {
                    project.set_custom_parameter(element, &name, &value)?;
                    Ok(Change::new(format!("{name} do elemento {id}: {}.", if value.is_empty() { "limpo" } else { value.as_str() })))
                })
            }
            "valores" => {
                let id = element_id(args, "id")?;
                let element = self.find_element(id)?;
                let values: Vec<Value> = self
                    .project
                    .custom_parameters_of(element)
                    .into_iter()
                    .map(|(def, value)| json!({ "nome": def.name, "guid": def.guid, "tipo": def.kind.key(), "valor": value }))
                    .collect();
                Ok(ToolOutput::ok(format!("{} parâmetro(s) valem para o elemento {id}.", values.len()))
                    .with_structured(json!({ "valores": values, "tipo_do_elemento": self.project.element_type_key(element) })))
            }
            "purgar" => self.apply_change(Some("Todos os parâmetros têm valores."), |project| {
                let count = project.parameters.purge_unused();
                Ok(Change::new(format!("{count} parâmetro(s) sem uso removidos.")))
            }),
            "exportar_dicionario" => {
                let json = self.project.parameters.dictionary_json()?;
                let path = self.output_path(args, "trazoparams", "-parametros")?;
                std::fs::write(&path, json).map_err(|error| format!("Não foi possível gravar: {error}"))?;
                Ok(ToolOutput::ok(format!("Dicionário salvo em {}", path.display()))
                    .with_structured(json!({ "caminho": path.display().to_string() })))
            }
            "importar_dicionario" => {
                let input = text(args, "caminho").ok_or("Informe 'caminho' do .trazoparams ou do .txt de parâmetros compartilhados do Revit.")?;
                let path = std::path::PathBuf::from(input.trim());
                let content = read_small_file(&path)?;
                let dictionary = if content.trim_start().starts_with('{') {
                    parse_dictionary(&content)?
                } else {
                    parse_revit_shared_parameters(&content)?
                };
                self.apply_change(Some("O dicionário não trouxe nada novo."), |project| {
                    let summary = project.parameters.merge(&dictionary)?;
                    Ok(Change::new(format!(
                        "{} parâmetro(s) adicionados, {} atualizados, {} ignorados.",
                        summary.added, summary.updated, summary.skipped
                    )))
                })
            }
            "exportar_valores_csv" => {
                let csv = self.project.parameter_values_csv();
                let path = self.output_path(args, "csv", "-valores-parametros")?;
                std::fs::write(&path, csv).map_err(|error| format!("Não foi possível gravar: {error}"))?;
                Ok(ToolOutput::ok(format!("Valores salvos em {}", path.display()))
                    .with_structured(json!({ "caminho": path.display().to_string() })))
            }
            "importar_valores_csv" => {
                let input = text(args, "caminho").ok_or("Informe 'caminho' do CSV.")?;
                let content = read_small_file(std::path::Path::new(input.trim()))?;
                self.apply_change(Some("O CSV não mudou nada."), |project| {
                    let count = project.import_parameter_values_csv(&content)?;
                    Ok(Change::new(format!("{count} valor(es) importados.")))
                })
            }
            "informacoes" => {
                let current = self.project.info.clone();
                let pick = |key: &str, now: &str| text(args, key).unwrap_or_else(|| now.to_owned());
                let info = ProjectInformation {
                    work: pick("obra", &current.work),
                    client: pick("cliente", &current.client),
                    address: pick("endereco", &current.address),
                    permit_number: pick("processo", &current.permit_number),
                    author: pick("autor", &current.author),
                    registration: pick("registro", &current.registration),
                    date: pick("data", &current.date),
                    revision: pick("revisao", &current.revision),
                };
                self.apply_change(Some("As informações já eram essas."), |project| {
                    project.set_project_information(info);
                    Ok(Change::new("Informações do projeto gravadas nos carimbos de todas as pranchas e no memorial.".to_owned()))
                })
            }
            _ => Err("Informe 'acao': listar, criar, remover, definir_valor, valores, purgar, exportar_dicionario, importar_dicionario, exportar_valores_csv, importar_valores_csv ou informacoes.".to_owned()),
        }
    }
}
