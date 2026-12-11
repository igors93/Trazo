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
    ["python3", "python", "py"].into_iter().find(|&candidate| {
        Command::new(candidate)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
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
            preview(stderr.trim(), MAX_ERROR_CHARS)
        ));
    }

    parse_response(&String::from_utf8_lossy(&output.stdout))
}

/// The most characters of a plugin's error output shown to the person.
const MAX_ERROR_CHARS: usize = 2000;

/// The most characters of an unreadable reply quoted in the error.
const MAX_REPLY_CHARS: usize = 200;

/// The first `max` characters of `text`: cut by characters, never inside
/// one, as cutting by bytes did (review 8.2).
fn preview(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// The plugin's reply read from its standard output.
fn parse_response(stdout: &str) -> Result<PluginResponse, String> {
    let trimmed = stdout.trim();
    serde_json::from_str::<PluginResponse>(trimmed).map_err(|e| {
        format!(
            "Resposta JSON inválida do plugin Python: {e} (saída: {})",
            preview(trimmed, MAX_REPLY_CHARS)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unreadable_reply_is_quoted_without_cutting_a_character() {
        // Byte 200 falls inside the "é": slicing by bytes panicked here.
        let reply = format!("{}é{}", "a".repeat(199), "z".repeat(50));
        assert!(!reply.is_char_boundary(200));
        let error = parse_response(&reply).unwrap_err();
        let quoted = format!("{}é", "a".repeat(199));
        assert!(error.contains(&quoted), "{error}");
        assert!(!error.contains('z'));
        assert_eq!(preview("ação", 2), "aç");
    }
}
