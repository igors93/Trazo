//! Arguments the tool runner reads for every tool, before the tool sees
//! its own (plan P2):
//!
//! - `chave_idempotencia`: a retry after a lost answer gets the original
//!   answer back instead of applying the edit again. The key is bound to
//!   the tool, its arguments and the project; reusing it for another call
//!   is refused.
//! - `compacto`: a lean answer, without null fields nor the comparison's
//!   coverage list, so each step reads only what it needs.

use std::collections::VecDeque;

use serde_json::{Value, json};

use crate::mcp::ToolOutput;

/// How many answers are kept for retries.
const KEPT: usize = 64;
const KEY_MAX: usize = 128;

/// One answer kept under its key.
#[derive(Clone, Debug)]
struct Kept {
    key: String,
    tool: String,
    args: Value,
    project: u64,
    output: ToolOutput,
}

/// The answers kept for retries, the newest last.
#[derive(Debug, Default)]
pub(in crate::app) struct IdempotencyLog {
    kept: VecDeque<Kept>,
}

/// What a retry with a key finds.
pub(super) enum Retry {
    /// Nothing under the key: run the call.
    New,
    /// The same call ran: its answer.
    Same(ToolOutput),
    /// The key went to another call.
    Reused { tool: String },
}

impl IdempotencyLog {
    pub(super) fn check(&self, key: &str, tool: &str, args: &Value, project: u64) -> Retry {
        match self.kept.iter().find(|kept| kept.key == key) {
            None => Retry::New,
            Some(kept) if kept.tool == tool && kept.args == *args && kept.project == project => {
                Retry::Same(kept.output.clone())
            }
            Some(kept) => Retry::Reused {
                tool: kept.tool.clone(),
            },
        }
    }

    pub(super) fn keep(
        &mut self,
        key: String,
        tool: &str,
        args: Value,
        project: u64,
        output: ToolOutput,
    ) {
        self.kept.retain(|kept| kept.key != key);
        self.kept.push_back(Kept {
            key,
            tool: tool.to_owned(),
            args,
            project,
            output,
        });
        while self.kept.len() > KEPT {
            self.kept.pop_front();
        }
    }
}

/// The idempotency key of a call and its arguments without it; an error
/// answer when the key is not a short text.
pub(super) fn split_key(args: &Value) -> Result<(Value, Option<String>), ToolOutput> {
    let mut args = args.clone();
    let Some(map) = args.as_object_mut() else {
        return Ok((args, None));
    };
    let key = match map.remove("chave_idempotencia") {
        None | Some(Value::Null) => None,
        Some(Value::String(key))
            if !key.trim().is_empty() && key.trim().chars().count() <= KEY_MAX =>
        {
            Some(key.trim().to_owned())
        }
        Some(other) => {
            let message =
                format!("'chave_idempotencia' deve ser um texto de 1 a {KEY_MAX} caracteres.");
            return Err(ToolOutput::error(message.clone()).with_structured(json!({
                "estado": "recusado",
                "aplicado": false,
                "erro": {
                    "codigo": "valor_invalido",
                    "mensagem": message,
                    "campo": "chave_idempotencia",
                    "detalhes": { "recebido": other },
                },
            })));
        }
    };
    Ok((args, key))
}

/// The answer of a key reused for another call.
pub(super) fn reused(key: &str, tool: &str) -> ToolOutput {
    let message = format!(
        "A chave_idempotencia '{key}' já foi usada com outra chamada ({tool}); nada foi feito. Use uma chave nova para cada edição."
    );
    ToolOutput::error(message.clone()).with_structured(json!({
        "estado": "conflito",
        "aplicado": false,
        "erro": {
            "codigo": "chave_reutilizada",
            "mensagem": message,
            "campo": "chave_idempotencia",
            "detalhes": { "ferramenta_original": tool },
        },
    }))
}

/// A kept answer given again, saying so.
pub(super) fn repeated(mut output: ToolOutput) -> ToolOutput {
    output.text = format!(
        "Repetição (chave_idempotencia): esta é a resposta original; nada foi aplicado de novo.\n{}",
        output.text
    );
    if let Some(Value::Object(map)) = output.structured.as_mut() {
        map.insert("repetido".to_owned(), Value::Bool(true));
    }
    output
}

/// Drops null fields at every level.
pub(in crate::app) fn without_nulls(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|_, value| !value.is_null());
            map.values_mut().for_each(without_nulls);
        }
        Value::Array(items) => items.iter_mut().for_each(without_nulls),
        _ => {}
    }
}

/// The lean form of an answer: no null fields, no coverage list.
pub(super) fn compact(output: &mut ToolOutput) {
    if let Some(structured) = output.structured.as_mut() {
        if let Value::Object(map) = structured {
            map.remove("cobertura");
            if let Some(Value::Object(simulated)) = map.get_mut("alteracoes_simuladas") {
                simulated.remove("cobertura");
            }
        }
        without_nulls(structured);
    }
}
