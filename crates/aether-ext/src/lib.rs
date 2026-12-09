//! Extensions: the manifest, the wire protocol and the plugin host.
//!
//! Extensions run out of process. The host writes one JSON request per line to
//! the plugin's stdin and reads one JSON response per line, enforcing a timeout
//! and an output cap; a plugin that hangs or floods is killed, and core keeps
//! running. Manifests declare exactly which capabilities the host will grant.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// A capability a plugin may ask for. Unknown names fail validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Read the search index.
    ReadIndex,
    /// Read clipboard text.
    ClipboardRead,
    /// Write clipboard text.
    ClipboardWrite,
    /// Show notifications.
    Notify,
    /// Invoke whitelisted shell commands.
    RunCommands,
    /// Read window titles.
    WindowTitles,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::ReadIndex => "read_index",
            Capability::ClipboardRead => "clipboard_read",
            Capability::ClipboardWrite => "clipboard_write",
            Capability::Notify => "notify",
            Capability::RunCommands => "run_commands",
            Capability::WindowTitles => "window_titles",
        }
    }

    pub fn parse(name: &str) -> Option<Capability> {
        Some(match name {
            "read_index" => Capability::ReadIndex,
            "clipboard_read" => Capability::ClipboardRead,
            "clipboard_write" => Capability::ClipboardWrite,
            "notify" => Capability::Notify,
            "run_commands" => Capability::RunCommands,
            "window_titles" => Capability::WindowTitles,
            _ => return None,
        })
    }
}

/// `aether-extension.toml`.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    /// Executable, relative to the extension folder.
    pub entry: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

fn default_timeout() -> u64 {
    2000
}

/// A validated manifest: capabilities resolved, paths checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Extension {
    pub manifest: Manifest,
    pub capabilities: Vec<Capability>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    Parse(String),
    BadId(String),
    BadVersion(String),
    MissingEntry(String),
    UnknownCapability(String),
    TimeoutOutOfRange(u64),
}

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ManifestError::Parse(e) => write!(f, "manifest does not parse: {e}"),
            ManifestError::BadId(id) => write!(f, "invalid extension id: {id}"),
            ManifestError::BadVersion(v) => write!(f, "invalid version: {v}"),
            ManifestError::MissingEntry(entry) => write!(f, "entry not found: {entry}"),
            ManifestError::UnknownCapability(cap) => write!(f, "unknown capability: {cap}"),
            ManifestError::TimeoutOutOfRange(ms) => {
                write!(f, "timeout {ms} ms is outside 100..=30000")
            }
        }
    }
}

impl std::error::Error for ManifestError {}

/// Parses and validates a manifest. `root` is the extension's folder; the entry
/// must exist inside it (no absolute paths, no `..`), so a manifest cannot point
/// the host at an arbitrary binary.
pub fn validate(text: &str, root: &std::path::Path) -> Result<Extension, ManifestError> {
    let manifest: Manifest =
        toml::from_str(text).map_err(|e| ManifestError::Parse(e.to_string()))?;
    if manifest.id.is_empty()
        || !manifest
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
    {
        return Err(ManifestError::BadId(manifest.id));
    }
    if manifest.version.split('.').count() < 2
        || manifest
            .version
            .split('.')
            .any(|p| p.parse::<u32>().is_err())
    {
        return Err(ManifestError::BadVersion(manifest.version));
    }
    if manifest.timeout_ms < 100 || manifest.timeout_ms > 30_000 {
        return Err(ManifestError::TimeoutOutOfRange(manifest.timeout_ms));
    }
    if manifest.entry.is_empty()
        || manifest.entry.contains("..")
        || std::path::Path::new(&manifest.entry).is_absolute()
    {
        return Err(ManifestError::MissingEntry(manifest.entry));
    }
    let entry = root.join(&manifest.entry);
    if !entry.is_file() {
        return Err(ManifestError::MissingEntry(manifest.entry));
    }
    let mut capabilities = Vec::new();
    for name in &manifest.capabilities {
        match Capability::parse(name) {
            Some(cap) => capabilities.push(cap),
            None => return Err(ManifestError::UnknownCapability(name.clone())),
        }
    }
    Ok(Extension {
        manifest,
        capabilities,
    })
}

