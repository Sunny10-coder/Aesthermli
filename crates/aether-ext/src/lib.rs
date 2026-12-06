//! Extensions: the manifest, the wire protocol and the plugin host.
//!
//! Extensions run out of process. The host writes one JSON request per line to
//! the plugin's stdin and reads one JSON response per line, enforcing a timeout
//! and an output cap; a plugin that hangs or floods is killed, and core keeps
//! running. Manifests declare exactly which capabilities the host will grant.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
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
        let entry = root.join(&extension.manifest.entry);
        let mut child = Command::new(&entry)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(HostError::Spawn)?;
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
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = stdout;
            let mut buffer = String::new();
            let outcome = match reader.read_line(&mut buffer) {
                Ok(0) => Err(HostError::Crashed),
                Ok(_) => Ok(buffer),
                Err(e) => Err(HostError::Io(e)),
            };
            let _ = sender.send((outcome, reader));
        });
        match receiver.recv_timeout(self.timeout) {
            Ok((outcome, reader)) => {
                self.stdout = Some(reader);
                let text = outcome?;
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

/// SHA-256, for manifest and update checksums (dependency-free on purpose: the
/// updater must not need a crypto stack to verify a download).
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut data = bytes.to_vec();
    let bit_len = (bytes.len() as u64) * 8;
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in data.chunks(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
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

    fn write_manifest(
        root: &std::path::Path,
        entry_body: &str,
        manifest: &str,
    ) -> std::path::PathBuf {
        std::fs::create_dir_all(root).unwrap();
        let entry = root.join("plugin.sh");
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

    /// A plugin that answers every request with {"id": <same>, "result": ...}.
    fn echo_plugin() -> &'static str {
        "#!/bin/sh\nwhile IFS= read -r line; do\n  id=$(printf '%s' \"$line\" | sed -n 's/.*\"id\":\\([0-9]*\\).*/\\1/p')\n  printf '{\"id\":%s,\"result\":\"pong\"}\\n' \"$id\"\ndone\n"
    }

    fn sleepy_plugin() -> &'static str {
        "#!/bin/sh\nsleep 5\n"
    }

    const GOOD: &str = r#"
id = "com.example.ping"
name = "Ping"
version = "1.0.0"
entry = "plugin.sh"
capabilities = ["notify"]
timeout_ms = 800
"#;

    #[test]
    fn manifest_validates_and_resolves_capabilities() {
        let dir = std::env::temp_dir().join(format!("aether-ext-{}", std::process::id()));
        let path = write_manifest(&dir, "#!/bin/sh\n", GOOD);
        let text = std::fs::read_to_string(&path).unwrap();
        let ext = validate(&text, &dir).unwrap();
        assert_eq!(ext.manifest.id, "com.example.ping");
        assert_eq!(ext.capabilities, vec![Capability::Notify]);
    }

    #[test]
    fn manifests_that_escape_the_folder_or_name_bad_values_are_rejected() {
        let dir = std::env::temp_dir().join(format!("aether-ext-bad-{}", std::process::id()));
        write_manifest(&dir, "#!/bin/sh\n", GOOD);
        let cases = [
            GOOD.replace("com.example.ping", "Bad Id!"),
            GOOD.replace("1.0.0", "beta"),
            GOOD.replace("timeout_ms = 800", "timeout_ms = 5"),
            GOOD.replace("plugin.sh", "../evil.sh"),
            GOOD.replace("notify", "root_access"),
        ];
        for text in cases {
            assert!(validate(&text, &dir).is_err(), "should reject: {text}");
        }
        let missing = GOOD.replace("plugin.sh", "absent.sh");
        assert!(validate(&missing, &dir).is_err());
    }

    #[test]
    fn host_round_trips_requests() {
        let dir = std::env::temp_dir().join(format!("aether-ext-echo-{}", std::process::id()));
        let path = write_manifest(&dir, echo_plugin(), GOOD);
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
        let path = write_manifest(&dir, sleepy_plugin(), GOOD);
        let text = std::fs::read_to_string(&path).unwrap();
        let ext = validate(&text, &dir).unwrap();
        let mut host = PluginHost::spawn(&ext, &dir).unwrap();
        let started = std::time::Instant::now();
        match host.call("ping", serde_json::json!({})) {
            Err(HostError::Timeout(ms)) => assert_eq!(ms, 800),
            other => panic!("expected a timeout, got {other:?}"),
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
    }

    #[test]
    fn ungranted_capabilities_are_refused_before_the_plugin_runs() {
        let dir = std::env::temp_dir().join(format!("aether-ext-cap-{}", std::process::id()));
        let path = write_manifest(&dir, echo_plugin(), GOOD);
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
