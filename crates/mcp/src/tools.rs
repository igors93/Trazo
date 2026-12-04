//! MCP tool calls and their results, with no dependency on the host application.

use base64::Engine as _;
use serde_json::{Value, json};

/// Runs a tool by name with its arguments and returns the `CallToolResult`.
pub type ToolRunner<'a> = dyn FnMut(&str, &Value) -> Value + 'a;

/// Validates MCP tool call parameters, then passes the request to the host's runner.
pub fn call_tool(
    params: &Value,
    is_known: impl FnOnce(&str) -> bool,
    run: &mut ToolRunner,
) -> Result<Value, (i64, String)> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or((-32602, "Falta o nome da ferramenta".to_owned()))?;
    if !is_known(name) {
        return Err((-32602, format!("Ferramenta desconhecida: {name}")));
    }
    let arguments = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(arguments) if arguments.is_object() => arguments.clone(),
        Some(_) => return Err((-32602, "Os argumentos devem ser um objeto JSON".to_owned())),
    };
    Ok(run(name, &arguments))
}

/// Text for the assistant, with optional structured data and a PNG image.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolOutput {
    pub text: String,
    pub structured: Option<Value>,
    pub image_png: Option<Vec<u8>>,
    pub is_error: bool,
}

impl ToolOutput {
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Default::default()
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: true,
            ..Default::default()
        }
    }

    pub fn with_structured(mut self, value: Value) -> Self {
        self.structured = Some(value);
        self
    }

    pub fn with_image(mut self, png: Vec<u8>) -> Self {
        self.image_png = Some(png);
        self
    }

    /// The MCP `CallToolResult` for this output.
    pub fn to_result(&self) -> Value {
        let mut content = Vec::new();
        if let Some(png) = &self.image_png {
            content.push(json!({
                "type": "image",
                "data": base64::engine::general_purpose::STANDARD.encode(png),
                "mimeType": "image/png",
            }));
        }
        content.push(json!({ "type": "text", "text": self.text }));
        let mut result = json!({ "content": content, "isError": self.is_error });
        if let Some(structured) = self.structured.as_ref().filter(|value| value.is_object()) {
            result["structuredContent"] = structured.clone();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_output_becomes_an_mcp_result() {
        let result = ToolOutput::ok("feito")
            .with_structured(json!({ "id": 3 }))
            .with_image(vec![1, 2, 3])
            .to_result();
        assert_eq!(result["isError"], false);
        assert_eq!(result["content"][0]["type"], "image");
        assert_eq!(result["content"][0]["data"], "AQID");
        assert_eq!(result["content"][1]["text"], "feito");
        assert_eq!(result["structuredContent"]["id"], 3);

        let error = ToolOutput::error("falhou").to_result();
        assert_eq!(error["isError"], true);
        assert!(error.get("structuredContent").is_none());
    }
}
