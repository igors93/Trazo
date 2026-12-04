//! JSON-RPC request parsing and response encoding for MCP transports.

use serde_json::{Value, json};

const MAX_BATCH_MESSAGES: usize = 64;

/// Handles a method and its parameters, returning a JSON result or an error code and message.
pub type MethodHandler<'a> = dyn FnMut(&str, &Value) -> Result<Value, (i64, String)> + 'a;

/// Answers a single JSON-RPC message or a batch. Returns `None` when no response is needed.
pub fn handle_text(text: &str, dispatch: &mut MethodHandler) -> Option<String> {
    let parsed: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => {
            return Some(
                error_response(Value::Null, -32700, &format!("JSON inválido: {error}")).to_string(),
            );
        }
    };
    match parsed {
        Value::Array(messages) if messages.is_empty() => {
            Some(error_response(Value::Null, -32600, "Lote vazio").to_string())
        }
        Value::Array(messages) if messages.len() > MAX_BATCH_MESSAGES => Some(
            error_response(
                Value::Null,
                -32600,
                &format!("Lote excede o limite de {MAX_BATCH_MESSAGES} mensagens."),
            )
            .to_string(),
        ),
        Value::Array(messages) => {
            let responses: Vec<Value> = messages
                .iter()
                .filter_map(|message| handle_message(message, dispatch))
                .collect();
            (!responses.is_empty()).then(|| Value::Array(responses).to_string())
        }
        message => handle_message(&message, dispatch).map(|response| response.to_string()),
    }
}

/// Answers one JSON-RPC message. Notifications and incoming responses are ignored.
pub fn handle_message(message: &Value, dispatch: &mut MethodHandler) -> Option<Value> {
    let Some(object) = message.as_object() else {
        return Some(error_response(
            Value::Null,
            -32600,
            "Mensagem JSON-RPC inválida",
        ));
    };
    let id = object.get("id").cloned().filter(|id| !id.is_null());
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        let is_response = object.contains_key("result") || object.contains_key("error");
        return id
            .filter(|_| !is_response)
            .map(|id| error_response(id, -32600, "Falta o método"));
    };
    let id = id?;
    let params = object.get("params").cloned().unwrap_or_else(|| json!({}));
    Some(match dispatch(method, &params) {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => error_response(id, code, &message),
    })
}

/// Creates a JSON-RPC error response for a request or a transport error.
pub fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_batches_and_bad_json_are_handled() {
        let mut dispatch = |method: &str, params: &Value| {
            assert_eq!(method, "ping");
            assert_eq!(params, &json!({}));
            Ok(json!({}))
        };
        assert_eq!(
            handle_text(
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
                &mut dispatch,
            ),
            None
        );
        let batch = handle_text(
            r#"[{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","method":"notifications/initialized"}]"#,
            &mut dispatch,
        )
        .unwrap();
        let batch: Value = serde_json::from_str(&batch).unwrap();
        assert_eq!(batch, json!([{ "jsonrpc": "2.0", "id": 1, "result": {} }]));
        let bad: Value =
            serde_json::from_str(&handle_text("{oops", &mut dispatch).unwrap()).unwrap();
        assert_eq!(bad["error"]["code"], -32700);
    }

    #[test]
    fn oversized_json_rpc_batch_is_rejected() {
        let batch: Vec<Value> = (0..=MAX_BATCH_MESSAGES)
            .map(|i| json!({ "jsonrpc": "2.0", "id": i, "method": "ping" }))
            .collect();
        let raw = Value::Array(batch).to_string();
        let reply = handle_text(&raw, &mut |_, _| panic!("must not execute")).unwrap();
        let parsed: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(parsed["error"]["code"], -32600);
    }
}
