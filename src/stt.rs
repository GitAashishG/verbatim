//! Cloud speech-to-text: Azure Speech Fast Transcription (`transcriptions:transcribe`, api-version 2025-10-15).
//!
//! Primary: MAI-Transcribe-2.5 (`enhancedMode`) on the custom-domain account, authenticated with an Entra token
//! from the signed-in `az` CLI (cached in memory, renewed 5 minutes before expiry).
//! Fallback: the standard model on a regional account. Regional endpoints reject Entra tokens (they need a
//! custom domain), so its key is fetched once with `az` and kept in the macOS Keychain only.
//! Nothing here logs keys, tokens, audio or transcript text.

use crate::config::{Account, BUNDLE_ID, Config, config_path};
use crate::polish;
use serde::Deserialize;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const API: &str = "speechtotext/transcriptions:transcribe?api-version=2025-10-15";
const SCOPE: &str = "https://cognitiveservices.azure.com/.default";
/// The service accepts audio shorter than 2 hours and smaller than 250 MB (REST reference).
pub const MAX_BYTES: usize = 250 * 1000 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Mai,
    Fast,
}

impl Engine {
    pub fn model(self) -> &'static str {
        match self {
            Engine::Mai => "MAI-Transcribe-2.5",
            Engine::Fast => "fast-transcription",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// MAI-Transcribe-2.5, then the standard model if it fails.
    Auto,
    Only(Engine),
}

#[derive(Debug, Clone)]
pub struct Transcript {
    /// The unchanged speech-to-text output, retained even when the text is polished.
    pub raw_text: String,
    /// The text delivered to the clipboard. Raw speech text unless polish succeeded.
    pub text: String,
    pub engine: Engine,
    /// Set when the primary failed and the fallback produced this text.
    pub fell_back: Option<String>,
    /// Time to get the Entra token or key (0 when cached).
    pub auth_ms: u64,
    /// Upload, recognition and response: the network part of stop-to-text.
    pub request_ms: u64,
    pub audio_seconds: f64,
    pub polish_model: Option<String>,
    pub polish_auth_ms: u64,
    pub polish_request_ms: u64,
    /// Present on a polish failure; `text` then falls back to `raw_text`.
    pub polish_error: Option<String>,
}

#[derive(Debug)]
pub enum SttError {
    /// The service heard nothing; retrying on another engine won't help.
    NoSpeech,
    TooLarge,
    Failed(String),
}

impl std::fmt::Display for SttError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SttError::NoSpeech => write!(f, "No speech was recognised."),
            SttError::TooLarge => write!(f, "The recording is too large for the service (250 MB)."),
            SttError::Failed(m) => write!(f, "{m}"),
        }
    }
}

/// Why `engine` can't run with these settings (nothing is set on first run), or None when it can.
fn missing(engine: Engine, cfg: &Config) -> Option<String> {
    let (section, a) = match engine {
        Engine::Mai => ("mai", &cfg.mai),
        Engine::Fast => ("fast", &cfg.fast),
    };
    let key = if a.endpoint.trim().is_empty() {
        "endpoint"
    } else if engine == Engine::Fast && a.name.trim().is_empty() {
        "name"
    } else {
        return None;
    };
    Some(format!(
        "{} is not set up: `{key}` under [{section}] is empty. {}",
        engine.model(),
        where_to_set()
    ))
}

fn where_to_set() -> String {
    format!(
        "Set it in the config file (Settings… > Open Config File, {}), then choose Reload Settings. See README, Azure setup.",
        config_path().display()
    )
}

/// The first-run message: shown when neither engine has a Speech resource yet.
pub fn setup_hint(cfg: &Config) -> Option<String> {
    (missing(Engine::Mai, cfg).is_some() && missing(Engine::Fast, cfg).is_some()).then(|| {
        format!(
            "No Azure Speech resource is set up yet: fill in [mai] or [fast]. {}",
            where_to_set()
        )
    })
}

