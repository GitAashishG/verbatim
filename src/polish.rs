//! Optional transcript cleanup through Azure OpenAI.

use crate::config::PolishConfig;
use crate::stt::EntraToken;
use serde::Deserialize;
use std::sync::Arc;
use std::time::{Duration, Instant};

const INSTRUCTIONS: &str = "Clean dictated text. Remove fillers and false starts. Fix grammar and punctuation. Preserve meaning, code, URLs, numbers and names. Return only the cleaned text.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub text: String,
    pub model: String,
    pub auth_ms: u64,
    pub request_ms: u64,
}

pub struct Client {
    agent: ureq::Agent,
    token: Arc<EntraToken>,
}

impl Client {
    pub fn new(token: Arc<EntraToken>) -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(2)))
            .timeout_global(Some(Duration::from_secs(3)))
            .build()
            .into();
        Self { agent, token }
    }

    pub fn run(&self, cfg: &PolishConfig, text: &str) -> Result<Output, String> {
        let endpoint = cfg.endpoint.trim();
        let model = cfg.deployment.trim();
        if endpoint.is_empty() || model.is_empty() {
            return Err(
                "Polish is not set up: endpoint and deployment under [polish] are required.".into(),
            );
        }
        let url = chat_url(endpoint);
        let body = request_body(model, text);
        let auth_start = Instant::now();
        let token = self
            .token
            .cached()
            .ok_or("Polish skipped: Entra token was not ready; raw transcript used.")?;
        let auth_ms = auth_start.elapsed().as_millis() as u64;
        let request_start = Instant::now();
        let mut response = self
            .agent
            .post(&url)
            .header("Authorization", format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .send(&body)
            .map_err(|e| format!("Azure OpenAI request failed: {e}"))?;
        if response.status().as_u16() != 200 {
            return Err(format!("Azure OpenAI returned HTTP {}.", response.status()));
        }
        let response_body = response
            .body_mut()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_to_string()
            .map_err(|e| format!("Azure OpenAI response unreadable: {e}"))?;
        let request_ms = request_start.elapsed().as_millis() as u64;
        let text = parse_response(&response_body)?;
        if text.is_empty() {
            return Err("Azure OpenAI returned no transcript text.".into());
        }
        Ok(Output {
            text,
            model: model.into(),
            auth_ms,
            request_ms,
        })
    }

    pub fn warm(&self, cfg: &PolishConfig) {
        let Some(origin) = endpoint_origin(cfg.endpoint.trim()) else {
            return;
        };
        let agent = self.agent.clone();
        std::thread::spawn(move || {
            // Open and pool TLS before the user stops speaking. This sends no transcript or token.
            if let Ok(mut response) = agent.get(&origin).call() {
                let _ = response.body_mut().read_to_string();
            }
        });
    }
}

fn endpoint_origin(endpoint: &str) -> Option<String> {
    let scheme_end = endpoint.find("://")? + 3;
    let host_end = endpoint[scheme_end..]
        .find('/')
        .map(|n| scheme_end + n)
        .unwrap_or(endpoint.len());
    Some(endpoint[..host_end].into())
}

fn chat_url(endpoint: &str) -> String {
    let endpoint = endpoint
        .trim_end_matches('/')
        .split('?')
        .next()
        .unwrap_or(endpoint);
    if let Some(base) = endpoint.strip_suffix("/openai/responses") {
        format!("{base}/openai/v1/chat/completions")
    } else if let Some(base) = endpoint.strip_suffix("/openai/v1/responses") {
        format!("{base}/openai/v1/chat/completions")
    } else if endpoint.ends_with("/openai/v1/chat/completions") {
        endpoint.into()
    } else if endpoint.ends_with("/openai/v1") {
        format!("{endpoint}/chat/completions")
    } else if endpoint.ends_with("/openai") {
        format!("{endpoint}/v1/chat/completions")
    } else {
        format!("{endpoint}/openai/v1/chat/completions")
    }
}

