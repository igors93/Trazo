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

/// One turn of the conversation as the remote model sees it.
#[derive(Clone, Debug, PartialEq)]
enum Turn {
    User(String),
    Assistant(String),
}

impl Turn {
    fn text(&self) -> &str {
        match self {
            Self::User(text) | Self::Assistant(text) => text,
        }
    }
}

/// How much of the conversation goes with each request, in characters.
const HISTORY_MAX_CHARS: usize = 24_000;

/// The latest turns that fit `max_chars` (the newest always goes), starting
/// at a person's turn so every provider sees a conversation that opens with
/// the person.
fn recent_turns(turns: &[Turn], max_chars: usize) -> &[Turn] {
    let mut start = turns.len();
    let mut used = 0usize;
    while let Some(turn) = start.checked_sub(1).and_then(|i| turns.get(i)) {
        let len = turn.text().chars().count();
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

/// The request body for `provider`: the system context and the turns.
fn request_body(provider: AssistantProvider, model: &str, system: &str, turns: &[Turn]) -> Value {
    let messages = turns.iter().map(|turn| match turn {
        Turn::User(text) => json!({ "role": "user", "content": text }),
        Turn::Assistant(text) => json!({ "role": "assistant", "content": text }),
    });
    match provider {
        AssistantProvider::Anthropic => json!({
            "model": model.trim(),
            "max_tokens": 1024,
            "system": system,
            "messages": messages.collect::<Vec<_>>(),
        }),
        _ => {
            let all: Vec<Value> = std::iter::once(json!({ "role": "system", "content": system }))
                .chain(messages)
                .collect();
            json!({ "model": model.trim(), "messages": all })
        }
    }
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
    pending: Option<mpsc::Receiver<Result<String, String>>>,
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
            pending: None,
        }
    }
}

impl AssistantState {
    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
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
) -> Result<String, String> {
    let endpoint = endpoint.trim();
    if endpoint.is_empty() {
        return Err("Informe a URL do endpoint nas configurações do assistente.".to_owned());
    }
    let body = request_body(provider, model, system_context, turns);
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

    if let Some(err_msg) = api_error_message(&parsed) {
        return Err(format!("Erro da API: {err_msg}"));
    }
    // OpenAI-compatible format
    if let Some(text) = parsed
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
    {
        return Ok(text.trim().to_owned());
    }
    // Anthropic format
    if let Some(text) = parsed.pointer("/content/0/text").and_then(Value::as_str) {
        return Ok(text.trim().to_owned());
    }
    Err("A API respondeu sem conteúdo textual reconhecível.".to_owned())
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
                    self.assistant
                        .transcript
                        .push(Turn::Assistant(reply.clone()));
                    self.assistant.messages.push(ChatMessage {
                        role: ChatRole::Assistant,
                        content: reply,
                    });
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

        // Remote user-configured API provider: send deterministic model summary as system context.
        let summary = self.plan_summary();
        let system_ctx = format!(
            "Você é um assistente de arquitetura e engenharia integrado ao Trazo BIM. Responda em português de forma técnica e objetiva com base nos dados determinísticos do projeto atual:\n{}",
            serde_json::to_string(&summary).unwrap_or_default()
        );
        let provider = self.assistant.provider;
        let endpoint = self.assistant.endpoint.clone();
        let model = self.assistant.model.clone();
        let api_key = self.assistant.api_key.clone();
        self.assistant.transcript.push(Turn::User(trimmed));
        let turns = recent_turns(&self.assistant.transcript, HISTORY_MAX_CHARS).to_vec();
        let (tx, rx) = mpsc::channel();
        self.assistant.pending = Some(rx);
        std::thread::spawn(move || {
            let reply = call_remote_llm(provider, &endpoint, &model, &api_key, &system_ctx, &turns);
            let _ = tx.send(reply);
        });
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
    fn remote_requests_carry_the_recent_conversation() {
        let turns = vec![
            Turn::User("Crie um quarto de 3 × 4 m.".to_owned()),
            Turn::Assistant("Criei o Quarto 1.".to_owned()),
            Turn::User("Agora aumente aquele quarto.".to_owned()),
        ];
        // Both formats send every turn in order, the newest last, so "that
        // bedroom" can be resolved.
        let openai = request_body(AssistantProvider::OpenAiCompatible, "m", "ctx", &turns);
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
        let anthropic = request_body(AssistantProvider::Anthropic, "m", "ctx", &turns);
        assert_eq!(anthropic["system"], "ctx");
        assert_eq!(anthropic["messages"].as_array().map(Vec::len), Some(3));
        assert_eq!(anthropic["messages"][1]["content"], "Criei o Quarto 1.");

        // A long conversation keeps its latest turns, opening with the person.
        let long = vec![
            Turn::User("a".repeat(30)),
            Turn::Assistant("b".repeat(30)),
            Turn::User("c".repeat(10)),
            Turn::Assistant("d".repeat(10)),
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
