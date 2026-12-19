//! Asynchronous LSP client over stdio.
//!
//! Each server runs as a child process. A writer task owns stdin, a reader task
//! owns stdout, and requests are multiplexed through a pending map keyed by
//! JSON-RPC id. `publishDiagnostics` notifications are cached per document URI.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use lsp_types::Diagnostic;
use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};

use crate::error::LspError;
use crate::framing::encode_message;

/// How to launch and initialize a language server.
#[derive(Debug, Clone, Default)]
pub struct LspServerConfig {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub root_uri: Option<String>,
    pub language_id: String,
    pub initialization_options: Option<Value>,
}

impl LspServerConfig {
    #[must_use]
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }
}

type PendingMap = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value, LspError>>>>>;
type DiagnosticsMap = Arc<Mutex<HashMap<String, Vec<Diagnostic>>>>;

/// A running language server.
pub struct LspClient {
    outbound: mpsc::UnboundedSender<Value>,
    pending: PendingMap,
    next_id: AtomicI64,
    diagnostics: DiagnosticsMap,
    child: Mutex<Option<Child>>,
    capabilities: Value,
    request_timeout: Duration,
}

impl LspClient {
    /// Spawn the server and perform the LSP `initialize` handshake.
    pub async fn start(config: LspServerConfig) -> Result<Self, LspError> {
        if config.program.is_empty() {
            return Err(LspError::Protocol("language server program is empty".into()));
        }
        let mut command = Command::new(&config.program);
        command
            .args(&config.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(cwd) = &config.cwd {
            command.current_dir(cwd);
        }
        for (key, value) in &config.env {
            command.env(key, value);
        }

        let mut child = command.spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| LspError::Protocol("server stdin unavailable".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| LspError::Protocol("server stdout unavailable".into()))?;
        let stderr = child.stderr.take();

        let (outbound, outbound_rx) = mpsc::unbounded_channel::<Value>();
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let diagnostics: DiagnosticsMap = Arc::new(Mutex::new(HashMap::new()));

        spawn_writer(stdin, outbound_rx);
        if let Some(stderr) = stderr {
            spawn_stderr_drain(stderr);
        }
        spawn_reader(
            stdout,
            outbound.clone(),
            pending.clone(),
            diagnostics.clone(),
        );

        let client = Self {
            outbound,
            pending,
            next_id: AtomicI64::new(1),
            diagnostics,
            child: Mutex::new(Some(child)),
            capabilities: Value::Null,
            request_timeout: Duration::from_secs(10),
        };

        let capabilities = client.initialize(&config).await?;
        Ok(client.with_capabilities(capabilities))
    }

    fn with_capabilities(mut self, capabilities: Value) -> Self {
        self.capabilities = capabilities;
        self
    }

    /// Server capabilities returned by `initialize`.
    #[must_use]
    pub fn capabilities(&self) -> &Value {
        &self.capabilities
    }

    async fn initialize(&self, config: &LspServerConfig) -> Result<Value, LspError> {
        let params = json!({
            "processId": std::process::id(),
            "clientInfo": { "name": "K0", "version": env!("CARGO_PKG_VERSION") },
            "rootUri": config.root_uri.clone(),
            "workspaceFolders": config.root_uri.as_ref().map(|uri| {
                json!([{ "uri": uri, "name": "workspace" }])
            }),
            "initializationOptions": config.initialization_options.clone(),
            "capabilities": {
                "textDocument": {
                    "synchronization": { "dynamicRegistration": false },
                    "hover": { "contentFormat": ["markdown", "plaintext"] },
                    "definition": { "linkSupport": true },
                    "completion": { "completionItem": { "snippetSupport": true } },
                    "publishDiagnostics": { "relatedInformation": true }
                },
                "workspace": { "workspaceFolders": true, "configuration": false }
            }
        });
        let result = self.request("initialize", params).await?;
        self.notify("initialized", json!({})).await?;
        Ok(result)
    }

    /// Send a request and await its response.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, LspError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().insert(id, sender);
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if self.outbound.send(message).is_err() {
            self.pending.lock().remove(&id);
            return Err(LspError::Closed);
        }
        match tokio::time::timeout(self.request_timeout, receiver).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => {
                self.pending.lock().remove(&id);
                Err(LspError::Closed)
            }
            Err(_) => {
                self.pending.lock().remove(&id);
                Err(LspError::Timeout(method.to_string()))
            }
        }
    }

    /// Send a notification (no response expected).
    pub async fn notify(&self, method: &str, params: Value) -> Result<(), LspError> {
        self.outbound
            .send(json!({ "jsonrpc": "2.0", "method": method, "params": params }))
            .map_err(|_| LspError::Closed)
    }

    pub async fn did_open(
        &self,
        uri: &str,
        language_id: &str,
        version: i64,
        text: &str,
    ) -> Result<(), LspError> {
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": language_id,
                    "version": version,
                    "text": text
                }
            }),
        )
        .await
    }

    /// Full-document synchronization (simplest correct strategy for MVP).
    pub async fn did_change(
        &self,
        uri: &str,
        version: i64,
        text: &str,
    ) -> Result<(), LspError> {
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": uri, "version": version },
                "contentChanges": [{ "text": text }]
            }),
        )
        .await
    }

    pub async fn did_close(&self, uri: &str) -> Result<(), LspError> {
        self.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        )
        .await
    }

    pub async fn hover(
        &self,
        uri: &str,
        line: u32,
        character: u32,
    ) -> Result<Value, LspError> {
        self.request(
            "textDocument/hover",
            json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character }
            }),
        )
        .await
    }

    pub async fn definition(
        &self,
        uri: &str,
        line: u32,
        character: u32,
    ) -> Result<Value, LspError> {
        self.request(
            "textDocument/definition",
            json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character }
            }),
        )
        .await
    }

    pub async fn completion(
        &self,
        uri: &str,
        line: u32,
        character: u32,
    ) -> Result<Value, LspError> {
        self.request(
            "textDocument/completion",
            json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
                "context": { "triggerKind": 1 }
            }),
        )
        .await
    }

    /// Cached diagnostics for a document URI.
    #[must_use]
    pub fn diagnostics(&self, uri: &str) -> Vec<Diagnostic> {
        self.diagnostics
            .lock()
            .get(uri)
            .cloned()
            .unwrap_or_default()
    }

    /// Snapshot of all cached diagnostics keyed by URI.
    #[must_use]
    pub fn all_diagnostics(&self) -> HashMap<String, Vec<Diagnostic>> {
        self.diagnostics.lock().clone()
    }

    #[must_use]
    pub fn is_alive(&self) -> bool {
        match self.child.lock().as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        }
    }

    /// Gracefully request shutdown, then kill the process if needed.
    pub async fn shutdown(&self) {
        let _ = self.request("shutdown", Value::Null).await;
        let _ = self.notify("exit", Value::Null).await;
        let child = {
            let mut guard = self.child.lock();
            guard.take()
        };
        if let Some(mut child) = child {
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            let _ = child.start_kill();
        }
        self.fail_pending();
    }

    fn fail_pending(&self) {
        let mut pending = self.pending.lock();
        for (_, sender) in pending.drain() {
            let _ = sender.send(Err(LspError::Closed));
        }
    }
}