fn az() -> Command {
    let bin = ["/opt/homebrew/bin/az", "/usr/local/bin/az"]
        .into_iter()
        .find(|p| std::path::Path::new(p).exists())
        .unwrap_or("az");
    Command::new(bin)
}

/// First line of az's stderr, for error messages (az never prints secrets there).
fn az_err(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr)
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("az failed")
        .chars()
        .take(200)
        .collect()
}

#[derive(Default)]
struct Token {
    value: String,
    expires: u64,
}

/// Entra access token for Cognitive Services, from `az account get-access-token`.
#[derive(Default)]
pub struct EntraToken(Mutex<Token>);

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

impl EntraToken {
    #[cfg(test)]
    pub(crate) fn for_test(value: &str, expires: u64) -> Self {
        Self(Mutex::new(Token {
            value: value.into(),
            expires,
        }))
    }

    /// Returns a still-valid token from memory. Polish uses this to avoid waiting for Azure CLI.
    pub fn cached(&self) -> Option<String> {
        let t = self.0.lock().ok()?;
        (!t.value.is_empty() && t.expires > now() + 300).then(|| t.value.clone())
    }

    pub fn get(&self, force: bool) -> Result<String, String> {
        let mut t = self.0.lock().unwrap();
        if !force && !t.value.is_empty() && t.expires > now() + 300 {
            return Ok(t.value.clone());
        }
        #[derive(Deserialize)]
        struct Out {
            #[serde(rename = "accessToken")]
            token: String,
            expires_on: u64,
        }
        let out = az()
            .args([
                "account",
                "get-access-token",
                "--scope",
                SCOPE,
                "-o",
                "json",
            ])
            .output()
            .map_err(|e| format!("Cannot run az: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "az get-access-token: {} (run `az login`)",
                az_err(&out)
            ));
        }
        let o: Out =
            serde_json::from_slice(&out.stdout).map_err(|e| format!("az token output: {e}"))?;
        *t = Token {
            value: o.token,
            expires: o.expires_on,
        };
        Ok(t.value.clone())
    }

    /// Renews in the background when the cached token is missing or close to expiry.
    pub fn warm(self: &std::sync::Arc<Self>) {
        let me = self.clone();
        std::thread::spawn(move || {
            if let Err(e) = me.get(false) {
                eprintln!("token prefetch: {e}");
            }
        });
    }
}

/// Speech resource key: in memory for the process, persisted only in the login Keychain
/// (service `com.aashishg.verbatim`, account = resource name).
///
/// Keychain reads never prompt. An ad-hoc-signed rebuild is a different program to the Keychain, so a
/// key saved by an earlier build reads as "not allowed"; then the key is fetched again with `az` and re-saved.
#[derive(Default)]
pub struct KeychainKey(Mutex<Option<String>>);

impl KeychainKey {
    pub fn get(&self, a: &Account, refetch: bool) -> Result<String, String> {
        use security_framework::os::macos::keychain::SecKeychain;
        use security_framework::passwords::{
            delete_generic_password, get_generic_password, set_generic_password,
        };
        let mut cached = self.0.lock().unwrap();
        if !refetch {
            if let Some(k) = cached.as_ref() {
                return Ok(k.clone());
            }
            let _quiet = SecKeychain::disable_user_interaction();
            if let Ok(k) = get_generic_password(BUNDLE_ID, &a.name) {
                let k = String::from_utf8(k).map_err(|_| "Keychain item is not text")?;
                *cached = Some(k.clone());
                return Ok(k);
            }
        }
        if a.resource_group.trim().is_empty() {
            return Err(format!(
                "No usable key for {} in the Keychain, and resource_group under [fast] is empty, so az can't fetch one. {}",
                a.name,
                where_to_set()
            ));
        }
        let out = az()
            .args([
                "cognitiveservices",
                "account",
                "keys",
                "list",
                "-g",
                &a.resource_group,
                "-n",
                &a.name,
                "--query",
                "key1",
                "-o",
                "tsv",
            ])
            .output()
            .map_err(|e| format!("Cannot run az: {e}"))?;
        let key = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !out.status.success() || key.is_empty() {
            return Err(format!("az keys list {}: {}", a.name, az_err(&out)));
        }
        {
            let _quiet = SecKeychain::disable_user_interaction();
            let _ = delete_generic_password(BUNDLE_ID, &a.name);
            if let Err(e) = set_generic_password(BUNDLE_ID, &a.name, key.as_bytes()) {
                eprintln!("key kept in memory only; Keychain save failed: {e}");
            }
        }
        *cached = Some(key.clone());
        Ok(key)
    }
}

