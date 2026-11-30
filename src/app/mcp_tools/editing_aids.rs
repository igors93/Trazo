//! Pin, match properties, groups, repeating details and the two-letter
//! shortcuts (`edicao_avancada`, T-21).

use serde_json::{Value, json};

use super::{Change, element_id, number, text, to_model};
use crate::{
    app::FloorPlanApp,
    domain::{editing_aids::DetailSymbol, element::Element},
    mcp::ToolOutput,
};

impl FloorPlanApp {
    fn ids_elements(&self, args: &Value) -> Result<Vec<Element>, String> {
        args.get("ids")
            .and_then(Value::as_array)
            .ok_or("Informe 'ids'.")?
            .iter()
            .map(|value| {
                value
                    .as_u64()
                    .ok_or("'ids' deve conter inteiros.".to_owned())
                    .and_then(|id| self.find_element(id))
            })
            .collect()
    }

    pub(in crate::app::mcp_tools) fn tool_editing_aids(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "atalhos".to_owned())
            .to_lowercase();
        match action.as_str() {
            "fixar" | "soltar" => {
                let elements = self.ids_elements(args)?;
                let pin = action == "fixar";
                self.apply_change(Some("Já estava assim."), |project| {
                    let count = project.set_pinned(&elements, pin);
                    Ok(Change::new(if pin {
                        format!("{count} elemento(s) fixado(s): não se movem nem se apagam.")
                    } else {
                        format!("{count} elemento(s) solto(s).")
                    }))
                })
            }
            "fixados" => {
                let pinned: Vec<Value> = self
                    .project
                    .pinned
                    .iter()
                    .filter(|element| self.project.is_pinned(**element))
                    .map(|element| json!(element.id()))
                    .collect();
                Ok(ToolOutput::ok(format!("{} elemento(s) fixado(s).", pinned.len())).with_structured(json!({ "ids": pinned })))
            }
            "igualar_propriedades" => {
                let source = self.find_element(element_id(args, "origem")?)?;
                let targets = self.ids_elements(args)?;
                self.apply_change(None, |project| {
                    let count = project.match_properties(source, &targets)?;
                    Ok(Change::new(format!("Propriedades igualadas em {count} elemento(s).")))
                })
            }
            "excluir_do_grupo" => {
                let element = self.find_element(element_id(args, "id")?)?;
                self.apply_change(None, |project| {
                    project.exclude_from_group(element)?;
                    Ok(Change::new("Membro excluído do grupo.".to_owned()))
                })
            }
            "detalhe_repetido" => {
                let start = to_model(number(args, "x1")?.ok_or("Informe x1.")?, number(args, "y1")?.ok_or("Informe y1.")?);
                let end = to_model(number(args, "x2")?.ok_or("Informe x2.")?, number(args, "y2")?.ok_or("Informe y2.")?);
                let symbol = match text(args, "simbolo") {
                    Some(key) => DetailSymbol::from_key(&key).ok_or("'simbolo' deve ser tijolo, telha, barra ou sarrafo.")?,
                    None => DetailSymbol::Brick,
                };
                let spacing = number(args, "espacamento")?.unwrap_or(0.20);
                let size = number(args, "tamanho")?.unwrap_or(0.10);
                self.apply_change(None, |project| {
                    let id = project.add_repeating_detail(start, end, symbol, spacing, size)?;
                    Ok(Change::new(format!("Detalhe repetido {id} ({}) criado.", symbol.label())).data(json!({ "id": id })))
                })
            }
            "remover_detalhe_repetido" => {
                let id = element_id(args, "id")?;
                self.apply_change(None, |project| {
                    if !project.remove_repeating_detail(id) {
                        return Err("Detalhe repetido não encontrado.".to_owned());
                    }
                    Ok(Change::new(format!("Detalhe repetido {id} removido.")))
                })
            }
            "atalhos" => {
                let codes: Vec<Value> = self
                    .keymap
                    .iter()
                    .map(|(code, command)| json!({ "codigo": code, "comando": command }))
                    .collect();
                Ok(ToolOutput::ok(format!("{} atalho(s) de 2 letras.", codes.len())).with_structured(json!({
                    "atalhos": codes,
                    "simbolos_detalhe": DetailSymbol::ALL.iter().map(|s| s.label()).collect::<Vec<_>>(),
                })))
            }
            "executar_atalho" => {
                let code = text(args, "codigo").ok_or("Informe 'codigo' (ex.: HH).")?;
                let command = self
                    .keymap
                    .iter()
                    .find(|(c, _)| c.eq_ignore_ascii_case(code.trim()))
                    .map(|(_, command)| command.clone())
                    .ok_or(format!("Atalho {code} não existe."))?;
                self.run_key_command(&command);
                Ok(ToolOutput::ok(self.message.clone()))
            }
            _ => Err("Informe 'acao': fixar, soltar, fixados, igualar_propriedades, excluir_do_grupo, detalhe_repetido, remover_detalhe_repetido, atalhos ou executar_atalho.".to_owned()),
        }
    }
}