fn request_body(model: &str, text: &str) -> String {
    let max_completion_tokens = (text.chars().count().div_ceil(3) + 32).clamp(128, 4096);
    serde_json::json!({
        "model": model,
        "messages": [
            { "role": "system", "content": INSTRUCTIONS },
            { "role": "user", "content": text }
        ],
        "store": false,
        "reasoning_effort": "none",
        "max_completion_tokens": max_completion_tokens,
        "verbosity": "low",
    })
    .to_string()
}

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Message,
}

#[derive(Deserialize)]
struct Message {
    content: Content,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text(String),
    Parts(Vec<ContentPart>),
}

#[derive(Deserialize)]
struct ContentPart {
    #[serde(default)]
    text: Option<String>,
}

fn parse_response(body: &str) -> Result<String, String> {
    let response: Response =
        serde_json::from_str(body).map_err(|e| format!("Unexpected Azure OpenAI response: {e}"))?;
    let text = response
        .choices
        .first()
        .map(|choice| match &choice.message.content {
            Content::Text(text) => text.trim().to_string(),
            Content::Parts(parts) => parts
                .iter()
                .filter_map(|part| part.text.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
        })
        .unwrap_or_default();
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn target_uri_maps_to_v1_chat_completions() {
        assert_eq!(
            chat_url("https://x.cognitiveservices.azure.com/openai/responses"),
            "https://x.cognitiveservices.azure.com/openai/v1/chat/completions"
        );
        assert_eq!(
            chat_url("https://x.openai.azure.com/openai/v1/"),
            "https://x.openai.azure.com/openai/v1/chat/completions"
        );
    }

    #[test]
    fn request_keeps_transcript_separate_and_compact() {
        let value: serde_json::Value =
            serde_json::from_str(&request_body("polish-model", "the Tern daemon broke C#"))
                .unwrap();
        assert_eq!(value["model"], "polish-model");
        assert_eq!(value["messages"][1]["content"], "the Tern daemon broke C#");
        assert_eq!(value["store"], false);
        let system = value["messages"][0]["content"].as_str().unwrap();
        assert_eq!(system, INSTRUCTIONS);
        assert_eq!(value["reasoning_effort"], "none");
        assert_eq!(value["max_completion_tokens"], 128);
        let long: String = "word ".repeat(10_000);
        let value: serde_json::Value =
            serde_json::from_str(&request_body("polish-model", &long)).unwrap();
        assert!(value["max_completion_tokens"].as_u64().unwrap() > 128);
        assert!(value["max_completion_tokens"].as_u64().unwrap() <= 4096);
    }

    #[test]
    fn stalled_polish_falls_back_within_four_seconds() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let _socket = listener.accept().unwrap();
            thread::sleep(Duration::from_secs(4));
        });
        let expires = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 600;
        let client = Client::new(Arc::new(EntraToken::for_test("token", expires)));
        let cfg = PolishConfig {
            endpoint: format!("http://{address}/openai/responses"),
            deployment: "model".into(),
        };
        let started = Instant::now();
        let error = client.run(&cfg, "raw transcript").unwrap_err();
        let elapsed = started.elapsed();
        assert!(
            elapsed >= Duration::from_millis(2_500),
            "{elapsed:?}: {error}"
        );
        assert!(
            elapsed < Duration::from_millis(3_800),
            "{elapsed:?}: {error}"
        );
        let message = error.to_lowercase();
        assert!(
            message.contains("timed out") || message.contains("timeout"),
            "{error}"
        );
        server.join().unwrap();
    }

    #[test]
    fn extracts_chat_completions_text() {
        assert_eq!(
            parse_response(r#"{"choices":[{"message":{"content":"clean"}}]}"#).unwrap(),
            "clean"
        );
        assert_eq!(
            parse_response(
                r#"{"choices":[{"message":{"content":[{"text":"first"},{"text":"second"}]}}]}"#
            )
            .unwrap(),
            "first\nsecond"
        );
    }
}