/// One request from core to a plugin.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Request {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

/// The plugin's answer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Response {
    pub id: u64,
    #[serde(default)]
    pub result: serde_json::Value,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug)]
pub enum HostError {
    Spawn(std::io::Error),
    Io(std::io::Error),
    Timeout(u64),
    Crashed,
    BadResponse(String),
    NotAllowed(String),
    TooLarge(usize),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HostError::Spawn(e) => write!(f, "cannot start plugin: {e}"),
            HostError::Io(e) => write!(f, "plugin io: {e}"),
            HostError::Timeout(ms) => write!(f, "plugin timed out after {ms} ms"),
            HostError::Crashed => write!(f, "plugin exited"),
            HostError::BadResponse(text) => write!(f, "unreadable response: {text}"),
            HostError::NotAllowed(what) => write!(f, "not allowed: {what}"),
            HostError::TooLarge(bytes) => write!(f, "response of {bytes} bytes is too large"),
        }
    }
}

impl std::error::Error for HostError {}

/// Resolves a manifest entry to a real path inside the extension folder.
///
/// Canonicalising both sides catches the case `validate` cannot see: a symlink
/// inside the folder that points at a binary elsewhere on the disk.
fn resolve_entry(
    extension: &Extension,
    root: &std::path::Path,
) -> Result<std::path::PathBuf, HostError> {
    let root = root
        .canonicalize()
        .map_err(|e| HostError::NotAllowed(format!("extension folder: {e}")))?;
    let entry = root
        .join(&extension.manifest.entry)
        .canonicalize()
        .map_err(|e| HostError::NotAllowed(format!("entry: {e}")))?;
    if !entry.starts_with(&root) {
        return Err(HostError::NotAllowed(format!(
            "entry {} is outside the extension folder",
            entry.display()
        )));
    }
    Ok(entry)
}

/// The only variables a plugin process inherits.
///
/// Everything else is dropped before the child starts, so an extension cannot
/// read the host's tokens or credentials out of its environment.
fn child_environment() -> Vec<(String, String)> {
    const PASSED_ON: &[&str] = &[
        "PATH",
        "SYSTEMROOT",
        "WINDIR",
        "TEMP",
        "TMP",
        "TMPDIR",
        "HOME",
        "USERPROFILE",
        "LANG",
        "LC_ALL",
        "TERM",
    ];
    PASSED_ON
        .iter()
        .filter_map(|key| {
            std::env::var(key)
                .ok()
                .map(|value| (key.to_string(), value))
        })
        .collect()
}

/// The command that starts a plugin entry.
///
/// A native executable is started directly. On Windows a `.cmd` or `.bat`
/// entry cannot be started by `CreateProcess`, so it runs through `cmd.exe`,
/// the same way the user would start it; on Unix a script's shebang does that
/// job and the entry runs as it is.
#[cfg(windows)]
fn is_extension(entry: &std::path::Path, wanted: &str) -> bool {
    entry
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(wanted))
}

fn launch_command(entry: &std::path::Path) -> Command {
    #[cfg(windows)]
    {
        let script = is_extension(entry, "cmd") || is_extension(entry, "bat");
        if script {
            let mut command = Command::new("cmd.exe");
            command.arg("/D").arg("/S").arg("/C").arg(entry);
            return command;
        }
        if is_extension(entry, "ps1") {
            let mut command = Command::new("powershell.exe");
            command
                .arg("-NoProfile")
                .arg("-NonInteractive")
                .arg("-ExecutionPolicy")
                .arg("Bypass")
                .arg("-File")
                .arg(entry);
            return command;
        }
    }
    Command::new(entry)
}

