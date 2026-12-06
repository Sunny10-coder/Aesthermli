//! Release checksum tool: writes and verifies `SHA256SUMS` lists.
//!
//! Used by `scripts/build.ps1` and the CI release job, and by the updater before
//! it swaps in a downloaded binary. Reuses the same in-crate SHA-256 the plugin
//! host verifies manifests with, so there is one implementation.
//!
//! ```text
//! aether-sums sum   <dir> [SHA256SUMS]   # write a list for the files in dir
//! aether-sums verify <SHA256SUMS> <file> # exit 1 on missing entry or mismatch
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn usage() -> String {
    "usage: aether-sums sum <dir> [out] | aether-sums verify <SHA256SUMS> <file>".into()
}

fn sum(dir: &Path, out: &Path) -> Result<(), String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().map(|t| t.is_file()).unwrap_or(false))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut text = String::new();
    for name in names {
        if name == "SHA256SUMS.txt" {
            continue;
        }
        let bytes = fs::read(dir.join(&name)).map_err(|e| format!("{name}: {e}"))?;
        text.push_str(&aether_ext::sums_line(&name, &aether_ext::sha256(&bytes)));
        text.push('\n');
    }
    fs::write(out, &text).map_err(|e| format!("{}: {e}", out.display()))?;
    print!("{text}");
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [cmd, dir] if cmd == "sum" => {
            let out = PathBuf::from(dir).join("SHA256SUMS.txt");
            sum(Path::new(dir), &out)
        }
        [cmd, dir, out] if cmd == "sum" => sum(Path::new(dir), Path::new(out)),
        [cmd, sums, file] if cmd == "verify" => fs::read_to_string(sums)
            .map_err(|e| format!("{sums}: {e}"))
            .and_then(|text| {
                let name = Path::new(file)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .ok_or_else(|| format!("{file}: no file name"))?;
                let bytes = fs::read(file).map_err(|e| format!("{file}: {e}"))?;
                aether_ext::verify(&text, &name, &bytes).map(|()| println!("{name}: ok"))
            }),
        _ => Err(usage()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("aether-sums: {message}");
            ExitCode::FAILURE
        }
    }
}
