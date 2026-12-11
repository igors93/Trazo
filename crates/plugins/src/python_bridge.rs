//! Python add-in worker bridge over JSON-RPC stdin/stdout
//! (`ROADMAP T-52`, Phase 6.7).
//!
//! Launches Python with `-I` (isolated mode: ignores `PYTHONPATH`, user site
//! directories and environment tampering) so add-ins run cleanly over
//! Trazo's transactional JSON command protocol. `-I` is not a security
//! sandbox (review 8.3): the script can still use files, the network and
//! other programs with the person's own rights, which is why the permission
//! prompt says so.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::{PluginRequest, PluginResponse, RunControl};

/// The most bytes kept from a plugin's output or error stream; the rest is
/// read and dropped, so the plugin never waits on a full pipe.
const MAX_STREAM_BYTES: usize = 16 * 1024 * 1024;

/// How long to wait for a stream to close once the process has ended: a
/// program the plugin started may still hold it open.
const STREAM_GRACE: Duration = Duration::from_secs(2);

/// How often the process is checked while it runs.
const POLL: Duration = Duration::from_millis(20);

/// Reads `stream` to its end on a thread of its own, keeping at most
/// [`MAX_STREAM_BYTES`].
fn drain(mut stream: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut kept = Vec::new();
        let mut chunk = [0_u8; 64 * 1024];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = MAX_STREAM_BYTES.saturating_sub(kept.len());
                    kept.extend_from_slice(&chunk[..n.min(room)]);
                }
            }
        }
        let _ = tx.send(kept);
    });
    rx
}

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

/// Executes a Python add-in script (`python -I <script>`), feeding
/// `request` as JSON on stdin and parsing a [`PluginResponse`] JSON object
/// from stdout. The request is written and both output streams are read on
/// threads of their own, so neither side can block the other on a full
/// pipe, and the process is ended when `control` is cancelled or its
/// deadline passes (review 8.1).
pub fn run_python_plugin(
    script_path: &Path,
    request: &PluginRequest,
    control: &RunControl,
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
        .map_err(|e| format!("Falha ao iniciar o plugin Python: {e}"))?;

    // A plugin that never reads its input makes this write wait until the
    // process ends; it then fails and the thread goes.
    if let Some(mut stdin) = child.stdin.take() {
        thread::spawn(move || {
            let _ = stdin.write_all(payload.as_bytes());
            let _ = stdin.write_all(b"\n");
        });
    }
    let stdout = child.stdout.take().map(drain);
    let stderr = child.stderr.take().map(drain);

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Falha ao aguardar plugin Python: {e}"));
            }
        }
        let stop = if control.is_cancelled() {
            Some("Plugin Python cancelado; o processo foi encerrado.".to_owned())
        } else if started.elapsed() >= control.timeout {
            Some(format!(
                "Plugin Python passou de {} s sem terminar; o processo foi encerrado.",
                control.timeout.as_secs()
            ))
        } else {
            None
        };
        if let Some(reason) = stop {
            let _ = child.kill();
            let _ = child.wait();
            return Err(reason);
        }
        thread::sleep(POLL);
    };
    let collect = |stream: Option<mpsc::Receiver<Vec<u8>>>| {
        stream
            .and_then(|rx| rx.recv_timeout(STREAM_GRACE).ok())
            .unwrap_or_default()
    };
    let (stdout, stderr) = (collect(stdout), collect(stderr));

    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr);
        return Err(format!(
            "Plugin Python retornou erro ({status}): {}",
            preview(stderr.trim(), MAX_ERROR_CHARS)
        ));
    }

    parse_response(&String::from_utf8_lossy(&stdout))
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
    use crate::PLUGIN_ABI_VERSION;
    use serde_json::{Value, json};

    /// A script written to a folder of its own, or `None` without Python.
    fn script(name: &str, body: &str) -> Option<std::path::PathBuf> {
        find_python()?;
        let dir = std::env::temp_dir().join(format!(
            "trazo-plugin-{}-{name}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join(format!("{name}.py"));
        std::fs::write(&path, body).ok()?;
        Some(path)
    }

    fn request(summary: Value) -> PluginRequest {
        PluginRequest {
            abi_version: PLUGIN_ABI_VERSION.to_owned(),
            plugin_id: "teste".to_owned(),
            command_id: "rodar".to_owned(),
            project_summary: summary,
            args: Value::Null,
        }
    }

    #[test]
    fn a_plugin_that_never_ends_is_stopped_at_its_deadline_or_when_cancelled() {
        let Some(path) = script("loop", "while True:\n    pass\n") else {
            return;
        };
        let started = Instant::now();
        let error = run_python_plugin(
            &path,
            &request(Value::Null),
            &RunControl::with_timeout(Duration::from_millis(800)),
        )
        .unwrap_err();
        assert!(error.contains("encerrado"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(20));

        let control = RunControl::with_timeout(Duration::from_secs(120));
        let stopper = control.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));
            stopper.cancel();
        });
        let started = Instant::now();
        let error = run_python_plugin(&path, &request(Value::Null), &control).unwrap_err();
        assert!(error.contains("cancelado"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn a_plugin_that_writes_before_reading_cannot_deadlock_the_pipes() {
        // 2 MB to stderr before reading 2 MB of request: writing the request
        // and then waiting used to leave both sides blocked on full pipes.
        let body = "import sys, json\n\
                    sys.stderr.write('x' * 2_000_000)\n\
                    sys.stderr.flush()\n\
                    request = json.loads(sys.stdin.readline())\n\
                    size = len(request['project_summary']['blob'])\n\
                    print(json.dumps({'ok': True, 'message': 'lido', 'value': size}))\n";
        let Some(path) = script("chatty", body) else {
            return;
        };
        let response = run_python_plugin(
            &path,
            &request(json!({ "blob": "y".repeat(2_000_000) })),
            &RunControl::with_timeout(Duration::from_secs(60)),
        )
        .unwrap();
        assert!(response.ok);
        assert_eq!(response.value, Some(2_000_000));
    }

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
