//! Hatch patterns, colours and the paste modes (T-19): `hachuras` and
//! `colar_elementos`.

use serde_json::{Value, json};

use super::{
    Change, documents_dir, element_id, ensure_parent, file_stem, number, resolve_path, text,
    to_model, unique_path,
};
use crate::{
    app::FloorPlanApp,
    domain::{
        colors::{parse_custom_colors, resolve_color, search_colors},
        element::Element,
        hatch::RoomFill,
        pat::{parse_pat, pattern_from_lines, write_pat},
    },
    mcp::ToolOutput,
};

impl FloorPlanApp {
    fn color_arg(&self, args: &Value, key: &str) -> Result<Option<[u8; 3]>, String> {
        match text(args, key) {
            Some(raw) => resolve_color(&raw, &self.project.custom_colors)
                .map(Some)
                .ok_or(format!("Cor \"{raw}\" não encontrada (use #rrggbb, RAL 7035, um nome CSS ou da sua tabela).")),
            None => Ok(None),
        }
    }

    pub(in crate::app::mcp_tools) fn tool_patterns(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "listar".to_owned())
            .to_lowercase();
        match action.as_str() {
            "listar" => {
                let patterns: Vec<Value> = self
                    .project
                    .pat_patterns
                    .iter()
                    .map(|p| json!({ "nome": p.name, "descricao": p.description, "familias": p.families.len() }))
                    .collect();
                Ok(ToolOutput::ok(format!("{} padrão(ões) .pat no projeto.", patterns.len()))
                    .with_structured(json!({ "padroes": patterns })))
            }
            "importar_pat" => {
                let input = text(args, "caminho").ok_or("Informe 'caminho' do arquivo .pat.")?;
                let path = std::path::PathBuf::from(input.trim());
                let size = std::fs::metadata(&path).map_err(|e| format!("Não foi possível ler: {e}"))?.len();
                if size > 4 * 1024 * 1024 {
                    return Err("Arquivo .pat grande demais (mais de 4 MB).".to_owned());
                }
                let raw = std::fs::read(&path).map_err(|e| format!("Não foi possível ler: {e}"))?;
                let content = String::from_utf8_lossy(&raw).into_owned();
                let patterns = parse_pat(&content)?;
                self.apply_change(None, |project| {
                    let count = project.import_pat_patterns(patterns)?;
                    Ok(Change::new(format!("{count} padrão(ões) .pat importados.")))
                })
            }
            "exportar_pat" => {
                if self.project.pat_patterns.is_empty() {
                    return Err("O projeto não tem padrões .pat.".to_owned());
                }
                let content = write_pat(&self.project.pat_patterns);
                let path = match text(args, "caminho") {
                    Some(input) => resolve_path(&input, "pat"),
                    None => unique_path(documents_dir().join(format!("{}-hachuras.pat", file_stem(&self.project.name)))),
                };
                ensure_parent(&path)?;
                std::fs::write(&path, content).map_err(|e| format!("Não foi possível gravar: {e}"))?;
                Ok(ToolOutput::ok(format!("Padrões salvos em {}", path.display()))
                    .with_structured(json!({ "caminho": path.display().to_string() })))
            }
            "criar_de_desenhos" => {
                let name = text(args, "nome").ok_or("Informe 'nome' do padrão.")?;
                let ids: Vec<u64> = args
                    .get("ids")
                    .and_then(Value::as_array)
                    .ok_or("Informe 'ids' das linhas desenhadas que formam o padrão.")?
                    .iter()
                    .filter_map(Value::as_u64)
                    .collect();
                let mut lines = Vec::new();
                for id in &ids {
                    let drawing = self.project.drawing(*id).ok_or(format!("Desenho {id} não encontrado."))?;
                    let outline = drawing.shape.outline();
                    lines.extend(outline.windows(2).map(|pair| (pair[0], pair[1])));
                }
                let low = to_model(
                    number(args, "x1")?.ok_or("Informe x1, y1, x2, y2 do quadro do padrão.")?,
                    number(args, "y1")?.ok_or("Informe y1.")?,
                );
                let high = to_model(
                    number(args, "x2")?.ok_or("Informe x2.")?,
                    number(args, "y2")?.ok_or("Informe y2.")?,
                );
                let (low, high) = (
                    crate::domain::geometry::Point::new(low.x.min(high.x), low.y.min(high.y)),
                    crate::domain::geometry::Point::new(low.x.max(high.x), low.y.max(high.y)),
                );
                let pattern = pattern_from_lines(&name, &lines, low, high)?;
                self.apply_change(None, |project| {
                    project.import_pat_patterns(vec![pattern])?;
                    Ok(Change::new(format!("Padrão \"{name}\" criado a partir de {} linha(s).", lines.len())))
                })
            }
            "hachura_comodo" => {
                let id = element_id(args, "id")?;
                let background = self.color_arg(args, "fundo")?;
                let color = self.color_arg(args, "cor")?.unwrap_or([60, 70, 82]);
                let fill = if super::flag(args, "remover") {
                    None
                } else {
                    Some(RoomFill {
                        background,
                        pattern: text(args, "padrao"),
                        color,
                        scale: number(args, "escala")?.unwrap_or(1.0),
                        angle_deg: number(args, "angulo")?.unwrap_or(0.0),
                    })
                };
                self.apply_change(Some("A hachura já era essa."), |project| {
                    project.set_room_fill(id, fill)?;
                    Ok(Change::new(format!("Hachura do cômodo {id} atualizada (fundo + padrão).")))
                })
            }
            "cores" => {
                let query = text(args, "busca").unwrap_or_default();
                let colors: Vec<Value> = search_colors(&query, &self.project.custom_colors)
                    .iter()
                    .take(200)
                    .map(|c| json!({ "codigo": c.code, "nome": c.name, "hex": c.hex() }))
                    .collect();
                Ok(ToolOutput::ok(format!("{} cor(es).", colors.len())).with_structured(json!({ "cores": colors })))
            }
            "importar_cores" => {
                let input = text(args, "caminho").ok_or("Informe 'caminho' do CSV (nome;#rrggbb).")?;
                let path = std::path::PathBuf::from(input.trim());
                let size = std::fs::metadata(&path).map_err(|e| format!("Não foi possível ler: {e}"))?.len();
                if size > 1024 * 1024 {
                    return Err("Tabela de cores grande demais.".to_owned());
                }
                let content = std::fs::read_to_string(&path).map_err(|e| format!("Não foi possível ler: {e}"))?;
                let colors = parse_custom_colors(&content)?;
                self.apply_change(None, |project| {
                    let count = colors.len();
                    project.custom_colors = colors;
                    Ok(Change::new(format!("{count} cor(es) na tabela do projeto.")))
                })
            }
            _ => Err("Informe 'acao': listar, importar_pat, exportar_pat, criar_de_desenhos, hachura_comodo, cores ou importar_cores.".to_owned()),
        }
    }

    /// `colar_elementos`: copies `ids` and pastes them in one of the modes.
    pub(in crate::app::mcp_tools) fn tool_paste(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let ids: Vec<u64> = args
            .get("ids")
            .and_then(Value::as_array)
            .ok_or("Informe 'ids' dos elementos a copiar.")?
            .iter()
            .filter_map(Value::as_u64)
            .collect();
        let elements: Vec<Element> = ids
            .iter()
            .map(|id| self.find_element(*id))
            .collect::<Result<_, _>>()?;
        let fragment = self.project.fragment(&elements);
        if fragment.is_empty() {
            return Err("Nada a copiar (o terreno não se copia).".to_owned());
        }
        let mode = text(args, "modo").unwrap_or_else(|| "mesmo_lugar".to_owned());
        let floors: Vec<u64> = match mode.as_str() {
            "pavimentos" | "pavimento_clicado" => args
                .get("pavimentos")
                .and_then(Value::as_array)
                .ok_or("Informe 'pavimentos': ids dos pavimentos.")?
                .iter()
                .filter_map(Value::as_u64)
                .collect(),
            "vistas" => {
                let views: Vec<u64> = args
                    .get("vistas")
                    .and_then(Value::as_array)
                    .ok_or("Informe 'vistas': ids das vistas de planta.")?
                    .iter()
                    .filter_map(Value::as_u64)
                    .collect();
                let mut floors: Vec<u64> = views
                    .iter()
                    .filter_map(|id| self.project.graphics.view(*id))
                    .filter_map(|view| view.floor_id)
                    .collect();
                floors.sort_unstable();
                floors.dedup();
                floors
            }
            _ => Vec::new(),
        };
        let delta = match mode.as_str() {
            "mesmo_lugar" => crate::domain::geometry::Point::new(0.0, 0.0),
            "deslocar" => to_model(
                number(args, "dx")?.unwrap_or(1.0),
                number(args, "dy")?.unwrap_or(-1.0),
            ),
            "pavimentos" | "pavimento_clicado" | "vistas" => {
                crate::domain::geometry::Point::new(0.0, 0.0)
            }
            other => {
                return Err(format!(
                    "'modo' deve ser mesmo_lugar, deslocar, pavimentos, vistas ou pavimento_clicado, não {other}."
                ));
            }
        };
        self.apply_change(None, |project| {
            let placed =
                fragment.transformed(&crate::domain::transform::Transform::Translate(delta))?;
            let count = if floors.is_empty() {
                project.insert_fragment(&placed)?.len()
            } else {
                project.paste_on_floors(&placed, &floors)?
            };
            Ok(Change::new(format!(
                "{count} elemento(s) colados{}.",
                if floors.is_empty() {
                    String::new()
                } else {
                    format!(" em {} pavimento(s)", floors.len())
                }
            )))
        })
    }
}
