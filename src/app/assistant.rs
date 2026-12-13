//! Embedded in-app AI Assistant chat panel (Phase 6.1 / ROADMAP T-49).
//!
//! Supports:
//! - **Local Deterministic Mode**: runs Trazo's own MCP inspection, compliance, clash,
//!   budget, and explicit `/tool <nome> <json>` commands offline with zero external API keys.
//! - **User-Provided API Credentials** (OpenAI-compatible / Ollama / LM Studio / OpenRouter
//!   and Anthropic Claude): sends the recent conversation alongside live deterministic
//!   project context on a background thread without blocking the UI. API keys stay strictly
//!   in session memory and are never persisted into `.trazo` project files.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use eframe::egui::{self, Color32, Margin, RichText, Stroke};
use serde_json::{Value, json};

use super::ui::widgets::{primary_button, secondary_button};
use super::{FloorPlanApp, theme::*};

/// Backend provider for the embedded chat panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AssistantProvider {
    /// Offline deterministic command & `/tool` runner (works immediately with no API key).
    #[default]
    LocalDeterministic,
    /// Any OpenAI-compatible `/v1/chat/completions` endpoint (OpenAI, Ollama, LM Studio, OpenRouter).
    OpenAiCompatible,
    /// Anthropic Messages API (`https://api.anthropic.com/v1/messages`).
    Anthropic,
}

impl AssistantProvider {
    pub const ALL: [Self; 3] = [
        Self::LocalDeterministic,
        Self::OpenAiCompatible,
        Self::Anthropic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::LocalDeterministic => "Local Trazo (offline / MCP)",
            Self::OpenAiCompatible => "OpenAI / Ollama / Compatível",
            Self::Anthropic => "Anthropic Claude",
        }
    }

    pub fn default_endpoint(self) -> &'static str {
        match self {
            Self::LocalDeterministic => "",
            Self::OpenAiCompatible => "http://127.0.0.1:11434/v1/chat/completions",
            Self::Anthropic => "https://api.anthropic.com/v1/messages",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::LocalDeterministic => "trazo-local",
            Self::OpenAiCompatible => "gpt-4o-mini",
            Self::Anthropic => "claude-3-5-sonnet-latest",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatRole {
    User,
    Assistant,
    System,
}

#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
}

/// A tool the remote model asked Trazo to run.
#[derive(Clone, Debug, PartialEq)]
struct ToolCall {
    id: String,
    name: String,
    /// The arguments as sent: a JSON object, or the raw text when the model
    /// sent something that does not parse as one.
    arguments: Value,
}

impl ToolCall {
    /// The arguments as the OpenAI format carries them: JSON text.
    fn arguments_text(&self) -> String {
        match &self.arguments {
            Value::String(raw) => raw.clone(),
            other => other.to_string(),
        }
    }
}

/// What Trazo answered to one tool call.
#[derive(Clone, Debug, PartialEq)]
struct ToolResult {
    call_id: String,
    content: String,
    is_error: bool,
}

/// One turn of the conversation as the remote model sees it.
#[derive(Clone, Debug, PartialEq)]
enum Turn {
    User(String),
    Assistant { text: String, calls: Vec<ToolCall> },
    ToolResults(Vec<ToolResult>),
}

impl Turn {
    /// How many characters the turn weighs in the history budget.
    fn weight(&self) -> usize {
        match self {
            Self::User(text) => text.chars().count(),
            Self::Assistant { text, calls } => {
                text.chars().count()
                    + calls
                        .iter()
                        .map(|call| call.name.len() + call.arguments_text().len())
                        .sum::<usize>()
            }
            Self::ToolResults(results) => results.iter().map(|r| r.content.chars().count()).sum(),
        }
    }
}

/// What a remote model answered: text, tool calls, or both.
#[derive(Clone, Debug, Default, PartialEq)]
struct RemoteReply {
    text: String,
    calls: Vec<ToolCall>,
}

/// How much of the conversation goes with each request, in characters.
const HISTORY_MAX_CHARS: usize = 24_000;
/// How many rounds of tool calls one message may start before Trazo stops
/// and hands the conversation back to the person.
const MAX_TOOL_ROUNDS: usize = 8;
/// How much of one tool's answer goes back to the model, in characters.
const TOOL_RESULT_MAX_CHARS: usize = 16_000;

/// The latest turns that fit `max_chars` (the newest always goes), starting
/// at a person's turn so every provider sees a conversation that opens with
/// the person, and a tool call is never sent without its result.
fn recent_turns(turns: &[Turn], max_chars: usize) -> &[Turn] {
    let mut start = turns.len();
    let mut used = 0usize;
    while let Some(turn) = start.checked_sub(1).and_then(|i| turns.get(i)) {
        let len = turn.weight();
        if used + len > max_chars && start < turns.len() {
            break;
        }
        used += len;
        start -= 1;
    }
    while turns
        .get(start)
        .is_some_and(|turn| !matches!(turn, Turn::User(_)))
    {
        start += 1;
    }
    turns.get(start..).unwrap_or_default()
}

/// The request body for `provider`: the system context, the turns and the
/// tools the model may call (MCP definitions from `tools/list`).
fn request_body(
    provider: AssistantProvider,
    model: &str,
    system: &str,
    turns: &[Turn],
    tools: &[Value],
) -> Value {
    match provider {
        AssistantProvider::Anthropic => {
            let messages: Vec<Value> = turns
                .iter()
                .map(|turn| match turn {
                    Turn::User(text) => json!({ "role": "user", "content": text }),
                    Turn::Assistant { text, calls } if calls.is_empty() => {
                        json!({ "role": "assistant", "content": text })
                    }
                    Turn::Assistant { text, calls } => {
                        let mut blocks: Vec<Value> = Vec::new();
                        if !text.is_empty() {
                            blocks.push(json!({ "type": "text", "text": text }));
                        }
                        blocks.extend(calls.iter().map(|call| {
                            let input = if call.arguments.is_object() {
                                call.arguments.clone()
                            } else {
                                json!({})
                            };
                            json!({ "type": "tool_use", "id": call.id, "name": call.name, "input": input })
                        }));
                        json!({ "role": "assistant", "content": blocks })
                    }
                    Turn::ToolResults(results) => json!({
                        "role": "user",
                        "content": results
                            .iter()
                            .map(|r| json!({
                                "type": "tool_result",
                                "tool_use_id": r.call_id,
                                "content": r.content,
                                "is_error": r.is_error,
                            }))
                            .collect::<Vec<_>>(),
                    }),
                })
                .collect();
            let mut body = json!({
                "model": model.trim(),
                "max_tokens": 2048,
                "system": system,
                "messages": messages,
            });
            if !tools.is_empty() {
                body["tools"] = tools
                    .iter()
                    .map(|tool| {
                        json!({
                            "name": tool["name"],
                            "description": tool["description"],
                            "input_schema": tool["inputSchema"],
                        })
                    })
                    .collect();
            }
            body
        }
        _ => {
            let mut messages = vec![json!({ "role": "system", "content": system })];
            for turn in turns {
                match turn {
                    Turn::User(text) => messages.push(json!({ "role": "user", "content": text })),
                    Turn::Assistant { text, calls } if calls.is_empty() => {
                        messages.push(json!({ "role": "assistant", "content": text }));
                    }
                    Turn::Assistant { text, calls } => messages.push(json!({
                        "role": "assistant",
                        "content": if text.is_empty() { Value::Null } else { json!(text) },
                        "tool_calls": calls
                            .iter()
                            .map(|call| json!({
                                "id": call.id,
                                "type": "function",
                                "function": { "name": call.name, "arguments": call.arguments_text() },
                            }))
                            .collect::<Vec<_>>(),
                    })),
                    Turn::ToolResults(results) => messages.extend(results.iter().map(|r| {
                        json!({ "role": "tool", "tool_call_id": r.call_id, "content": r.content })
                    })),
                }
            }
            let mut body = json!({ "model": model.trim(), "messages": messages });
            if !tools.is_empty() {
                body["tools"] = tools
                    .iter()
                    .map(|tool| {
                        json!({
                            "type": "function",
                            "function": {
                                "name": tool["name"],
                                "description": tool["description"],
                                "parameters": tool["inputSchema"],
                            },
                        })
                    })
                    .collect();
            }
            body
        }
    }
}

