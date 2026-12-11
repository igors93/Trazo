//! Versioned capability-based plugin ABI, sandboxed WASM runtime (`T-51`),
//! and Python add-in bridge (`T-52`) for Trazo (Phase 6.7). Only WASM
//! plugins are sandboxed: a Python plugin is a program with the person's own
//! access to the computer (review 8.3).

pub mod python_bridge;
pub mod wasm_sandbox;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Current Trazo Plugin Capability ABI version.
pub const PLUGIN_ABI_VERSION: &str = "1.0";

/// Runtime backend used by a plugin package.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginRuntime {
    /// Pure-Rust fuel-metered WebAssembly sandbox (`*.wasm`).
    WasmSandbox,
    /// Python 3 JSON-RPC subprocess (`python -I *.py`). `-I` keeps the
    /// person's Python environment out; it is not a sandbox.
    PythonWorker,
}

impl PluginRuntime {
    pub fn label(self) -> &'static str {
        match self {
            Self::WasmSandbox => "WASM Sandbox",
            Self::PythonWorker => "Python (sem sandbox)",
        }
    }

    /// What the person must know before approving a plugin of this kind, or
    /// `None` when its runtime contains it (review 8.3).
    pub fn trust_warning(self) -> Option<&'static str> {
        match self {
            Self::WasmSandbox => None,
            Self::PythonWorker => Some(
                "Plugins Python rodam como qualquer programa no seu computador: podem ler e gravar seus arquivos, usar a internet e abrir outros programas. As permissões abaixo valem só para o que o plugin pede ao Trazo. Aprove apenas plugins de quem você confia.",
            ),
        }
    }
}

/// Capability permission requested in a plugin manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginPermission {
    ReadProject,
    WriteProject,
    ExportFiles,
    RunChecks,
}

impl PluginPermission {
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadProject => "Ler modelo do projeto",
            Self::WriteProject => "Modificar modelo do projeto (com Desfazer)",
            Self::ExportFiles => "Exportar arquivos",
            Self::RunChecks => "Executar verificações técnicas",
        }
    }
}

/// One command exposed by a plugin into Trazo's Command Palette (`Ctrl+K`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCommand {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub export_fn: Option<String>,
}

/// Plugin manifest (`*.plugin.json`) declaring capabilities and commands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default = "default_abi")]
    pub abi_version: String,
    pub runtime: PluginRuntime,
    pub entry_path: PathBuf,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub permissions: Vec<PluginPermission>,
    #[serde(default)]
    pub commands: Vec<PluginCommand>,
}

fn default_abi() -> String {
    PLUGIN_ABI_VERSION.to_owned()
}

impl PluginManifest {
    pub fn requests_write(&self) -> bool {
        self.permissions.contains(&PluginPermission::WriteProject)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() || self.name.trim().is_empty() {
            return Err("Manifesto de plugin requer `id` e `name` não vazios.".to_owned());
        }
        if !self.abi_version.starts_with("1.") {
            return Err(format!(
                "ABI do plugin '{}' incompatível (esperado 1.x).",
                self.abi_version
            ));
        }
        Ok(())
    }
}

/// JSON-RPC request passed to a plugin command.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginRequest {
    pub abi_version: String,
    pub plugin_id: String,
    pub command_id: String,
    pub project_summary: Value,
    #[serde(default)]
    pub args: Value,
}

/// One transactional MCP tool call emitted by a plugin (applied inside Trazo
/// with undo and domain validation when `WriteProject` is approved).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginToolCall {
    pub tool: String,
    #[serde(default)]
    pub arguments: Value,
}

/// Structured response returned by a WASM or Python plugin execution.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginResponse {
    pub ok: bool,
    pub message: String,
    #[serde(default)]
    pub value: Option<i64>,
    #[serde(default)]
    pub tool_calls: Vec<PluginToolCall>,
}

/// How long a plugin process may run before it is ended (review 8.1).
pub const DEFAULT_PLUGIN_TIMEOUT: Duration = Duration::from_secs(60);

/// The limits of one plugin run: a deadline, and a flag the person sets to
/// stop it. A stopped or late Python plugin's process is ended.
#[derive(Clone, Debug)]
pub struct RunControl {
    pub timeout: Duration,
    cancelled: Arc<AtomicBool>,
}

impl Default for RunControl {
    fn default() -> Self {
        Self::with_timeout(DEFAULT_PLUGIN_TIMEOUT)
    }
}

impl RunControl {
    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            timeout,
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Asks the run to stop; every clone of this control sees it.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

/// User approval state for a plugin's requested capabilities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionState {
    PromptRequired,
    Approved,
    Denied,
}

/// Host-side registry managing installed plugins, permission prompts, and execution.
#[derive(Clone, Debug, Default)]
pub struct PluginRegistry {
    pub manifests: Vec<PluginManifest>,
    approvals: BTreeMap<String, PermissionState>,
}

