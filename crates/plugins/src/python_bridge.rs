//! Isolated Python add-in worker bridge over JSON-RPC stdin/stdout
//! (`ROADMAP T-52`, Phase 6.7).
//!
//! Launches Python with `-I` (isolated mode: ignores `PYTHONPATH`, user site
//! directories, and environment tampering) so add-ins execute cleanly over
//! Trazo's transactional JSON command protocol.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::{PluginRequest, PluginResponse};

/// Locate an available Python 3 interpreter on the host.
pub fn find_python() -> Option<&'static str> {
    for candidate in ["python3", "python", "py"] {
        if Command::new(candidate)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            return Some(candidate);
        }
    }
    None
}

/// Executes an isolated Python add-in script (`python -I <script>`), feeding
/// `request` as JSON on stdin and parsing a [`PluginResponse`] JSON object from stdout.
pub fn run_python_plugin(
    script_path: &Path,
    request: &PluginRequest,
) -> Result<PluginResponse, String> {
    if !script_path.exists() {
        return Err(format!(
            "Script Python de plugin não encontrado: {}",
            script_path.display()
        ));
    }
    let python = find_python()
        .ok_or_else(|| "Python 3 não encontrado no PATH do sistema (python3/python).".to_owned())?;
    let payload = serde_json::to_string(request)
        .map_err(|e| format!("Falha ao serializar requisição de plugin: {e}"))?;

    let mut cmd = Command::new(python);
    if python == "py" {
        cmd.arg("-3");
    }
    let mut child = cmd
        .arg("-I")
        .arg(script_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Falha ao iniciar worker Python isolado: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(payload.as_bytes())
            .map_err(|e| format!("Falha ao enviar JSON ao plugin Python: {e}"))?;
        let _ = stdin.write_all(b"\n");
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("Falha ao aguardar plugin Python: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Plugin Python retornou erro ({}): {}",
            output.status,
            stderr.trim()
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim();
    serde_json::from_str::<PluginResponse>(trimmed).map_err(|e| {
        format!(
            "Resposta JSON inválida do plugin Python: {e} (saída: {})",
            &trimmed[..trimmed.len().min(200)]
        )
    })
}