/// Request body `definition` for one engine.
pub fn definition(engine: Engine, cfg: &Config, phrases: &[String]) -> serde_json::Value {
    use serde_json::json;
    let mut d = match engine {
        Engine::Mai => {
            json!({ "enhancedMode": { "enabled": true, "model": "MAI-Transcribe-2.5", "modelOptions": { "transcribeStyle": cfg.style } } })
        }
        Engine::Fast => {
            json!({ "locales": [if cfg.locale.is_empty() { "en-US" } else { &cfg.locale }] })
        }
    };
    if engine == Engine::Mai && !cfg.locale.is_empty() {
        d["locales"] = json!([cfg.locale]);
    }
    if !phrases.is_empty() {
        d["phraseList"] = json!({ "phrases": phrases });
    }
    d
}

#[derive(Deserialize)]
struct Resp {
    #[serde(rename = "combinedPhrases", default)]
    combined: Vec<Phrase>,
    #[serde(rename = "durationMilliseconds", default)]
    duration_ms: u64,
}

#[derive(Deserialize)]
struct Phrase {
    #[serde(default)]
    text: String,
}

/// The audio to upload: a FLAC file (streamed from disk) or bytes already in memory.
#[derive(Clone, Copy)]
pub enum Audio<'a> {
    File(&'a std::path::Path),
    Bytes(&'a [u8]),
}

impl Audio<'_> {
    fn len(&self) -> Result<u64, SttError> {
        match self {
            Audio::File(p) => p
                .metadata()
                .map(|m| m.len())
                .map_err(|e| SttError::Failed(format!("recording unreadable: {e}"))),
            Audio::Bytes(b) => Ok(b.len() as u64),
        }
    }
    fn reader(&self) -> Result<Box<dyn std::io::Read + '_>, SttError> {
        Ok(match self {
            Audio::File(p) => Box::new(std::io::BufReader::with_capacity(
                256 * 1024,
                std::fs::File::open(p)
                    .map_err(|e| SttError::Failed(format!("recording unreadable: {e}")))?,
            )),
            Audio::Bytes(b) => Box::new(*b),
        })
    }
}

/// multipart/form-data around the audio: (prefix, suffix). The audio itself is streamed between them.
fn multipart(boundary: &str, definition: &str) -> (String, String) {
    (
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"audio\"; filename=\"audio.flac\"\r\nContent-Type: audio/flac\r\n\r\n"
        ),
        format!(
            "\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"definition\"\r\nContent-Type: application/json\r\n\r\n{definition}\r\n--{boundary}--\r\n"
        ),
    )
}

pub struct Stt {
    agent: ureq::Agent,
    pub token: std::sync::Arc<EntraToken>,
    key: KeychainKey,
}

impl Default for Stt {
    fn default() -> Self {
        Self::new()
    }
}