fn spawn_writer(mut stdin: ChildStdin, mut receiver: mpsc::UnboundedReceiver<Value>) {
    tokio::spawn(async move {
        while let Some(value) = receiver.recv().await {
            let frame = match encode_message(&value) {
                Ok(frame) => frame,
                Err(error) => {
                    tracing::warn!(%error, "failed to encode LSP frame");
                    continue;
                }
            };
            if stdin.write_all(&frame).await.is_err() || stdin.flush().await.is_err() {
                break;
            }
        }
        let _ = stdin.shutdown().await;
    });
}

const MAX_STDERR_LINE_BYTES: usize = 4096;

fn spawn_stderr_drain(mut stderr: ChildStderr) {
    tokio::spawn(async move {
        let mut buffer = [0u8; 4096];
        let mut line: Vec<u8> = Vec::new();
        let emit = |line: &mut Vec<u8>| {
            if !line.is_empty() {
                tracing::debug!(
                    target: "k0_language::lsp",
                    "{}",
                    String::from_utf8_lossy(line).trim_end()
                );
                line.clear();
            }
        };
        loop {
            match stderr.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    for &byte in &buffer[..n] {
                        if byte == b'\n' {
                            emit(&mut line);
                        } else if line.len() < MAX_STDERR_LINE_BYTES {
                            line.push(byte);
                        }
                    }
                }
            }
        }
        emit(&mut line);
    });
}

fn spawn_reader(
    stdout: ChildStdout,
    outbound: mpsc::UnboundedSender<Value>,
    pending: PendingMap,
    diagnostics: DiagnosticsMap,
) {
    tokio::spawn(async move {
        let mut reader = BufReader::new(stdout);
        loop {
            match read_message(&mut reader).await {
                Ok(Some(message)) => handle_message(message, &outbound, &pending, &diagnostics),
                Ok(None) => break,
                Err(error) => {
                    tracing::debug!(%error, "LSP reader stopped");
                    break;
                }
            }
        }
        let mut pending = pending.lock();
        for (_, sender) in pending.drain() {
            let _ = sender.send(Err(LspError::Closed));
        }
    });
}

