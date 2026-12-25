//! Builds the game as one HTML file that needs nothing else.
//!
//! `cargo run -p arena --bin page` writes `target/arena/index.html`.

use std::path::Path;
use std::process::{Command, ExitCode};
use std::{env, fs};

const PAGE: &str = include_str!("../../page.html");
/// Stands for the engine in the page.
const PLACE: &str = "ENGINE_AS_BASE64";
const TARGET: &str = "wasm32-unknown-unknown";

fn main() -> ExitCode {
    match build() {
        Ok(path) => {
            println!("{path}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn build() -> Result<String, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let folder = root.join("target/arena");
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let built = Command::new(cargo)
        .args(["build", "--release", "--locked", "-p", "arena", "--lib"])
        .args(["--target", TARGET, "--target-dir"])
        .arg(folder.join("build"))
        .current_dir(&root)
        // Makes the file a lot smaller.
        .env("CARGO_PROFILE_RELEASE_OPT_LEVEL", "s")
        .env("CARGO_PROFILE_RELEASE_LTO", "true")
        .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1")
        .env("CARGO_PROFILE_RELEASE_PANIC", "abort")
        .env("CARGO_PROFILE_RELEASE_STRIP", "true")
        .status();
    if !built
        .map_err(|e| format!("cannot run cargo: {e}"))?
        .success()
    {
        return Err(format!(
            "The engine was not built. If the target is missing: rustup target add {TARGET}"
        ));
    }
    let engine = folder.join(format!("build/{TARGET}/release/arena.wasm"));
    let engine = fs::read(&engine).map_err(|e| format!("{}: {e}", engine.display()))?;
    let path = folder.join("index.html");
    fs::write(&path, page(&engine)).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path.display().to_string())
}

fn page(engine: &[u8]) -> String {
    PAGE.replace(PLACE, &base64(engine))
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let byte = |i: usize| u32::from(three.get(i).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for i in 0..4 {
            let digit = DIGITS[(bits >> (18 - 6 * i) & 63) as usize];
            text.push(if i <= three.len() { digit.into() } else { '=' });
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_like_everyone_else() {
        for (bytes, text) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foobar", "Zm9vYmFy"),
            (&[0, 255, 254, 251], "AP/++w=="),
        ] {
            assert_eq!(base64(bytes), text);
        }
    }

    #[test]
    fn the_page_has_one_place_for_the_engine() {
        assert_eq!(PAGE.matches(PLACE).count(), 1);
        assert!(page(b"foobar").contains("\"Zm9vYmFy\""));
    }
}
