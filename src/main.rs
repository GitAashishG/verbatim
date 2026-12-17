mod app;
mod audio;
mod capture;
mod config;
mod history;
mod icons;
mod polish;
mod product;
mod shortcut;
mod stt;

use config::Config;
use std::path::Path;
use std::time::Instant;
use stt::{Choice, Engine, Pipeline};

fn usage() -> String {
    format!(
        "{name}: menu-bar dictation with cloud speech-to-text\n\nUSAGE:\n  {bin}                         run the menu-bar app (normally started from {name}.app)\n  {bin} transcribe <file> [--engine auto|mai|fast] [--no-phrases] [--style verbatim|clean] [--polish] [--json]\n                                  run the app's pipeline on an audio file (WAV, M4A, MP3, FLAC, CAF...)\n  {bin} encode <file> <out.flac>  write the 16 kHz mono FLAC the service would receive\n  {bin} ctl <command>           control the running app: toggle, cancel (the shortcut / Esc),\n                                  settings, history, record-shortcut, close (the app's windows),\n                                  locate (logs the menu-bar icon position), transcribe <file> (into History)\n  {bin} install-check           exit 1 if the running app is in use (window on screen, or activity in the\n                                  last minute); `make install` runs it before replacing the app\n  {bin} --version",
        name = product::DISPLAY_NAME,
        bin = product::BINARY_NAME,
    )
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        None => {
            app::run();
            0
        }
        Some("transcribe") => transcribe(&args[1..]),
        Some("encode") if args.len() == 3 => encode(&args[1], &args[2]),
        Some("ctl")
            if args.len() == 2
                && matches!(
                    args[1].as_str(),
                    "toggle"
                        | "cancel"
                        | "settings"
                        | "history"
                        | "record-shortcut"
                        | "close"
                        | "locate"
                        | "show-last"
                        | "nudge-hud"
                ) =>
        {
            app::post_command(&args[1]);
            0
        }
        Some("ctl") if args.len() == 3 && args[1] == "transcribe" => {
            match std::fs::canonicalize(&args[2]) {
                Ok(p) => {
                    app::post_command(&format!("transcribe:{}", p.display()));
                    0
                }
                Err(e) => {
                    eprintln!("{}: {e}", args[2]);
                    1
                }
            }
        }
        Some("install-check") => app::install_check(),
        Some("--version") => {
            println!("{} {}", product::BINARY_NAME, env!("CARGO_PKG_VERSION"));
            0
        }
        _ => {
            eprintln!("{}", usage());
            2
        }
    };
    std::process::exit(code);
}

/// A private (0600) file for FLAC output; `Temp` paths are removed when dropped.
fn flac_file(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .read(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

struct Temp(std::path::PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn encode(input: &str, out: &str) -> i32 {
    let file = match flac_file(Path::new(out)) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{out}: {e}");
            return 1;
        }
    };
    match audio::encode_file(Path::new(input), Some(file)) {
        Ok(enc) => {
            eprintln!("{:.1} s audio, {} bytes FLAC", enc.seconds, enc.len);
            0
        }
        Err(e) => {
            eprintln!("{input}: {e}");
            1
        }
    }
}

fn transcribe(args: &[String]) -> i32 {
    let mut file = None;
    let mut choice = Choice::Auto;
    let mut phrases_on = true;
    let mut polish = false;
    let mut json = false;
    let mut cfg = match Config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("settings: {e}");
            return 1;
        }
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--engine" => {
                choice = match it.next().map(String::as_str) {
                    Some("auto") => Choice::Auto,
                    Some("mai") => Choice::Only(Engine::Mai),
                    Some("fast") => Choice::Only(Engine::Fast),
                    _ => {
                        eprintln!("--engine takes auto, mai or fast");
                        return 2;
                    }
                }
            }
            "--style" => match it.next() {
                Some(s) if s == "verbatim" || s == "clean" => cfg.style = s.clone(),
                _ => {
                    eprintln!("--style takes verbatim or clean");
                    return 2;
                }
            },
            "--no-phrases" => phrases_on = false,
            "--polish" => polish = true,
            "--json" => json = true,
            f if file.is_none() && !f.starts_with("--") => file = Some(f.to_string()),
            _ => {
                eprintln!("{}", usage());
                return 2;
            }
        }
    }
    let Some(file) = file else {
        eprintln!("{}", usage());
        return 2;
    };
    let phrases = if phrases_on && cfg.use_phrases {
        config::load_phrases()
    } else {
        Vec::new()
    };
    let pipeline = Pipeline::new();
    let t0 = Instant::now();
    // Encode to a private temp file and upload from it, as the app does with its history file.
    let tmp = Temp(std::env::temp_dir().join(format!(
        "{}-{}-{:x}.flac",
        product::BINARY_NAME,
        std::process::id(),
        t0.elapsed().as_nanos()
    )));
    let enc = match flac_file(&tmp.0)
        .map_err(|e| e.to_string())
        .and_then(|f| audio::encode_file(Path::new(&file), Some(f)))
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{file}: {e}");
            return 1;
        }
    };
    let encode_ms = t0.elapsed().as_millis() as u64;
    let audio = match enc.bytes.as_deref() {
        Some(b) => stt::Audio::Bytes(b),
        None => stt::Audio::File(&tmp.0),
    };
    match pipeline.run(audio, enc.seconds, choice, &cfg, &phrases, polish) {
        Ok(t) => {
            let total_ms = t0.elapsed().as_millis() as u64;
            if json {
                let j = serde_json::json!({
                    "text": t.text,
                    "raw_text": t.raw_text,
                    "engine": t.engine.model(),
                    "polish_model": t.polish_model,
                    "polish_error": t.polish_error,
                    "fell_back": t.fell_back,
                    "audio_seconds": t.audio_seconds,
                    "flac_bytes": enc.len,
                    "phrases": phrases.len(),
                    "encode_ms": encode_ms,
                    "auth_ms": t.auth_ms,
                    "request_ms": t.request_ms,
                    "polish_auth_ms": t.polish_auth_ms,
                    "polish_request_ms": t.polish_request_ms,
                    "total_ms": total_ms,
                });
                println!("{j}");
            } else {
                println!("{}", t.text);
                if let Some(error) = t.polish_error.as_deref() {
                    eprintln!("polish skipped: {error}");
                }
                eprintln!(
                    "{} | {:.1} s audio | FLAC {} KB | encode {encode_ms} ms + auth {} ms + request {} ms = {total_ms} ms | {} phrases{}",
                    t.engine.model(),
                    t.audio_seconds,
                    enc.len / 1000,
                    t.auth_ms,
                    t.request_ms,
                    phrases.len(),
                    t.fell_back
                        .as_deref()
                        .map(|w| format!(" | fell back: {w}"))
                        .unwrap_or_default()
                );
            }
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