/// Reads a provider's answer: its text and the tools it asks to run, in the
/// OpenAI (`choices[0].message`) or Anthropic (`content` blocks) format.
fn parse_reply(body: &Value) -> Result<RemoteReply, String> {
    if let Some(err_msg) = api_error_message(body) {
        return Err(format!("Erro da API: {err_msg}"));
    }
    let reply = if let Some(message) = body.pointer("/choices/0/message") {
        let calls = message
            .get("tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(index, call)| {
                let function = call.get("function")?;
                let name = function.get("name")?.as_str()?.to_owned();
                let arguments = match function.get("arguments") {
                    Some(Value::String(raw)) if raw.trim().is_empty() => json!({}),
                    Some(Value::String(raw)) => {
                        serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.clone()))
                    }
                    Some(other) => other.clone(),
                    None => json!({}),
                };
                let id = call
                    .get("id")
                    .and_then(Value::as_str)
                    .map_or_else(|| format!("call_{index}"), str::to_owned);
                Some(ToolCall {
                    id,
                    name,
                    arguments,
                })
            })
            .collect();
        RemoteReply {
            text: message
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned(),
            calls,
        }
    } else if let Some(blocks) = body.get("content").and_then(Value::as_array) {
        let mut texts: Vec<&str> = Vec::new();
        let mut calls = Vec::new();
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => texts.extend(block.get("text").and_then(Value::as_str)),
                Some("tool_use") => {
                    if let (Some(id), Some(name)) = (
                        block.get("id").and_then(Value::as_str),
                        block.get("name").and_then(Value::as_str),
                    ) {
                        calls.push(ToolCall {
                            id: id.to_owned(),
                            name: name.to_owned(),
                            arguments: block.get("input").cloned().unwrap_or_else(|| json!({})),
                        });
                    }
                }
                _ => {}
            }
        }
        RemoteReply {
            text: texts.join("\n\n").trim().to_owned(),
            calls,
        }
    } else {
        return Err("A API respondeu sem conteúdo reconhecível.".to_owned());
    };
    if reply.text.is_empty() && reply.calls.is_empty() {
        return Err("A API respondeu sem texto nem chamadas de ferramenta.".to_owned());
    }
    Ok(reply)
}

/// The built-in assistant's own tool: the rest of an answer cut to fit.
const READ_REST: &str = "ler_resultado";

/// How many cut answers are kept for `ler_resultado`.
const KEPT_RESULTS: usize = 16;

/// What goes back to the model for one tool's answer: its text and its
/// structured data as compact JSON, without null fields (plan P2).
fn tool_result_content(output: &crate::mcp::ToolOutput) -> String {
    let mut content = output.text.clone();
    if let Some(structured) = &output.structured {
        let mut lean = structured.clone();
        super::mcp_tools::drop_nulls(&mut lean);
        content.push('\n');
        content.push_str(&lean.to_string());
    }
    content
}

/// The definition of `ler_resultado`, offered to remote models next to
/// the MCP tools.
fn read_rest_tool() -> Value {
    json!({
        "name": READ_REST,
        "title": "Ler o resto de um resultado",
        "description": "Lê um trecho de um resultado de ferramenta que veio cortado por ser grande demais: passe a 'referencia' e o 'inicio' que o corte indicou. Prefira pedir menos dados (secoes, filtros, compacto) quando der.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "referencia": { "type": "string", "description": "A referência do resultado cortado, como r3." },
                "inicio": { "type": "integer", "minimum": 0, "description": "O primeiro caractere a ler." },
                "tamanho": { "type": "integer", "minimum": 1, "maximum": TOOL_RESULT_MAX_CHARS, "description": "Quantos caracteres ler (padrão e máximo 16000)." },
            },
            "required": ["referencia"],
        },
        "annotations": { "title": "Ler o resto de um resultado", "readOnlyHint": true, "destructiveHint": false, "openWorldHint": false },
    })
}

/// Session-only configuration & conversation history for the embedded assistant dock.
pub struct AssistantState {
    pub provider: AssistantProvider,
    pub endpoint: String,
    pub model: String,
    /// Kept strictly in RAM; never saved to `.trazo` files.
    pub api_key: String,
    pub input: String,
    pub messages: Vec<ChatMessage>,
    pub show_settings: bool,
    /// What the remote model has been told and has answered, sent back with
    /// each request so it can follow the conversation.
    transcript: Vec<Turn>,
    /// Tool answers too long for the model's context, whole, by reference,
    /// for `ler_resultado`.
    kept_results: std::collections::VecDeque<(String, String)>,
    /// References handed out so far.
    kept_count: u64,
    /// Rounds of tool calls the current message has started.
    tool_rounds: usize,
    pending: Option<mpsc::Receiver<Result<RemoteReply, String>>>,
}

impl Default for AssistantState {
    fn default() -> Self {
        Self {
            provider: AssistantProvider::LocalDeterministic,
            endpoint: AssistantProvider::OpenAiCompatible
                .default_endpoint()
                .to_owned(),
            model: AssistantProvider::OpenAiCompatible
                .default_model()
                .to_owned(),
            api_key: String::new(),
            input: String::new(),
            messages: vec![ChatMessage {
                role: ChatRole::System,
                content: "Assistente Trazo pronto. Digite um comando (ex.: resumo, revisar, colisoes, normas, orcamento, guia ou /tool obter_planta {}) ou configure sua própria chave API (OpenAI / Ollama / Anthropic).".to_owned(),
            }],
            show_settings: false,
            transcript: Vec::new(),
            kept_results: std::collections::VecDeque::new(),
            kept_count: 0,
            tool_rounds: 0,
            pending: None,
        }
    }
}