impl Stt {
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(900)))
            .build()
            .into();
        Self {
            agent,
            token: Default::default(),
            key: Default::default(),
        }
    }

    pub fn transcribe(
        &self,
        audio: Audio,
        audio_seconds: f64,
        choice: Choice,
        cfg: &Config,
        phrases: &[String],
    ) -> Result<Transcript, SttError> {
        if audio.len()? >= MAX_BYTES as u64 {
            return Err(SttError::TooLarge);
        }
        match choice {
            Choice::Only(e) => self.once(e, audio, audio_seconds, cfg, phrases),
            Choice::Auto => {
                // A [fast]-only setup goes straight to Fast Transcription, without reporting a fallback.
                if missing(Engine::Mai, cfg).is_some() {
                    if let Some(hint) = setup_hint(cfg) {
                        return Err(SttError::Failed(hint));
                    }
                    return self.once(Engine::Fast, audio, audio_seconds, cfg, phrases);
                }
                match self.once(Engine::Mai, audio, audio_seconds, cfg, phrases) {
                    // Without a [fast] resource, the primary's own error is the useful one.
                    Err(SttError::Failed(why)) if missing(Engine::Fast, cfg).is_none() => {
                        eprintln!("MAI-Transcribe-2.5 failed, using fast-transcription: {why}");
                        let mut t = self.once(Engine::Fast, audio, audio_seconds, cfg, phrases)?;
                        t.fell_back = Some(why);
                        Ok(t)
                    }
                    r => r,
                }
            }
        }
    }

    fn once(
        &self,
        engine: Engine,
        audio: Audio,
        audio_seconds: f64,
        cfg: &Config,
        phrases: &[String],
    ) -> Result<Transcript, SttError> {
        use std::io::Read;
        if let Some(m) = missing(engine, cfg) {
            return Err(SttError::Failed(m));
        }
        let account = if engine == Engine::Mai {
            &cfg.mai
        } else {
            &cfg.fast
        };
        // [mai] doesn't need a name; errors then start with the model alone.
        let label = if account.name.is_empty() {
            String::new()
        } else {
            format!("{} ", account.name)
        };
        let def = definition(engine, cfg, phrases).to_string();
        let boundary = format!(
            "{}-{:x}",
            crate::product::BINARY_NAME,
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let (prefix, suffix) = multipart(&boundary, &def);
        let total = prefix.len() as u64 + audio.len()? + suffix.len() as u64;
        let url = format!("{}/{API}", account.endpoint.trim_end_matches('/'));
        let mut retried = false;
        let mut auth_ms = 0;
        loop {
            let ta = Instant::now();
            let auth = match engine {
                Engine::Mai => (
                    "Authorization",
                    format!(
                        "Bearer {}",
                        self.token.get(retried).map_err(SttError::Failed)?
                    ),
                ),
                Engine::Fast => (
                    "Ocp-Apim-Subscription-Key",
                    self.key.get(account, retried).map_err(SttError::Failed)?,
                ),
            };
            auth_ms += ta.elapsed().as_millis() as u64;
            let t0 = Instant::now();
            let resp = self
                .agent
                .post(&url)
                .header(auth.0, &auth.1)
                .header(
                    "Content-Type",
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .header("Content-Length", total.to_string())
                .send(ureq::SendBody::from_reader(
                    &mut prefix
                        .as_bytes()
                        .chain(audio.reader()?)
                        .chain(suffix.as_bytes()),
                ))
                .map_err(|e| SttError::Failed(format!("{label}{}: {e}", engine.model())))?;
            let status = resp.status().as_u16();
            let mut resp = resp;
            if (status == 401 || status == 403) && !retried {
                retried = true; // expired token or rotated key: fetch a fresh one once
                continue;
            }
            let text = resp
                .body_mut()
                .with_config()
                .limit(64 * 1024 * 1024)
                .read_to_string()
                .map_err(|e| SttError::Failed(e.to_string()))?;
            let request_ms = t0.elapsed().as_millis() as u64;
            if status != 200 {
                // Error bodies are service error JSON (code + message), never transcript text.
                let msg: String = text.chars().take(300).collect();
                return Err(SttError::Failed(format!(
                    "{label}{}: HTTP {status} {msg}",
                    engine.model()
                )));
            }
            let r: Resp = serde_json::from_str(&text)
                .map_err(|e| SttError::Failed(format!("unexpected response: {e}")))?;
            let joined = r
                .combined
                .iter()
                .map(|p| p.text.trim())
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if joined.is_empty() {
                return Err(SttError::NoSpeech);
            }
            return Ok(Transcript {
                raw_text: joined.clone(),
                text: joined,
                engine,
                fell_back: None,
                auth_ms,
                request_ms,
                audio_seconds: if r.duration_ms > 0 {
                    r.duration_ms as f64 / 1000.0
                } else {
                    audio_seconds
                },
                polish_model: None,
                polish_auth_ms: 0,
                polish_request_ms: 0,
                polish_error: None,
            });
        }
    }
}

/// The one pipeline the app and CLI share: FLAC in, optionally polished text out.
pub struct Pipeline {
    pub stt: Stt,
    polish: polish::Client,
}

impl Pipeline {
    pub fn new() -> Self {
        let stt = Stt::new();
        let polish = polish::Client::new(stt.token.clone());
        Self { stt, polish }
    }

    pub fn polish_text(&self, cfg: &Config, text: &str) -> Result<polish::Output, String> {
        self.polish.run(&cfg.polish, text)
    }

    pub fn warm_polish(&self, cfg: &Config) {
        self.polish.warm(&cfg.polish);
    }

    pub fn run(
        &self,
        audio: Audio,
        audio_seconds: f64,
        choice: Choice,
        cfg: &Config,
        phrases: &[String],
        polish: bool,
    ) -> Result<Transcript, SttError> {
        // Polish takes are always recognised in verbatim mode so History keeps the unabridged raw output.
        let mut stt_cfg = cfg.clone();
        if polish {
            stt_cfg.style = "verbatim".into();
        }
        let mut t = self
            .stt
            .transcribe(audio, audio_seconds, choice, &stt_cfg, phrases)?;
        if polish {
            match self.polish_text(cfg, &t.raw_text) {
                Ok(output) => {
                    t.text = output.text;
                    t.polish_model = Some(output.model);
                    t.polish_auth_ms = output.auth_ms;
                    t.polish_request_ms = output.request_ms;
                }
                Err(error) => t.polish_error = Some(error),
            }
        }
        Ok(t)
    }
}

impl Default for Pipeline {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn definitions_match_the_documented_shapes() {
        let mut cfg = Config::default();
        let p = vec!["Tern".to_string()];
        let mai = definition(Engine::Mai, &cfg, &p);
        assert_eq!(mai["enhancedMode"]["model"], "MAI-Transcribe-2.5");
        assert_eq!(
            mai["enhancedMode"]["modelOptions"]["transcribeStyle"],
            "verbatim"
        );
        assert_eq!(mai["phraseList"]["phrases"][0], "Tern");
        assert!(
            mai.get("locales").is_none(),
            "MAI auto-detects unless a locale is forced"
        );
        let fast = definition(Engine::Fast, &cfg, &[]);
        assert_eq!(fast["locales"][0], "en-US");
        assert!(fast.get("phraseList").is_none());
        cfg.locale = "en-GB".into();
        assert_eq!(definition(Engine::Mai, &cfg, &[])["locales"][0], "en-GB");
    }

    #[test]
    fn an_unset_resource_is_reported_before_any_request() {
        let mut cfg = Config::default();
        assert!(setup_hint(&cfg).is_some(), "first run: nothing is set");
        cfg.fast.endpoint = "https://my-speech.cognitiveservices.azure.com".into();
        assert!(
            missing(Engine::Fast, &cfg)
                .unwrap()
                .contains("`name` under [fast]"),
            "the key's Keychain account"
        );
        cfg.fast.name = "my-speech".into();
        assert!(setup_hint(&cfg).is_none());
        assert!(
            missing(Engine::Mai, &cfg)
                .unwrap()
                .contains("`endpoint` under [mai]")
        );
        cfg.mai.endpoint = "https://my-speech.cognitiveservices.azure.com".into();
        assert!(
            missing(Engine::Mai, &cfg).is_none(),
            "MAI needs only the endpoint"
        );
    }
}