/// A running plugin process.
pub struct PluginHost {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: Option<BufReader<ChildStdout>>,
    timeout: Duration,
    max_output: usize,
    next_id: u64,
    granted: Vec<Capability>,
    requests: u64,
}

impl PluginHost {
    pub fn spawn(extension: &Extension, root: &std::path::Path) -> Result<PluginHost, HostError> {
        let entry = resolve_entry(extension, root)?;
        let mut command = launch_command(&entry);
        command
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            // A plugin must not inherit the host's environment: it carries API
            // keys, tokens and paths that a third-party extension has no claim
            // on. Only the variables a program needs to start are passed on.
            .env_clear();
        for (key, value) in child_environment() {
            command.env(key, value);
        }
        let mut child = command.spawn().map_err(HostError::Spawn)?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().map(BufReader::new);
        Ok(PluginHost {
            child,
            stdin,
            stdout,
            timeout: Duration::from_millis(extension.manifest.timeout_ms),
            max_output: 1 << 20,
            next_id: 1,
            granted: extension.capabilities.clone(),
            requests: 0,
        })
    }

    /// Calls a plugin method. The call is bounded by the manifest timeout and
    /// the response by [`PluginHost::max_output`]; either limit kills the plugin.
    pub fn call(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, HostError> {
        if method == "run_command" && !self.granted.contains(&Capability::RunCommands) {
            return Err(HostError::NotAllowed(method.to_string()));
        }
        let id = self.next_id;
        self.next_id += 1;
        let request = Request {
            id,
            method: method.to_string(),
            params,
        };
        let mut line =
            serde_json::to_string(&request).map_err(|e| HostError::BadResponse(e.to_string()))?;
        line.push('\n');
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(HostError::Crashed);
        };
        stdin.write_all(line.as_bytes()).map_err(HostError::Io)?;
        stdin.flush().map_err(HostError::Io)?;
        self.requests += 1;

        let Some(stdout) = self.stdout.take() else {
            return Err(HostError::Crashed);
        };
        let limit = self.max_output;
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = stdout;
            // The read stops one byte past the limit: a plugin that never sends
            // a newline cannot grow the host's memory without bound.
            let mut buffer = Vec::new();
            let outcome = match reader
                .by_ref()
                .take(limit as u64 + 1)
                .read_until(b'\n', &mut buffer)
            {
                Ok(0) => Err(HostError::Crashed),
                Ok(_) => Ok(buffer),
                Err(e) => Err(HostError::Io(e)),
            };
            let _ = sender.send((outcome, reader));
        });
        match receiver.recv_timeout(self.timeout) {
            Ok((outcome, reader)) => {
                self.stdout = Some(reader);
                let bytes = outcome?;
                let text = String::from_utf8(bytes)
                    .map_err(|_| HostError::BadResponse("response is not UTF-8".into()))?;
                if text.len() > self.max_output {
                    let _ = self.child.kill();
                    return Err(HostError::TooLarge(text.len()));
                }
                let response: Response = serde_json::from_str(&text)
                    .map_err(|_| HostError::BadResponse(text.trim().to_string()))?;
                if response.id != id {
                    return Err(HostError::BadResponse(format!(
                        "expected id {id}, got {}",
                        response.id
                    )));
                }
                match response.error {
                    Some(error) => Err(HostError::BadResponse(error)),
                    None => Ok(response.result),
                }
            }
            Err(_) => {
                // A hung plugin is killed; the caller sees a timeout, never a hang.
                let _ = self.child.kill();
                Err(HostError::Timeout(self.timeout.as_millis() as u64))
            }
        }
    }

    pub fn capabilities(&self) -> &[Capability] {
        &self.granted
    }

    pub fn requests(&self) -> u64 {
        self.requests
    }

    /// Stops the plugin; the host never leaves a child behind.
    pub fn shutdown(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for PluginHost {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// SHA-256 of a manifest or a download.
///
/// Uses the maintained `sha2` crate rather than a hand-rolled digest: this
/// function decides whether an update is trusted, so it must be constant-time
/// correct and audited, not merely correct on the sample vectors.
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

/// Lowercase hex of a checksum.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `SHA256SUMS` line: `<hex>  <file>`.
pub fn sums_line(path: &str, digest: &[u8; 32]) -> String {
    format!("{}  {path}", hex(digest))
}

/// Verifies a downloaded file against a `SHA256SUMS` list. Missing entries and
/// mismatches are both failures, so an attacker cannot drop a line to skip it.
pub fn verify(sums: &str, path: &str, bytes: &[u8]) -> Result<(), String> {
    let expected = sums
        .lines()
        .filter_map(|line| line.split_once("  "))
        .find(|(_, name)| name.trim() == path)
        .map(|(digest, _)| digest.trim().to_ascii_lowercase())
        .ok_or_else(|| format!("{path} is not listed in SHA256SUMS"))?;
    let actual = hex(&sha256(bytes));
    if actual == expected {
        Ok(())
    } else {
        Err(format!("{path} checksum mismatch: {actual} != {expected}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plugin entry is a native executable the platform can start: a script
    /// with a shebang on Unix, a batch file on Windows.
    #[cfg(windows)]
    const ENTRY: &str = "plugin.ps1";
    #[cfg(not(windows))]
    const ENTRY: &str = "plugin.sh";

    /// Timeout for the interactive tests: PowerShell takes a moment to start,
    /// so a round trip gets more room than the kill test needs.
    #[cfg(windows)]
    const CALL_TIMEOUT_MS: u64 = 10_000;
    #[cfg(not(windows))]
    const CALL_TIMEOUT_MS: u64 = 800;

    fn write_manifest(
        root: &std::path::Path,
        entry_body: &str,
        manifest: &str,
    ) -> std::path::PathBuf {
        std::fs::create_dir_all(root).unwrap();
        let entry = root.join(ENTRY);
        std::fs::write(&entry, entry_body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = root.join("aether-extension.toml");
        std::fs::write(&path, manifest).unwrap();
        path
    }

    /// A plugin entry that starts and then exits: enough for manifest tests.
    #[cfg(windows)]
    fn idle_plugin() -> &'static str {
        "# exits immediately\r\n"
    }
    #[cfg(not(windows))]
    fn idle_plugin() -> &'static str {
        "#!/bin/sh\n"
    }

    /// A plugin that answers every request with {"id": <same>, "result": ...}.
    #[cfg(not(windows))]
    fn echo_plugin() -> &'static str {
        "#!/bin/sh\nwhile IFS= read -r line; do\n  id=$(printf '%s' \"$line\" | sed -n 's/.*\"id\":\\([0-9]*\\).*/\\1/p')\n  printf '{\"id\":%s,\"result\":\"pong\"}\\n' \"$id\"\ndone\n"
    }
    #[cfg(windows)]
    fn echo_plugin() -> &'static str {
        "$ErrorActionPreference = 'Stop'\r\n$out = [Console]::Out\r\nwhile ($null -ne ($line = [Console]::In.ReadLine())) {\r\n  if ($line -match '\"id\"\\s*:\\s*(\\d+)') {\r\n    $out.WriteLine('{\"id\":' + $Matches[1] + ',\"result\":\"pong\"}')\r\n    $out.Flush()\r\n  }\r\n}\r\n"
    }

    #[cfg(not(windows))]
    fn sleepy_plugin() -> &'static str {
        "#!/bin/sh\nsleep 5\n"
    }
    #[cfg(windows)]
    fn sleepy_plugin() -> &'static str {
        "Start-Sleep -Seconds 5\r\n"
    }

    fn good_manifest(timeout_ms: u64) -> String {
        format!(
            r#"
id = "com.example.ping"
name = "Ping"
version = "1.0.0"
entry = "{ENTRY}"
capabilities = ["notify"]
timeout_ms = {timeout_ms}
"#
        )
    }

    const TIMEOUT_MS: u64 = 800;

    #[test]
    fn manifest_validates_and_resolves_capabilities() {
        let dir = std::env::temp_dir().join(format!("aether-ext-{}", std::process::id()));
        let path = write_manifest(&dir, idle_plugin(), &good_manifest(TIMEOUT_MS));
        let text = std::fs::read_to_string(&path).unwrap();
        let ext = validate(&text, &dir).unwrap();
        assert_eq!(ext.manifest.id, "com.example.ping");
        assert_eq!(ext.capabilities, vec![Capability::Notify]);
    }

    #[test]
    fn manifests_that_escape_the_folder_or_name_bad_values_are_rejected() {
        let dir = std::env::temp_dir().join(format!("aether-ext-bad-{}", std::process::id()));
        let good = good_manifest(TIMEOUT_MS);
        write_manifest(&dir, idle_plugin(), &good);
        let cases = [
            good.replace("com.example.ping", "Bad Id!"),
            good.replace("1.0.0", "beta"),
            good.replace(&format!("timeout_ms = {TIMEOUT_MS}"), "timeout_ms = 5"),
            good.replace(ENTRY, "../evil.sh"),
            good.replace("notify", "root_access"),
        ];
        for text in cases {
            assert!(validate(&text, &dir).is_err(), "should reject: {text}");
        }
        let missing = good.replace(ENTRY, "absent.sh");
        assert!(validate(&missing, &dir).is_err());
    }

    #[test]
    fn host_round_trips_requests() {
        let dir = std::env::temp_dir().join(format!("aether-ext-echo-{}", std::process::id()));
        let path = write_manifest(&dir, echo_plugin(), &good_manifest(CALL_TIMEOUT_MS));
        let text = std::fs::read_to_string(&path).unwrap();
        let ext = validate(&text, &dir).unwrap();
        let mut host = PluginHost::spawn(&ext, &dir).unwrap();
        let reply = host.call("ping", serde_json::json!({})).unwrap();
        assert_eq!(reply, serde_json::json!("pong"));
        assert_eq!(host.requests(), 1);
        host.shutdown();
    }

    #[test]
    fn hung_plugin_times_out_and_is_killed() {
        let dir = std::env::temp_dir().join(format!("aether-ext-slow-{}", std::process::id()));
        let path = write_manifest(&dir, sleepy_plugin(), &good_manifest(TIMEOUT_MS));
        let text = std::fs::read_to_string(&path).unwrap();
        let ext = validate(&text, &dir).unwrap();
        let mut host = PluginHost::spawn(&ext, &dir).unwrap();
        let started = std::time::Instant::now();
        match host.call("ping", serde_json::json!({})) {
            Err(HostError::Timeout(ms)) => assert_eq!(ms, TIMEOUT_MS),
            other => panic!("expected a timeout, got {other:?}"),
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
    }

    #[test]
    fn ungranted_capabilities_are_refused_before_the_plugin_runs() {
        let dir = std::env::temp_dir().join(format!("aether-ext-cap-{}", std::process::id()));
        let path = write_manifest(&dir, echo_plugin(), &good_manifest(CALL_TIMEOUT_MS));
        let text = std::fs::read_to_string(&path).unwrap();
        let ext = validate(&text, &dir).unwrap();
        let mut host = PluginHost::spawn(&ext, &dir).unwrap();
        assert!(matches!(
            host.call("run_command", serde_json::json!({"cmd": "rm -rf /"})),
            Err(HostError::NotAllowed(_))
        ));
    }

    #[test]
    fn sha256_matches_published_vectors() {
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha256(b"The quick brown fox jumps over the lazy dog")),
            "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592"
        );
    }

    #[test]
    fn sums_lines_verify_and_missing_entries_fail() {
        let digest = sha256(b"payload");
        let sums = sums_line("aether-shell.exe", &digest);
        assert!(verify(&sums, "aether-shell.exe", b"payload").is_ok());
        assert!(verify(&sums, "aether-shell.exe", b"tampered").is_err());
        assert!(verify(&sums, "other.exe", b"payload").is_err());
    }
}