impl AssistantState {
    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
    }

    /// `content` cut to the model's share of context; the whole answer is
    /// kept under a reference `ler_resultado` reads the rest from.
    fn fit_result(&mut self, content: String) -> String {
        let total = content.chars().count();
        if total <= TOOL_RESULT_MAX_CHARS {
            return content;
        }
        self.kept_count += 1;
        let reference = format!("r{}", self.kept_count);
        let first: String = content.chars().take(TOOL_RESULT_MAX_CHARS).collect();
        self.kept_results.push_back((reference.clone(), content));
        while self.kept_results.len() > KEPT_RESULTS {
            self.kept_results.pop_front();
        }
        format!(
            "{first} … (resultado cortado: {TOOL_RESULT_MAX_CHARS} de {total} caracteres; para o resto chame {READ_REST} com referencia='{reference}' e inicio={TOOL_RESULT_MAX_CHARS})"
        )
    }

    /// `ler_resultado`: a stretch of a kept answer, and whether the call
    /// was wrong.
    fn read_rest(&self, args: &Value) -> (String, bool) {
        let Some(reference) = args.get("referencia").and_then(Value::as_str) else {
            return ("Informe 'referencia', como r3.".to_owned(), true);
        };
        let Some((_, content)) = self.kept_results.iter().find(|(r, _)| r == reference) else {
            return (
                format!(
                    "O resultado '{reference}' não está mais guardado; chame a ferramenta de novo, pedindo menos dados."
                ),
                true,
            );
        };
        let start = args.get("inicio").and_then(Value::as_u64).unwrap_or(0) as usize;
        let size = args
            .get("tamanho")
            .and_then(Value::as_u64)
            .map_or(TOOL_RESULT_MAX_CHARS, |size| {
                (size as usize).clamp(1, TOOL_RESULT_MAX_CHARS)
            });
        let total = content.chars().count();
        if start >= total {
            return (
                format!("O resultado '{reference}' tem {total} caracteres; 'inicio' passa do fim."),
                true,
            );
        }
        let piece: String = content.chars().skip(start).take(size).collect();
        let end = start + piece.chars().count();
        let mut answer = format!("[{reference}: caracteres {start} a {end} de {total}]\n{piece}");
        if end < total {
            answer.push_str(&format!(" … (continua: inicio={end})"));
        }
        (answer, false)
    }
}

/// Parses a local slash/natural command into `(mcp_tool_name, args_json)`.
pub fn resolve_local_command(prompt: &str) -> Option<(String, Value)> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("/tool ") {
        let mut parts = rest.trim().splitn(2, char::is_whitespace);
        let name = parts.next()?.trim().to_owned();
        let raw_args = parts.next().map(str::trim).unwrap_or("{}");
        let args = serde_json::from_str::<Value>(raw_args).unwrap_or_else(|_| json!({}));
        return Some((name, args));
    }
    let low = trimmed.to_lowercase();
    if low.contains("colis") || low.contains("clash") || low.contains("interfer") {
        Some(("detectar_colisoes".to_owned(), json!({})))
    } else if low.contains("revis") || low.contains("seguran") || low.contains("semafor") {
        Some(("revisar_projeto".to_owned(), json!({})))
    } else if low.contains("guia") || low.contains("obra") {
        Some(("guia_de_obra".to_owned(), json!({})))
    } else if low.contains("norma") || low.contains("codigo") || low.contains("código") {
        Some(("verificar_normas".to_owned(), json!({})))
    } else if low.contains("orcament") || low.contains("orçament") || low.contains("custo") {
        Some(("plano_obra".to_owned(), json!({ "acao": "orcamento" })))
    } else if low.contains("resumo")
        || low.contains("planta")
        || low.contains("area")
        || low.contains("área")
    {
        Some(("obter_planta".to_owned(), json!({})))
    } else {
        None
    }
}

/// Performs an HTTP POST request to an external LLM provider on a background thread.
/// Uses direct `TcpStream` for local `http://` endpoints (Ollama / LM Studio) and
/// falls back to the system `curl` binary for `https://` endpoints (zero extra TLS crates).
fn call_remote_llm(
    provider: AssistantProvider,
    endpoint: &str,
    model: &str,
    api_key: &str,
    system_context: &str,
    turns: &[Turn],
    tools: &[Value],
) -> Result<RemoteReply, String> {
    let endpoint = endpoint.trim();
    if endpoint.is_empty() {
        return Err("Informe a URL do endpoint nas configurações do assistente.".to_owned());
    }
    let body = request_body(provider, model, system_context, turns, tools);
    let payload = serde_json::to_string(&body).map_err(|e| e.to_string())?;

    let raw_response = if let Some(rest) = endpoint.strip_prefix("http://") {
        post_plain_http(rest, provider, api_key, &payload)?
    } else if endpoint.starts_with("https://") {
        post_via_curl(endpoint, provider, api_key, &payload)?
    } else {
        return Err("A URL do endpoint deve começar com http:// ou https://.".to_owned());
    };

    let parsed: Value = serde_json::from_str(&raw_response).map_err(|e| {
        format!(
            "Resposta inválida da API ({e}): {}",
            raw_response.chars().take(240).collect::<String>()
        )
    })?;

    parse_reply(&parsed)
}

/// The error a provider reports in its body: `{"error": {"message": …}}`
/// (OpenAI, Anthropic) or `{"error": "…"}` (Ollama's native API).
fn api_error_message(body: &Value) -> Option<&str> {
    body.pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| body.get("error").and_then(Value::as_str))
}

/// Reads an HTTP/1.x response: the status code and the body, decoded from
/// `Transfer-Encoding: chunked` or cut at `Content-Length` when given.
fn parse_http_response(raw: &[u8]) -> Result<(u16, String), String> {
    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("Resposta HTTP sem cabeçalhos completos.")?;
    let head = String::from_utf8_lossy(raw.get(..header_end).unwrap_or_default());
    let rest = raw.get(header_end + 4..).unwrap_or_default();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or("Linha de status HTTP inválida.")?;
    let mut chunked = false;
    let mut length: Option<usize> = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
        if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        } else if name == "content-length" {
            length = value.parse().ok();
        }
    }
    let body = if chunked {
        decode_chunked(rest)?
    } else if let Some(len) = length {
        rest.get(..len)
            .ok_or("Resposta HTTP incompleta: o corpo é menor que o Content-Length.")?
            .to_vec()
    } else {
        rest.to_vec()
    };
    let body = String::from_utf8(body).map_err(|_| "Resposta HTTP com texto inválido (UTF-8).")?;
    Ok((status, body))
}

/// Joins the chunks of a `Transfer-Encoding: chunked` body.
fn decode_chunked(mut rest: &[u8]) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    loop {
        let line_end = rest
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or("Bloco HTTP chunked sem fim de linha.")?;
        let size_line = String::from_utf8_lossy(rest.get(..line_end).unwrap_or_default());
        let size_hex = size_line.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size_hex, 16)
            .map_err(|_| format!("Tamanho de bloco HTTP chunked inválido: {size_hex:?}."))?;
        rest = rest.get(line_end + 2..).unwrap_or_default();
        if size == 0 {
            return Ok(body);
        }
        let chunk = rest
            .get(..size)
            .ok_or("Resposta HTTP chunked incompleta.")?;
        body.extend_from_slice(chunk);
        rest = rest.get(size..).unwrap_or_default();
        rest = rest.strip_prefix(b"\r\n").unwrap_or(rest);
    }
}

