//! The publisher tool (`publicar`, T-20).

use serde_json::{Value, json};

use super::{Change, documents_dir, element_id, file_stem, number, text, to_model};
use crate::{
    app::FloorPlanApp,
    domain::{
        background::CancelToken,
        publishing::{
            ColorMode, DEFAULT_NAMING, PrintSet, PublishFormat, parse_presets_xml, presets_xml,
        },
    },
    io::publish,
    mcp::ToolOutput,
};

impl FloorPlanApp {
    pub(in crate::app::mcp_tools) fn tool_publishing(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "listar".to_owned())
            .to_lowercase();
        match action.as_str() {
            "listar" => {
                let sets: Vec<Value> = self
                    .project
                    .publishing
                    .sets
                    .iter()
                    .map(|set| json!({
                        "id": set.id, "nome": set.name, "pranchas": set.sheets,
                        "formatos": set.formats.iter().map(|f| f.key()).collect::<Vec<_>>(),
                        "nome_arquivo": set.naming, "cor": set.color.key(),
                    }))
                    .collect();
                Ok(ToolOutput::ok(format!("{} conjunto(s) de impressão.", sets.len())).with_structured(json!({
                    "conjuntos": sets,
                    "formatos": PublishFormat::ALL.iter().map(|f| f.key()).collect::<Vec<_>>(),
                    "tokens": ["{NumeroPrancha}", "{CodigoPrancha}", "{NomePrancha}", "{Revisao}", "{Data}", "{Projeto}"],
                })))
            }
            "criar_conjunto" => {
                let formats = args
                    .get("formatos")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .map(|f| f.as_str().and_then(PublishFormat::from_key).ok_or(format!("Formato inválido: {f}.")))
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .transpose()?
                    .unwrap_or_else(|| vec![PublishFormat::Pdf]);
                let sheets: Vec<u64> = args
                    .get("pranchas")
                    .and_then(Value::as_array)
                    .map(|list| list.iter().filter_map(Value::as_u64).collect())
                    .unwrap_or_default();
                let set = PrintSet {
                    id: 0,
                    name: text(args, "nome").ok_or("Informe 'nome' do conjunto.")?,
                    sheets,
                    formats,
                    naming: text(args, "nome_arquivo").unwrap_or_else(|| DEFAULT_NAMING.to_owned()),
                    color: text(args, "cor").and_then(|c| ColorMode::from_key(&c)).unwrap_or_default(),
                };
                self.apply_change(None, |project| {
                    let id = project.publishing.add_set(set)?;
                    Ok(Change::new(format!("Conjunto de impressão {id} criado.")).data(json!({ "id": id })))
                })
            }
            "remover_conjunto" => {
                let id = element_id(args, "id")?;
                self.apply_change(None, |project| {
                    if !project.publishing.remove_set(id) {
                        return Err("Conjunto não encontrado.".to_owned());
                    }
                    Ok(Change::new(format!("Conjunto {id} removido.")))
                })
            }
            "publicar" => {
                let id = element_id(args, "id")?;
                let set = self.project.publishing.sets.iter().find(|s| s.id == id).ok_or("Conjunto não encontrado.")?.clone();
                let folder = match text(args, "pasta") {
                    Some(path) => super::resolve_exact_path(&path)?,
                    None => documents_dir().join(format!("{}-publicacao-{}", file_stem(&self.project.name), publish::file_date())),
                };
                self.forbid_in_simulation(&format!("a pasta {}", folder.display()))?;
                let snapshot = self.project.clone();
                let files = publish::publish(&snapshot, &set, &folder, &publish::file_date(), &CancelToken::new(), &mut |_, _, _| {})?;
                Ok(ToolOutput::ok(format!("{} arquivo(s) publicados em {}", files.len(), folder.display()))
                    .with_structured(json!({ "arquivos": files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>() })))
            }
            "exportar_presets" => {
                let xml = presets_xml(&self.project.publishing.sets);
                let path = match text(args, "caminho") {
                    Some(input) => super::resolve_path(&input, "xml")?,
                    None => super::unique_path(documents_dir().join(format!("{}-conjuntos.xml", file_stem(&self.project.name)))),
                };
                self.prepare_output(&path)?;
                publish::atomic_write(&path, xml.as_bytes())?;
                Ok(ToolOutput::ok(format!("Presets salvos em {}", path.display())))
            }
            "importar_presets" => {
                let input = text(args, "caminho").ok_or("Informe 'caminho' do XML.")?;
                let path = super::resolve_exact_path(&input)?;
                let size = std::fs::metadata(&path).map_err(|e| format!("Não foi possível ler: {e}"))?.len();
                if size > 1024 * 1024 {
                    return Err("Preset grande demais.".to_owned());
                }
                let xml = std::fs::read_to_string(&path).map_err(|e| format!("Não foi possível ler: {e}"))?;
                let sets = parse_presets_xml(&xml)?;
                self.apply_change(None, |project| {
                    let mut count = 0;
                    for set in sets {
                        project.publishing.add_set(set)?;
                        count += 1;
                    }
                    Ok(Change::new(format!("{count} conjunto(s) importados.")))
                })
            }
            "exportar_regiao" => {
                let a = to_model(number(args, "x1")?.ok_or("Informe x1.")?, number(args, "y1")?.ok_or("Informe y1.")?);
                let b = to_model(number(args, "x2")?.ok_or("Informe x2.")?, number(args, "y2")?.ok_or("Informe y2.")?);
                let format = text(args, "formato")
                    .unwrap_or_else(|| "svg".to_owned())
                    .to_lowercase();
                if !matches!(format.as_str(), "svg" | "dxf" | "pdf") {
                    return Err(format!("'formato' deve ser svg, dxf ou pdf, não {format}."));
                }
                let cropped = self.project.cropped_to(a, b);
                let view = crate::io::export::ExportView::for_discipline(
                    &cropped,
                    crate::domain::discipline::Discipline::default(),
                );
                let path = match text(args, "caminho") {
                    Some(input) => super::resolve_path(&input, &format)?,
                    None => super::unique_path(documents_dir().join(format!("{}-regiao.{format}", file_stem(&self.project.name)))),
                };
                self.prepare_output(&path)?;
                match format.as_str() {
                    "svg" => crate::io::export::svg_for_view(&cropped, &view, &path)?,
                    "dxf" => publish::atomic_write(&path, crate::io::dxf::to_dxf_string(&cropped).as_bytes())?,
                    "pdf" => crate::io::export::pdf_for_view(&cropped, &view, &path)?,
                    other => return Err(format!("'formato' deve ser svg, dxf ou pdf, não {other}.")),
                }
                Ok(ToolOutput::ok(format!("Região exportada em {}", path.display())))
            }
            _ => Err("Informe 'acao': listar, criar_conjunto, remover_conjunto, publicar, exportar_presets, importar_presets ou exportar_regiao.".to_owned()),
        }
    }
}
