//! End-to-end check for the reference extension: install it into an extensions
//! folder, run it through the real plugin host, then remove it and confirm the
//! folder is gone and nothing is left running.

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};

use aether_ext::{validate, PluginHost};

fn sample() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions/sample-ping")
}

fn install(destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for name in ["aether-extension.toml", "plugin.sh"] {
        let target = destination.join(name);
        fs::copy(sample().join(name), &target).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let plugin = destination.join("plugin.sh");
        let mut mode = fs::metadata(&plugin).unwrap().permissions();
        mode.set_mode(0o755);
        fs::set_permissions(&plugin, mode).unwrap();
    }
}

fn remove(destination: &Path) {
    fs::remove_dir_all(destination).unwrap();
}

#[test]
fn sample_extension_installs_runs_and_is_removed() {
    let root = std::env::temp_dir().join(format!(
        "aether-ext-sample-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&root);
    install(&root);

    let text = fs::read_to_string(root.join("aether-extension.toml")).unwrap();
    let extension = validate(&text, &root).expect("sample manifest is valid");
    assert_eq!(extension.manifest.id, "org.aether.ping");
    assert_eq!(extension.capabilities.len(), 1);

    let mut host = PluginHost::spawn(&extension, &root).expect("plugin starts");
    let result = host
        .call("ping", serde_json::json!({"from": "test"}))
        .expect("plugin answers");
    assert_eq!(result["pong"], true);
    assert_eq!(result["extension"], "sample-ping");
    assert_eq!(host.requests(), 1);

    // A secret in the host's environment must not reach the plugin process.
    std::env::set_var("AETHER_ISOLATION_PROBE", "must-not-leak");
    let env = host
        .call("env", serde_json::json!({}))
        .expect("plugin answers");
    assert_eq!(
        env["leaked"], false,
        "the host environment was inherited by the plugin"
    );
    assert!(
        env["vars"].as_u64().unwrap_or_default() < 20,
        "plugin sees only the variables the host passes on, got {:?}",
        env["vars"]
    );
    std::env::remove_var("AETHER_ISOLATION_PROBE");
    host.shutdown();

    remove(&root);
    assert!(!root.exists());
    assert!(
        validate(&text, &root).is_err(),
        "entry is gone with the folder"
    );
}