fn post_plain_http(
    host_and_path: &str,
    provider: AssistantProvider,
    api_key: &str,
    payload: &str,
) -> Result<String, String> {
    let (host_port, path) = match host_and_path.find('/') {
        Some(idx) => (&host_and_path[..idx], &host_and_path[idx..]),
        None => (host_and_path, "/"),
    };
    let addr = if host_port.contains(':') {
        host_port.to_owned()
    } else {
        format!("{host_port}:80")
    };
    let mut stream =
        TcpStream::connect(&addr).map_err(|e| format!("Falha ao conectar em {addr}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(45)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let mut req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        payload.len()
    );
    if !api_key.trim().is_empty() {
        match provider {
            AssistantProvider::Anthropic => {
                req.push_str(&format!(
                    "x-api-key: {}\r\nanthropic-version: 2023-06-01\r\n",
                    api_key.trim()
                ));
            }
            _ => {
                req.push_str(&format!("Authorization: Bearer {}\r\n", api_key.trim()));
            }
        }
    }
    req.push_str("\r\n");
    req.push_str(payload);
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("Falha ao enviar requisição HTTP: {e}"))?;
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(|e| format!("Falha ao ler resposta HTTP: {e}"))?;
    let (status, body) = parse_http_response(&response)?;
    if !(200..300).contains(&status) {
        let detail = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|json| api_error_message(&json).map(str::to_owned))
            .unwrap_or_else(|| body.trim().chars().take(240).collect());
        return Err(format!("Erro HTTP {status} do endpoint: {detail}"));
    }
    Ok(body.trim().to_owned())
}