impl PluginRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a validated plugin manifest (defaulting to `PromptRequired` if
    /// it requests write capability or any permission not yet approved).
    pub fn register(&mut self, manifest: PluginManifest) -> Result<(), String> {
        manifest.validate()?;
        let id = manifest.id.clone();
        self.manifests.retain(|m| m.id != id);
        self.manifests.push(manifest);
        self.approvals
            .entry(id)
            .or_insert(PermissionState::PromptRequired);
        Ok(())
    }

    /// Scans `dir` for `*.plugin.json` manifests and loads valid entries.
    pub fn discover_in_dir(&mut self, dir: &Path) -> usize {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return 0;
        };
        let mut loaded = 0usize;
        for entry in entries.flatten() {
            let path = entry.path();
            let is_manifest = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".plugin.json"));
            if !is_manifest {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(&path)
                && let Ok(mut manifest) = serde_json::from_str::<PluginManifest>(&raw)
            {
                if manifest.entry_path.is_relative()
                    && let Some(parent) = path.parent()
                {
                    manifest.entry_path = parent.join(&manifest.entry_path);
                }
                if self.register(manifest).is_ok() {
                    loaded += 1;
                }
            }
        }
        loaded
    }

    pub fn permission_state(&self, plugin_id: &str) -> PermissionState {
        self.approvals
            .get(plugin_id)
            .copied()
            .unwrap_or(PermissionState::PromptRequired)
    }

    pub fn approve(&mut self, plugin_id: &str) {
        self.approvals
            .insert(plugin_id.to_owned(), PermissionState::Approved);
    }

    pub fn deny(&mut self, plugin_id: &str) {
        self.approvals
            .insert(plugin_id.to_owned(), PermissionState::Denied);
    }

    pub fn find(&self, plugin_id: &str) -> Option<&PluginManifest> {
        self.manifests.iter().find(|m| m.id == plugin_id)
    }

    /// Executes a command on an approved plugin (enforcing capability gating),
    /// within the limits of `control`.
    pub fn execute_command(
        &self,
        plugin_id: &str,
        command_id: &str,
        project_summary: Value,
        wasm_args: &[i32],
        control: &RunControl,
    ) -> Result<PluginResponse, String> {
        let manifest = self
            .find(plugin_id)
            .ok_or_else(|| format!("Plugin '{plugin_id}' não encontrado."))?;
        match self.permission_state(plugin_id) {
            PermissionState::PromptRequired => {
                return Err(format!(
                    "Permissão pendente: aprove o plugin '{}' antes de executar.",
                    manifest.name
                ));
            }
            PermissionState::Denied => {
                return Err(format!(
                    "Execução negada: plugin '{}' teve permissões recusadas.",
                    manifest.name
                ));
            }
            PermissionState::Approved => {}
        }

        let cmd = manifest
            .commands
            .iter()
            .find(|c| c.id == command_id)
            .ok_or_else(|| {
                format!(
                    "Comando '{command_id}' não encontrado no plugin '{}'.",
                    manifest.name
                )
            })?;

        let mut response = match manifest.runtime {
            PluginRuntime::WasmSandbox => {
                let bytes = std::fs::read(&manifest.entry_path).map_err(|e| {
                    format!(
                        "Falha ao ler módulo WASM {}: {e}",
                        manifest.entry_path.display()
                    )
                })?;
                let module = wasm_sandbox::WasmModule::parse(&bytes)?;
                let export = cmd.export_fn.as_deref().unwrap_or(cmd.id.as_str());
                let val = module.call_i32(export, wasm_args)?;
                PluginResponse {
                    ok: true,
                    message: format!("WASM '{}.{}' retornou {val}.", manifest.id, export),
                    value: Some(i64::from(val)),
                    tool_calls: Vec::new(),
                }
            }
            PluginRuntime::PythonWorker => {
                let req = PluginRequest {
                    abi_version: PLUGIN_ABI_VERSION.to_owned(),
                    plugin_id: manifest.id.clone(),
                    command_id: cmd.id.clone(),
                    project_summary,
                    args: Value::Null,
                };
                python_bridge::run_python_plugin(&manifest.entry_path, &req, control)?
            }
        };

        // Strip write tool calls if plugin did not declare WriteProject capability.
        if !manifest.requests_write() && !response.tool_calls.is_empty() {
            response.tool_calls.clear();
            response.message.push_str(
                " (chamadas de escrita ignoradas: plugin não declarou permissão WriteProject).",
            );
        }

        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper: builds a minimal valid WebAssembly 1.0 module exporting
    /// `(func (export "calc") (param i32 i32) (result i32) local.get 0 local.get 1 i32.add)`.
    fn sample_wasm_add_module() -> Vec<u8> {
        vec![
            0x00, 0x61, 0x73, 0x6D, // \0asm
            0x01, 0x00, 0x00, 0x00, // version 1
            // Type section (1): 1 func (i32, i32) -> i32
            0x01, 0x07, 0x01, 0x60, 0x02, 0x7F, 0x7F, 0x01, 0x7F,
            // Function section (3): 1 func using type 0
            0x03, 0x02, 0x01, 0x00, // Memory section (5): 1 memory, min 1 page
            0x05, 0x03, 0x01, 0x00, 0x01, // Export section (7): export "calc" func 0
            0x07, 0x08, 0x01, 0x04, b'c', b'a', b'l', b'c', 0x00, 0x00,
            // Code section (10): 1 body -> 0 locals, local.get 0, local.get 1, i32.add, end
            0x0A, 0x09, 0x01, 0x07, 0x00, 0x20, 0x00, 0x20, 0x01, 0x6A, 0x0B,
        ]
    }

    /// Helper: hostile WASM module with infinite loop `(loop (br 0))`.
    fn hostile_wasm_infinite_loop() -> Vec<u8> {
        vec![
            0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00, 0x01, 0x05, 0x01, 0x60, 0x00, 0x01,
            0x7F, // () -> i32
            0x03, 0x02, 0x01, 0x00, 0x07, 0x08, 0x01, 0x04, b's', b'p', b'i', b'n', 0x00, 0x00,
            // Body: loop(void), br 0, end, i32.const 0, end
            0x0A, 0x0B, 0x01, 0x09, 0x00, 0x03, 0x40, 0x0C, 0x00, 0x0B, 0x41, 0x00, 0x0B,
        ]
    }

    #[test]
    fn wasm_sandbox_runs_valid_bytecode_and_blocks_infinite_loops_and_oversized_memory() {
        let module = wasm_sandbox::WasmModule::parse(&sample_wasm_add_module()).unwrap();
        assert_eq!(module.info().exported_functions, vec!["calc"]);
        assert_eq!(module.call_i32("calc", &[17, 25]).unwrap(), 42);

        let hostile = wasm_sandbox::WasmModule::parse(&hostile_wasm_infinite_loop()).unwrap();
        let err = hostile.call_i32("spin", &[]).unwrap_err();
        assert!(
            err.contains("combustível"),
            "expected fuel exhaustion: {err}"
        );

        // Oversized memory (> MAX_MEMORY_PAGES = 16) must be rejected at parse time.
        let oversized_mem = vec![
            0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00, 0x05, 0x03, 0x01, 0x00,
            0x20, // 32 pages > 16
        ];
        assert!(wasm_sandbox::WasmModule::parse(&oversized_mem).is_err());
    }

    #[test]
    fn python_plugins_are_not_presented_as_isolated() {
        let python = PluginRuntime::PythonWorker;
        assert!(!python.label().to_lowercase().contains("isolad"));
        let warning = python.trust_warning().unwrap();
        for risk in ["arquivos", "internet", "programas", "confia"] {
            assert!(warning.contains(risk), "{warning}");
        }
        assert!(PluginRuntime::WasmSandbox.trust_warning().is_none());
    }

    #[test]
    fn plugin_registry_enforces_permission_gating_and_runs_approved_wasm_plugin() {
        let tmp = std::env::temp_dir().join("trazo_plugin_test_6_7");
        let _ = std::fs::create_dir_all(&tmp);
        let wasm_path = tmp.join("calc.wasm");
        std::fs::write(&wasm_path, sample_wasm_add_module()).unwrap();

        let mut reg = PluginRegistry::new();
        reg.register(PluginManifest {
            id: "calc-wasm".to_owned(),
            name: "Calculadora WASM".to_owned(),
            version: "1.0.0".to_owned(),
            abi_version: PLUGIN_ABI_VERSION.to_owned(),
            runtime: PluginRuntime::WasmSandbox,
            entry_path: wasm_path.clone(),
            description: "Plugin de verificação WASM".to_owned(),
            permissions: vec![PluginPermission::ReadProject],
            commands: vec![PluginCommand {
                id: "calc".to_owned(),
                label: "Calcular soma WASM".to_owned(),
                description: String::new(),
                export_fn: Some("calc".to_owned()),
            }],
        })
        .unwrap();

        // Must fail before explicit user approval.
        let control = RunControl::default();
        assert!(
            reg.execute_command("calc-wasm", "calc", Value::Null, &[10, 5], &control)
                .is_err()
        );

        // Approve and run.
        reg.approve("calc-wasm");
        let resp = reg
            .execute_command("calc-wasm", "calc", Value::Null, &[10, 5], &control)
            .unwrap();
        assert!(resp.ok);
        assert_eq!(resp.value, Some(15));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