fn handle_message(
    message: Value,
    outbound: &mpsc::UnboundedSender<Value>,
    pending: &PendingMap,
    diagnostics: &DiagnosticsMap,
) {
    if let Some(method) = message.get("method").and_then(Value::as_str) {
        // Server-to-client request: acknowledge with a null result so the
        // server does not block waiting on us.
        if let Some(id) = message.get("id") {
            let response = json!({
                "jsonrpc": "2.0",
                "id": id.clone(),
                "result": Value::Null
            });
            let _ = outbound.send(response);
        }
        if method == "textDocument/publishDiagnostics" {
            if let Some(params) = message.get("params") {
                if let Some(uri) = params.get("uri").and_then(Value::as_str) {
                    let parsed = params
                        .get("diagnostics")
                        .and_then(|value| serde_json::from_value::<Vec<Diagnostic>>(value.clone()).ok())
                        .unwrap_or_default();
                    diagnostics.lock().insert(uri.to_string(), parsed);
                }
            }
        }
        return;
    }

    let Some(id) = message.get("id").and_then(Value::as_i64) else {
        return;
    };
    let Some(sender) = pending.lock().remove(&id) else {
        return;
    };
    if let Some(error) = message.get("error") {
        let code = error.get("code").and_then(Value::as_i64).unwrap_or(-1);
        let text = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error")
            .to_string();
        let _ = sender.send(Err(LspError::Rpc { code, message: text }));
    } else {
        let result = message.get("result").cloned().unwrap_or(Value::Null);
        let _ = sender.send(Ok(result));
    }
}

const MAX_HEADER_LINE_BYTES: usize = 4096;
const MAX_HEADER_COUNT: usize = 64;
const MAX_MESSAGE_BYTES: usize = 32 * 1024 * 1024;

async fn read_limited_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max: usize,
) -> Result<Option<Vec<u8>>, LspError> {
    let mut out = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return if out.is_empty() { Ok(None) } else { Ok(Some(out)) };
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            if out.len() + pos + 1 > max {
                return Err(LspError::Protocol("LSP header line too long".into()));
            }
            out.extend_from_slice(&available[..=pos]);
            reader.consume(pos + 1);
            return Ok(Some(out));
        }
        if out.len() + available.len() > max {
            return Err(LspError::Protocol("LSP header line too long".into()));
        }
        let len = available.len();
        out.extend_from_slice(available);
        reader.consume(len);
    }
}

async fn read_message<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> Result<Option<Value>, LspError> {
    let mut content_length = None;
    let mut header_count = 0usize;
    loop {
        let Some(raw) = read_limited_line(reader, MAX_HEADER_LINE_BYTES).await? else {
            return Ok(None);
        };
        let line = String::from_utf8(raw)
            .map_err(|_| LspError::Protocol("LSP header is not utf-8".into()))?;
        header_count += 1;
        if header_count > MAX_HEADER_COUNT {
            return Err(LspError::Protocol("too many LSP headers".into()));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.eq_ignore_ascii_case("Content-Length") {
                let parsed = value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| LspError::Protocol("invalid Content-Length".into()))?;
                if parsed > MAX_MESSAGE_BYTES {
                    return Err(LspError::Protocol(format!(
                        "LSP message exceeds maximum size ({parsed} > {MAX_MESSAGE_BYTES})"
                    )));
                }
                content_length = Some(parsed);
            }
        }
    }
    let length = content_length
        .ok_or_else(|| LspError::Protocol("missing Content-Length header".into()))?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).await?;
    Ok(Some(serde_json::from_slice(&body)?))
}

/// Manages one language server per workspace/language key.
#[derive(Default)]
pub struct LspManager {
    clients: Mutex<HashMap<String, Arc<LspClient>>>,
}

impl LspManager {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Return a live client for `key`, starting one if needed.
    pub async fn ensure(
        &self,
        key: impl Into<String>,
        config: LspServerConfig,
    ) -> Result<Arc<LspClient>, LspError> {
        let key = key.into();
        if let Some(existing) = self.clients.lock().get(&key).cloned() {
            if existing.is_alive() {
                return Ok(existing);
            }
            self.clients.lock().remove(&key);
        }
        let client = Arc::new(LspClient::start(config).await?);
        self.clients.lock().insert(key, Arc::clone(&client));
        Ok(client)
    }

    #[must_use]
    pub fn get(&self, key: &str) -> Option<Arc<LspClient>> {
        self.clients.lock().get(key).cloned()
    }

    pub fn remove(&self, key: &str) -> Option<Arc<LspClient>> {
        self.clients.lock().remove(key)
    }

    pub async fn shutdown_all(&self) {
        let clients = {
            let mut guard = self.clients.lock();
            guard.drain().map(|(_, client)| client).collect::<Vec<_>>()
        };
        for client in clients {
            client.shutdown().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framing::decode_message;

    #[test]
    fn encode_and_decode_round_trip() {
        let message = json!({ "jsonrpc": "2.0", "id": 7, "result": null });
        let frame = encode_message(&message).unwrap();
        let (decoded, consumed) = decode_message(&frame).unwrap().unwrap();
        assert_eq!(decoded, message);
        assert_eq!(consumed, frame.len());
    }

    #[test]
    fn invalid_config_is_rejected() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let result = runtime.block_on(LspClient::start(LspServerConfig::default()));
        assert!(matches!(result, Err(LspError::Protocol(_))));
    }
}