/// Quotes `value` for a curl configuration file: backslashes and double
/// quotes escaped, line breaks and tabs written as escapes.
fn curl_config_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for c in value.chars() {
        match c {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// One `curl` call: its arguments and the configuration it reads from
/// standard input (`-K -`). The key and the body go only in the
/// configuration: process command lines can be read by other processes, and
/// Windows limits them to 32,767 characters, which the project context and
/// the tool catalogue exceed.
struct CurlCall {
    args: Vec<String>,
    config: String,
}

fn curl_call(url: &str, provider: AssistantProvider, api_key: &str, payload: &str) -> CurlCall {
    let mut headers: Vec<String> = Vec::new();
    if provider == AssistantProvider::Anthropic {
        headers.push("anthropic-version: 2023-06-01".to_owned());
    }
    let key = api_key.trim();
    if !key.is_empty() {
        headers.push(match provider {
            AssistantProvider::Anthropic => format!("x-api-key: {key}"),
            _ => format!("Authorization: Bearer {key}"),
        });
    }
    let mut config: String = headers
        .iter()
        .map(|header| format!("header = {}\n", curl_config_quote(header)))
        .collect();
    config.push_str(&format!("data-raw = {}\n", curl_config_quote(payload)));
    let args = [
        "-sS",
        "--max-time",
        "45",
        "-X",
        "POST",
        url,
        "-H",
        "Content-Type: application/json",
        "-K",
        "-",
    ]
    .map(str::to_owned)
    .to_vec();
    CurlCall { args, config }
}

fn post_via_curl(
    url: &str,
    provider: AssistantProvider,
    api_key: &str,
    payload: &str,
) -> Result<String, String> {
    let call = curl_call(url, provider, api_key, payload);
    let mut child = Command::new("curl")
        .args(&call.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Não foi possível executar curl para HTTPS: {e}"))?;
    // Written from another thread, so a full pipe can never stall both sides.
    let writer = child.stdin.take().map(|mut stdin| {
        let config = call.config;
        std::thread::spawn(move || stdin.write_all(config.as_bytes()))
    });
    let output = child
        .wait_with_output()
        .map_err(|e| format!("Falha ao aguardar o curl: {e}"))?;
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Erro HTTPS (curl): {}", stderr.trim()));
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}

impl FloorPlanApp {
    /// Polls any pending background LLM reply for the embedded assistant panel.
    fn poll_assistant_reply(&mut self, ctx: &egui::Context) {
        let result = if let Some(rx) = &self.assistant.pending {
            match rx.try_recv() {
                Ok(res) => Some(res),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(200));
                    None
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Conexão com o assistente interrompida.".to_owned()))
                }
            }
        } else {
            None
        };
        if let Some(res) = result {
            self.assistant.pending = None;
            match res {
                Ok(reply) => {
                    if self.take_remote_reply(reply) {
                        self.send_to_remote_model();
                    }
                }
                Err(err) => {
                    // The question went unanswered: asking again must not
                    // send it twice.
                    if matches!(self.assistant.transcript.last(), Some(Turn::User(_))) {
                        self.assistant.transcript.pop();
                    }
                    self.assistant.messages.push(ChatMessage {
                        role: ChatRole::System,
                        content: format!("Erro: {err}"),
                    });
                }
            }
        }
    }

    /// Dispatches one prompt from the embedded assistant chat panel.
    pub(in crate::app) fn submit_assistant_prompt(&mut self, prompt: String) {
        let trimmed = prompt.trim().to_owned();
        if trimmed.is_empty() || self.assistant.is_busy() {
            return;
        }
        self.assistant.messages.push(ChatMessage {
            role: ChatRole::User,
            content: trimmed.clone(),
        });

        // Explicit `/tool ...` always runs locally through Trazo's deterministic MCP runner!
        if trimmed.starts_with("/tool ")
            || self.assistant.provider == AssistantProvider::LocalDeterministic
        {
            if let Some((tool_name, args)) = resolve_local_command(&trimmed) {
                let out = self.run_mcp_tool(&tool_name, &args);
                let prefix = if out.is_error { "[Erro] " } else { "" };
                self.assistant.messages.push(ChatMessage {
                    role: ChatRole::Assistant,
                    content: format!("{prefix}[{tool_name}]\n{}", out.text),
                });
            } else {
                self.assistant.messages.push(ChatMessage {
                    role: ChatRole::Assistant,
                    content: "Comando local não reconhecido. Experimente: resumo, revisar, colisoes, normas, orcamento, guia ou /tool <ferramenta> <json> — ou selecione OpenAI/Ollama/Anthropic nas configurações.".to_owned(),
                });
            }
            return;
        }

        // Remote user-configured API provider: the model may answer or call tools.
        self.assistant.transcript.push(Turn::User(trimmed));
        self.assistant.tool_rounds = 0;
        self.send_to_remote_model();
    }

    /// The MCP tools the remote model may call: those `tools/list` offers
    /// (the essential set in essential mode), only the read-only ones in
    /// read-only mode.
    fn assistant_tools(&self) -> Vec<Value> {
        let read_only = self.mcp_mode == crate::mcp::McpAccessMode::ReadOnly;
        let mut tools: Vec<Value> = crate::mcp::protocol::tools()
            .into_iter()
            .filter(|tool| {
                !read_only || tool.pointer("/annotations/readOnlyHint") == Some(&Value::Bool(true))
            })
            .collect();
        tools.push(read_rest_tool());
        tools
    }

    /// Sends the recent conversation, the MCP guidance, the current project
    /// summary and the tools to the remote model on a background thread.
    fn send_to_remote_model(&mut self) {
        // Compact: the context and an index of the plan; the rest is read
        // with obter_planta(secoes) or consultar_elementos when needed.
        let summary = self.compact_plan_summary();
        let system_ctx = format!(
            "{}\n\nVocê está no assistente integrado à janela do Trazo e pode chamar as ferramentas oferecidas; cada chamada roda no projeto aberto, com as mesmas validações e o mesmo desfazer de um assistente MCP. Peça só os dados de que precisa (obter_planta com secoes, consultar_elementos com filtros, compacto=true); um resultado grande demais vem cortado com uma referência para ler o resto com ler_resultado. Responda em português. Resumo compacto do projeto atual:\n{}",
            crate::mcp::protocol::instructions(),
            serde_json::to_string(&summary).unwrap_or_default()
        );
        let tools = self.assistant_tools();
        let provider = self.assistant.provider;
        let endpoint = self.assistant.endpoint.clone();
        let model = self.assistant.model.clone();
        let api_key = self.assistant.api_key.clone();
        let turns = recent_turns(&self.assistant.transcript, HISTORY_MAX_CHARS).to_vec();
        let (tx, rx) = mpsc::channel();
        self.assistant.pending = Some(rx);
        std::thread::spawn(move || {
            let reply = call_remote_llm(
                provider,
                &endpoint,
                &model,
                &api_key,
                &system_ctx,
                &turns,
                &tools,
            );
            let _ = tx.send(reply);
        });
    }

    /// Takes a remote reply in: shows its text, runs the tools it asked for
    /// through the MCP runner (access mode, validation, undo and the AI
    /// highlight included) and says whether the model must be asked again
    /// with their results.
    fn take_remote_reply(&mut self, reply: RemoteReply) -> bool {
        let RemoteReply { text, calls } = reply;
        if !text.is_empty() {
            self.assistant.messages.push(ChatMessage {
                role: ChatRole::Assistant,
                content: text.clone(),
            });
        }
        self.assistant.transcript.push(Turn::Assistant {
            text,
            calls: calls.clone(),
        });
        if calls.is_empty() {
            return false;
        }
        if self.assistant.tool_rounds >= MAX_TOOL_ROUNDS {
            // Every call still gets an answer, so the conversation stays valid.
            let results = calls
                .iter()
                .map(|call| ToolResult {
                    call_id: call.id.clone(),
                    content:
                        "Não executada: esta mensagem atingiu o limite de rodadas de ferramentas."
                            .to_owned(),
                    is_error: true,
                })
                .collect();
            self.assistant.transcript.push(Turn::ToolResults(results));
            self.assistant.messages.push(ChatMessage {
                role: ChatRole::System,
                content: format!(
                    "Parei depois de {MAX_TOOL_ROUNDS} rodadas de ferramentas nesta mensagem. Envie outra mensagem para continuar."
                ),
            });
            return false;
        }
        self.assistant.tool_rounds += 1;
        let mut results = Vec::with_capacity(calls.len());
        for call in &calls {
            let (content, is_error) = if call.name == READ_REST {
                self.assistant.read_rest(&call.arguments)
            } else if call.arguments.is_object() {
                let output = self.run_mcp_tool(&call.name, &call.arguments);
                let content = tool_result_content(&output);
                (self.assistant.fit_result(content), output.is_error)
            } else {
                (
                    format!(
                        "Os argumentos de {} não são um objeto JSON válido: {}",
                        call.name,
                        call.arguments_text()
                    ),
                    true,
                )
            };
            let first_line: String = content
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect();
            self.assistant.messages.push(ChatMessage {
                role: ChatRole::System,
                content: format!(
                    "{}Ferramenta {}: {first_line}",
                    if is_error { "[Erro] " } else { "" },
                    call.name
                ),
            });
            results.push(ToolResult {
                call_id: call.id.clone(),
                content,
                is_error,
            });
        }
        self.assistant.transcript.push(Turn::ToolResults(results));
        true
    }

    /// Optional docked chat panel on the right side of the workspace (Phase 6.1 / T-49).
    pub(super) fn assistant_dock_panel(&mut self, ctx: &egui::Context) {
        if !self.show_assistant_dock {
            return;
        }
        self.poll_assistant_reply(ctx);
        let mut close_dock = false;
        let mut send_prompt: Option<String> = None;

        let mut open = self.show_assistant_dock;
        egui::Window::new("Assistente IA Integrado")
            .id(egui::Id::unique("trazo_embedded_assistant_dock"))
            .open(&mut open)
            .resizable(true)
            .collapsible(true)
            .default_width(360.0)
            .default_height(520.0)
            .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -36.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Assistente IA Integrado").font(strong(14.0)).color(TEXT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("×").on_hover_text("Fechar painel").clicked() {
                            close_dock = true;
                        }
                        if ui
                            .small_button(if self.assistant.show_settings { "Ocultar config" } else { "API / Config" })
                            .clicked()
                        {
                            self.assistant.show_settings = !self.assistant.show_settings;
                        }
                    });
                });
                ui.label(
                    RichText::new(format!(
                        "Modo MCP: {} · Provedor: {}",
                        self.mcp_mode.label(),
                        self.assistant.provider.label()
                    ))
                    .size(10.5)
                    .color(MUTED),
                );
                ui.separator();

                if self.assistant.show_settings {
                    egui::Frame::new()
                        .fill(PANEL_ALT)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(6)
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            let prev_prov = self.assistant.provider;
                            egui::ComboBox::from_id_salt("asst_provider_combo")
                                .selected_text(self.assistant.provider.label())
                                .width(240.0)
                                .show_ui(ui, |ui| {
                                    for p in AssistantProvider::ALL {
                                        ui.selectable_value(&mut self.assistant.provider, p, p.label());
                                    }
                                });
                            if self.assistant.provider != prev_prov
                                && self.assistant.provider != AssistantProvider::LocalDeterministic
                            {
                                self.assistant.endpoint = self.assistant.provider.default_endpoint().to_owned();
                                self.assistant.model = self.assistant.provider.default_model().to_owned();
                            }
                            if self.assistant.provider != AssistantProvider::LocalDeterministic {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.assistant.endpoint)
                                        .hint_text("URL endpoint (ex.: https://api.openai.com/v1/chat/completions)")
                                        .desired_width(f32::INFINITY),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.assistant.model)
                                        .hint_text("Modelo (ex.: gpt-4o-mini, llama3.2, claude-3-5-sonnet-latest)")
                                        .desired_width(f32::INFINITY),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.assistant.api_key)
                                        .password(true)
                                        .hint_text("Chave API (mantida apenas na sessão)")
                                        .desired_width(f32::INFINITY),
                                );
                            }
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("Modo MCP:").size(11.0).color(TEXT_2));
                                for mode in crate::mcp::McpAccessMode::ALL {
                                    ui.selectable_value(&mut self.mcp_mode, mode, mode.label());
                                }
                            });
                        });
                    ui.add_space(6.0);
                }

                // Quick deterministic actions
                ui.horizontal_wrapped(|ui| {
                    for (lbl, cmd) in [
                        ("Resumo", "resumo"),
                        ("Revisar", "revisar"),
                        ("Colisões 3D", "colisoes"),
                        ("Orçamento", "orcamento"),
                    ] {
                        if ui.small_button(lbl).clicked() {
                            send_prompt = Some(cmd.to_owned());
                        }
                    }
                });
                ui.add_space(4.0);

                // Conversation transcript
                let avail_h = (ui.available_height() - 68.0).max(140.0);
                egui::ScrollArea::vertical()
                    .id_salt("asst_chat_scroll")
                    .max_height(avail_h)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for msg in &self.assistant.messages {
                            let (title, fill, col) = match msg.role {
                                ChatRole::User => ("Você", ACCENT_SOFT, TEXT),
                                ChatRole::Assistant => ("Trazo IA", PANEL_ALT, TEXT),
                                ChatRole::System => ("Sistema", Color32::from_rgb(248, 250, 252), MUTED),
                            };
                            egui::Frame::new()
                                .fill(fill)
                                .stroke(Stroke::new(0.8, BORDER))
                                .corner_radius(6)
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(title).font(strong(10.5)).color(TEXT_2));
                                    ui.label(RichText::new(&msg.content).size(11.5).color(col));
                                });
                            ui.add_space(4.0);
                        }
                        if self.assistant.is_busy() {
                            ui.horizontal(|ui| {
                                ui.add(egui::Spinner::new().size(14.0));
                                ui.label(RichText::new("Consultando modelo...").size(11.0).color(MUTED));
                            });
                        }
                    });

                ui.separator();
                ui.horizontal(|ui| {
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.assistant.input)
                            .hint_text("Pergunte ou /tool ...")
                            .desired_width((ui.available_width() - 72.0).max(120.0)),
                    );
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (enter || primary_button(ui, "Enviar").clicked()) && !self.assistant.input.trim().is_empty() {
                        send_prompt = Some(std::mem::take(&mut self.assistant.input));
                    }
                });
                if secondary_button(ui, "Limpar conversa").clicked() {
                    self.assistant.messages.truncate(1);
                    self.assistant.transcript.clear();
                }
            });

        if let Some(prompt) = send_prompt {
            self.submit_assistant_prompt(prompt);
        }
        if close_dock || !open {
            self.show_assistant_dock = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_tool_answer_is_cut_and_the_rest_read_with_ler_resultado() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        // Many rooms make obter_planta longer than the model's share.
        for index in 0..60 {
            let x = f64::from(index % 10) * 5.0;
            let y = f64::from(index / 10) * 5.0;
            let created = app.run_mcp_tool(
                "criar_comodo",
                &json!({ "nome": format!("Quarto {index}"), "x": x, "y": y, "largura": 4, "comprimento": 4 }),
            );
            assert!(!created.is_error, "{}", created.text);
        }
        app.take_remote_reply(RemoteReply {
            text: String::new(),
            calls: vec![ToolCall {
                id: "p1".to_owned(),
                name: "obter_planta".to_owned(),
                arguments: json!({}),
            }],
        });
        let cut = match app.assistant.transcript.last() {
            Some(Turn::ToolResults(results)) => results[0].content.clone(),
            _ => panic!("no tool result"),
        };
        assert!(
            cut.contains("ler_resultado") && cut.contains("referencia='r1'"),
            "{}",
            &cut[cut.len() - 200..]
        );
        assert!(cut.chars().count() < TOOL_RESULT_MAX_CHARS + 300);
        // Answers carry no null fields.
        assert!(!cut.contains(":null"));

        // The model reads on from where the answer was cut.
        app.take_remote_reply(RemoteReply {
            text: String::new(),
            calls: vec![ToolCall {
                id: "p2".to_owned(),
                name: READ_REST.to_owned(),
                arguments: json!({ "referencia": "r1", "inicio": TOOL_RESULT_MAX_CHARS }),
            }],
        });
        match app.assistant.transcript.last() {
            Some(Turn::ToolResults(results)) => {
                assert!(!results[0].is_error, "{}", results[0].content);
                assert!(
                    results[0]
                        .content
                        .starts_with(&format!("[r1: caracteres {TOOL_RESULT_MAX_CHARS} a"))
                );
            }
            _ => panic!("no tool result"),
        }
        assert!(app.assistant.read_rest(&json!({ "referencia": "r9" })).1);
        // The tool is offered, and the model starts from a compact summary.
        assert!(
            app.assistant_tools()
                .iter()
                .any(|tool| tool["name"] == READ_REST)
        );
        let compact = app.compact_plan_summary();
        assert_eq!(compact["contagens"]["comodos"], 60);
        assert!(compact.get("paredes").is_none());
        assert!(compact.to_string().len() < app.plan_summary().to_string().len() / 3);
    }

    #[test]
    fn remote_requests_carry_the_recent_conversation() {
        let turns = vec![
            Turn::User("Crie um quarto de 3 × 4 m.".to_owned()),
            Turn::Assistant {
                text: "Criei o Quarto 1.".to_owned(),
                calls: Vec::new(),
            },
            Turn::User("Agora aumente aquele quarto.".to_owned()),
        ];
        // Both formats send every turn in order, the newest last, so "that
        // bedroom" can be resolved.
        let openai = request_body(AssistantProvider::OpenAiCompatible, "m", "ctx", &turns, &[]);
        let roles: Vec<&str> = openai["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m["role"].as_str())
            .collect();
        assert_eq!(roles, ["system", "user", "assistant", "user"]);
        assert_eq!(
            openai["messages"][3]["content"],
            "Agora aumente aquele quarto."
        );
        let anthropic = request_body(AssistantProvider::Anthropic, "m", "ctx", &turns, &[]);
        assert_eq!(anthropic["system"], "ctx");
        assert_eq!(anthropic["messages"].as_array().map(Vec::len), Some(3));
        assert_eq!(anthropic["messages"][1]["content"], "Criei o Quarto 1.");

        // A long conversation keeps its latest turns, opening with the person.
        let long = vec![
            Turn::User("a".repeat(30)),
            Turn::Assistant {
                text: "b".repeat(30),
                calls: Vec::new(),
            },
            Turn::User("c".repeat(10)),
            Turn::Assistant {
                text: "d".repeat(10),
                calls: Vec::new(),
            },
            Turn::User("e".repeat(10)),
        ];
        assert_eq!(recent_turns(&long, 35), &long[2..]);
        assert_eq!(recent_turns(&long, 45), &long[2..]);
        // 25 characters reach back to an answer, which cannot open it.
        assert_eq!(recent_turns(&long, 25), &long[4..]);
        // The newest turn always goes, however long.
        assert_eq!(recent_turns(&long, 5), &long[4..]);
    }

    #[test]
    fn http_responses_are_read_by_status_length_and_chunks() {
        // A chunked body (Ollama and other local servers) used to come back
        // with the chunk sizes inside the JSON.
        let chunked = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n6\r\n{\"a\": \r\n4;ext=1\r\n\"b\"}\r\n0\r\n\r\n";
        let (status, body) = parse_http_response(chunked).expect("a chunked response");
        assert_eq!(status, 200);
        assert_eq!(body, "{\"a\": \"b\"}");
        assert!(serde_json::from_str::<Value>(&body).is_ok());

        let sized = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}trailing";
        assert_eq!(
            parse_http_response(sized).expect("a sized response"),
            (200, "{}".to_owned())
        );

        let failed = b"HTTP/1.1 404 Not Found\r\nContent-Length: 31\r\n\r\n{\"error\":\"model 'x' not found\"}  ";
        let (status, body) = parse_http_response(failed).expect("a response");
        assert_eq!(status, 404);
        let json: Value = serde_json::from_str(&body).expect("json");
        assert_eq!(api_error_message(&json), Some("model 'x' not found"));

        assert!(parse_http_response(b"HTTP/1.1 200 OK\r\n").is_err());
        let truncated = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nff\r\n{}";
        assert!(parse_http_response(truncated).is_err());
    }

    #[test]
    fn the_api_key_never_reaches_the_curl_command_line() {
        let url = "https://api.example.com/v1/chat/completions";
        let call = curl_call(
            url,
            AssistantProvider::OpenAiCompatible,
            " sk-se\"cret ",
            "{}",
        );
        assert!(
            call.args.iter().all(|arg| !arg.contains("sk-se")),
            "{:?}",
            call.args
        );
        assert!(call.args.windows(2).any(|pair| pair == ["-K", "-"]));
        assert_eq!(
            call.config,
            "header = \"Authorization: Bearer sk-se\\\"cret\"\ndata-raw = \"{}\"\n"
        );

        let anthropic = curl_call(url, AssistantProvider::Anthropic, "k-123", "{}");
        assert!(anthropic.args.iter().all(|arg| !arg.contains("k-123")));
        assert!(anthropic.config.contains("header = \"x-api-key: k-123\"\n"));
        assert!(anthropic.config.contains("anthropic-version: 2023-06-01"));

        assert_eq!(curl_config_quote("a\\b\"c\nd"), "\"a\\\\b\\\"c\\nd\"");
    }

    #[test]
    fn the_request_body_never_reaches_the_curl_command_line() {
        // The plan summary alone passes Windows' 32,767-character limit on
        // a command line.
        let payload = serde_json::to_string(&json!({
            "messages": [{ "role": "system", "content": "x".repeat(40_000) }],
            "nota": "aspas \" e barra \\",
        }))
        .expect("json");
        let call = curl_call(
            "https://api.example.com/v1",
            AssistantProvider::OpenAiCompatible,
            "",
            &payload,
        );
        let command_line: usize = call.args.iter().map(String::len).sum();
        assert!(command_line < 200, "{command_line} characters");
        assert!(call.args.iter().all(|arg| !arg.contains("xxxx")));
        let line = call
            .config
            .lines()
            .find(|line| line.starts_with("data-raw = "))
            .expect("the body is in the configuration");
        assert_eq!(line, format!("data-raw = {}", curl_config_quote(&payload)));
    }

    #[test]
    fn remote_tool_calls_and_results_use_each_providers_format() {
        let call = ToolCall {
            id: "call_1".to_owned(),
            name: "criar_comodo".to_owned(),
            arguments: json!({ "nome": "Sala" }),
        };
        let turns = vec![
            Turn::User("Crie a sala.".to_owned()),
            Turn::Assistant {
                text: String::new(),
                calls: vec![call],
            },
            Turn::ToolResults(vec![ToolResult {
                call_id: "call_1".to_owned(),
                content: "Cômodo criado.".to_owned(),
                is_error: false,
            }]),
            Turn::Assistant {
                text: "Pronto.".to_owned(),
                calls: Vec::new(),
            },
        ];
        let tools = crate::mcp::protocol::tools();
        let criar = tools
            .iter()
            .find(|tool| tool["name"] == "criar_comodo")
            .cloned()
            .expect("criar_comodo is in the catalogue");

        let openai = request_body(
            AssistantProvider::OpenAiCompatible,
            "m",
            "ctx",
            &turns,
            std::slice::from_ref(&criar),
        );
        let messages = &openai["messages"];
        assert_eq!(messages[2]["role"], "assistant");
        assert_eq!(messages[2]["content"], Value::Null);
        assert_eq!(
            messages[2]["tool_calls"][0]["function"]["name"],
            "criar_comodo"
        );
        let arguments = messages[2]["tool_calls"][0]["function"]["arguments"]
            .as_str()
            .expect("OpenAI arguments are JSON text");
        assert_eq!(
            serde_json::from_str::<Value>(arguments).ok(),
            Some(json!({ "nome": "Sala" }))
        );
        assert_eq!(messages[3]["role"], "tool");
        assert_eq!(messages[3]["tool_call_id"], "call_1");
        assert_eq!(openai["tools"][0]["type"], "function");
        assert_eq!(
            openai["tools"][0]["function"]["parameters"],
            criar["inputSchema"]
        );

        let anthropic = request_body(
            AssistantProvider::Anthropic,
            "m",
            "ctx",
            &turns,
            std::slice::from_ref(&criar),
        );
        let messages = &anthropic["messages"];
        assert_eq!(messages[1]["content"][0]["type"], "tool_use");
        assert_eq!(
            messages[1]["content"][0]["input"],
            json!({ "nome": "Sala" })
        );
        assert_eq!(messages[2]["role"], "user");
        assert_eq!(messages[2]["content"][0]["type"], "tool_result");
        assert_eq!(messages[2]["content"][0]["tool_use_id"], "call_1");
        assert_eq!(anthropic["tools"][0]["input_schema"], criar["inputSchema"]);
    }

    #[test]
    fn remote_replies_are_read_with_their_tool_calls() {
        let openai = json!({ "choices": [{ "message": {
            "content": null,
            "tool_calls": [
                { "id": "a", "type": "function", "function": { "name": "obter_planta", "arguments": "{}" } },
                { "id": "b", "type": "function", "function": { "name": "criar_comodo", "arguments": "{nome:" } },
            ],
        }}]});
        let reply = parse_reply(&openai).expect("a reply with calls");
        assert!(reply.text.is_empty());
        assert_eq!(reply.calls.len(), 2);
        assert_eq!(reply.calls[0].arguments, json!({}));
        // Arguments that do not parse are kept as text and refused later.
        assert_eq!(reply.calls[1].arguments, Value::String("{nome:".to_owned()));

        let anthropic = json!({ "content": [
            { "type": "text", "text": "Vou conferir." },
            { "type": "tool_use", "id": "t1", "name": "revisar_projeto", "input": {} },
        ], "stop_reason": "tool_use" });
        let reply = parse_reply(&anthropic).expect("a reply with calls");
        assert_eq!(reply.text, "Vou conferir.");
        assert_eq!(reply.calls[0].id, "t1");
        assert_eq!(reply.calls[0].name, "revisar_projeto");

        assert!(parse_reply(&json!({ "choices": [{ "message": { "content": "" } }] })).is_err());
        assert!(parse_reply(&json!({ "error": { "message": "chave inválida" } })).is_err());
    }

    #[test]
    fn the_built_in_assistant_runs_the_tools_a_remote_model_calls() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        app.project = crate::domain::model::Project::default();
        let criar = |id: &str| ToolCall {
            id: id.to_owned(),
            name: "criar_comodo".to_owned(),
            arguments: json!({ "nome": "Sala", "x": 0.0, "y": 0.0, "largura": 4.0, "comprimento": 3.0 }),
        };
        app.assistant
            .transcript
            .push(Turn::User("Crie uma sala.".to_owned()));

        // The model's call runs on the open project and its result goes back.
        let ask_again = app.take_remote_reply(RemoteReply {
            text: "Vou criar a sala.".to_owned(),
            calls: vec![criar("c1")],
        });
        assert!(ask_again);
        assert_eq!(app.project.rooms.len(), 1);
        assert!(app.history.can_undo());
        match app.assistant.transcript.last() {
            Some(Turn::ToolResults(results)) => {
                assert_eq!(results.len(), 1);
                assert_eq!(results[0].call_id, "c1");
                assert!(!results[0].is_error, "{}", results[0].content);
            }
            other => panic!("expected tool results, got {other:?}"),
        }
        assert!(
            app.assistant
                .messages
                .iter()
                .any(|m| m.content.contains("Ferramenta criar_comodo"))
        );

        // A text answer ends the exchange.
        assert!(!app.take_remote_reply(RemoteReply {
            text: "Pronto.".to_owned(),
            calls: Vec::new(),
        }));

        // Read-only mode offers only reading tools and refuses an edit.
        app.mcp_mode = crate::mcp::McpAccessMode::ReadOnly;
        let offered = app.assistant_tools();
        assert!(!offered.is_empty());
        assert!(
            offered
                .iter()
                .all(|t| t["annotations"]["readOnlyHint"] == true)
        );
        assert!(app.take_remote_reply(RemoteReply {
            text: String::new(),
            calls: vec![criar("c2")],
        }));
        assert_eq!(app.project.rooms.len(), 1);
        assert!(matches!(
            app.assistant.transcript.last(),
            Some(Turn::ToolResults(results)) if results[0].is_error
        ));

        // After the round limit, calls are answered without running.
        app.mcp_mode = crate::mcp::McpAccessMode::ReadWrite;
        app.assistant.tool_rounds = MAX_TOOL_ROUNDS;
        assert!(!app.take_remote_reply(RemoteReply {
            text: String::new(),
            calls: vec![criar("c3")],
        }));
        assert_eq!(app.project.rooms.len(), 1);
        assert!(matches!(
            app.assistant.transcript.last(),
            Some(Turn::ToolResults(results)) if results[0].content.starts_with("Não executada")
        ));
    }

    /// Reads one HTTP request from `stream` and returns its body.
    fn read_request_body(stream: &mut TcpStream) -> String {
        let mut raw = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let n = stream.read(&mut buf).expect("read the request");
            raw.extend_from_slice(&buf[..n]);
            if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
                let length: usize = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse().ok())
                    .unwrap_or(0);
                if raw.len() >= end + 4 + length {
                    return String::from_utf8_lossy(&raw[end + 4..end + 4 + length]).into_owned();
                }
            }
            assert!(n > 0, "the request ended early");
        }
    }

    #[test]
    fn a_local_model_calls_a_tool_and_answers_over_http() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = listener.local_addr().expect("its address").port();
        let server = std::thread::spawn(move || {
            let replies = [
                json!({ "choices": [{ "message": { "content": null, "tool_calls": [{
                    "id": "c1", "type": "function",
                    "function": { "name": "criar_comodo", "arguments": "{\"nome\":\"Sala\",\"x\":0,\"y\":0,\"largura\":4,\"comprimento\":3}" },
                }]}}]}),
                json!({ "choices": [{ "message": { "content": "Criei a sala de 12 m²." } }] }),
            ];
            let mut requests = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener.accept().expect("the assistant connects");
                requests.push(read_request_body(&mut stream));
                let body = reply.to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
                    body.len()
                );
                stream.write_all(response.as_bytes()).expect("answer");
            }
            requests
        });

        let mut app = FloorPlanApp::new(&egui::Context::default());
        app.project = crate::domain::model::Project::default();
        app.assistant.provider = AssistantProvider::OpenAiCompatible;
        app.assistant.endpoint = format!("http://127.0.0.1:{port}/v1/chat/completions");
        app.submit_assistant_prompt("Crie uma sala de 4 × 3 m.".to_owned());
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while app.assistant.is_busy() && std::time::Instant::now() < deadline {
            app.poll_assistant_reply(&ctx);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!app.assistant.is_busy(), "the exchange did not finish");
        assert_eq!(app.project.rooms.len(), 1, "{:?}", app.assistant.messages);
        assert!(
            app.assistant
                .messages
                .last()
                .is_some_and(|m| m.content == "Criei a sala de 12 m²."),
            "{:?}",
            app.assistant.messages
        );

        let requests = server.join().expect("the server finished");
        let first: Value = serde_json::from_str(&requests[0]).expect("JSON request");
        assert!(first["tools"].as_array().is_some_and(|tools| {
            tools
                .iter()
                .any(|t| t["function"]["name"] == "criar_comodo")
        }));
        let second: Value = serde_json::from_str(&requests[1]).expect("JSON request");
        let tool_message = second["messages"]
            .as_array()
            .and_then(|messages| messages.iter().find(|m| m["role"] == "tool"))
            .expect("the tool result goes back to the model");
        assert_eq!(tool_message["tool_call_id"], "c1");
    }

    #[test]
    fn resolves_local_deterministic_commands_and_slash_tools() {
        let (name, _) = resolve_local_command("verificar colisões 3D").unwrap();
        assert_eq!(name, "detectar_colisoes");

        let (name, _) = resolve_local_command("fazer revisão de segurança").unwrap();
        assert_eq!(name, "revisar_projeto");

        let (name, args) = resolve_local_command("/tool criar_comodo {\"nome\":\"Sala\"}").unwrap();
        assert_eq!(name, "criar_comodo");
        assert_eq!(args["nome"], "Sala");
    }

    #[test]
    fn mcp_read_only_and_dry_run_modes_protect_project_state() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        app.project = crate::domain::model::Project::default();

        // 1. ReadOnly blocks mutating tools while allowing read-only tools.
        app.mcp_mode = crate::mcp::McpAccessMode::ReadOnly;
        let ro_ok = app.run_mcp_tool("obter_planta", &json!({}));
        assert!(!ro_ok.is_error);
        let ro_blocked = app.run_mcp_tool(
            "criar_comodo",
            &json!({ "nome": "Sala", "x": 0.0, "y": 0.0, "largura": 4.0, "comprimento": 3.0 }),
        );
        assert!(ro_blocked.is_error);
        assert!(app.project.rooms.is_empty());

        // 2. DryRun simulates mutation and rolls back cleanly.
        app.mcp_mode = crate::mcp::McpAccessMode::DryRun;
        let dry = app.run_mcp_tool(
            "criar_comodo",
            &json!({ "nome": "Sala", "x": 0.0, "y": 0.0, "largura": 4.0, "comprimento": 3.0 }),
        );
        assert!(!dry.is_error, "dry-run failed: {}", dry.text);
        assert!(dry.text.contains("DRY-RUN"));
        assert!(
            app.project.rooms.is_empty(),
            "dry-run must not mutate project"
        );

        // 3. Embedded assistant local deterministic submit works cleanly.
        app.submit_assistant_prompt("resumo da planta".to_owned());
        assert!(app.assistant.messages.len() >= 3);
    }
}
