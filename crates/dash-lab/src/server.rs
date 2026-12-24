//! Questions to a running llama-server.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use ureq::Agent;

use crate::check::Reference;

/// How many predictions a reference holds.
const PREDICTIONS: usize = 10;

pub struct Server {
    agent: Agent,
    url: String,
    /// Which model to use, for a server that holds several.
    model: Option<String>,
}

impl Server {
    pub fn new(url: &str, model: Option<String>) -> Result<Self> {
        if !url.starts_with("http://") {
            bail!(
                "The server address {url} must start with http://, for example http://127.0.0.1:8080."
            );
        }
        let agent = Agent::config_builder()
            // Loading a large model can come first.
            .timeout_global(Some(Duration::from_secs(900)))
            .timeout_connect(Some(Duration::from_secs(10)))
            // llama-server explains its refusals in the body.
            .http_status_as_error(false)
            // The server is on this machine or this network.
            .proxy(None)
            .build()
            .into();
        Ok(Self {
            agent,
            url: url.trim_end_matches('/').to_string(),
            model,
        })
    }

    /// Whether a server with exactly this model name has finished loading.
    pub(crate) fn is_ready_as(&self, name: &str) -> bool {
        let get = |path: &str| {
            self.agent
                .get(format!("{}{path}", self.url))
                .config()
                .timeout_global(Some(Duration::from_secs(10)))
                .build()
                .call()
                .ok()
                .filter(|r| r.status().is_success())
        };
        get("/health").is_some()
            && get("/v1/models")
                .and_then(|mut r| r.body_mut().read_json::<Value>().ok())
                .is_some_and(|v| v["data"][0]["id"] == name)
    }

    /// Splits a prompt the way llama-server does for a plain completion.
    pub fn tokenize(&self, prompt: &str) -> Result<Vec<u32>> {
        self.split(prompt, true)
    }

    fn split(&self, text: &str, whole_prompt: bool) -> Result<Vec<u32>> {
        let answer = self.post(
            "/tokenize",
            json!({"content": text, "add_special": whole_prompt, "parse_special": whole_prompt}),
        )?;
        answer["tokens"]
            .as_array()
            .and_then(|list| {
                list.iter()
                    .map(|t| t.as_u64().and_then(|t| u32::try_from(t).ok()))
                    .collect::<Option<Vec<_>>>()
            })
            .ok_or_else(|| self.unexpected("/tokenize", &answer))
    }

    /// llama.cpp's most likely next tokens for this prompt.
    pub fn reference(&self, tokens: &[u32]) -> Result<Reference> {
        let mut question = json!({
            "prompt": tokens,
            "n_predict": 1,
            "n_probs": PREDICTIONS,
            // The values before temperature and the other samplers.
            "post_sampling_probs": false,
            "cache_prompt": false,
        });
        // The server leaves the probabilities out when the token it draws is
        // half a character. Steering the draw to a plain letter avoids that and
        // does not touch the values above, which are taken before it.
        if let Ok(letter) = self.split("a", false)
            && let Some(letter) = letter.last()
        {
            question["logit_bias"] = json!([[letter, 1000.0]]);
        }
        let answer = self.post("/completion", question)?;
        let list = answer["completion_probabilities"][0]["top_logprobs"]
            .as_array()
            .filter(|list| !list.is_empty())
            .ok_or_else(|| self.unexpected("/completion", &answer))?;
        let mut top = Vec::with_capacity(list.len());
        for entry in list {
            let token = entry["id"].as_u64().and_then(|id| u32::try_from(id).ok());
            match (token, entry["logprob"].as_f64()) {
                (Some(token), Some(logprob)) => top.push((token, logprob)),
                _ => return Err(self.unexpected("/completion", entry)),
            }
        }
        if let Some(seen) = answer["tokens_evaluated"].as_u64()
            && seen != tokens.len() as u64
        {
            bail!(
                "The server read {seen} tokens but {} were sent. Start it with a larger context (-c).",
                tokens.len()
            );
        }
        let props = self.props();
        let context = props["default_generation_settings"]["n_ctx"].as_u64();
        Ok(Reference {
            top,
            tokens: Some(tokens.to_vec()),
            model: self
                .model
                .clone()
                .or_else(|| answer["model"].as_str().map(str::to_string)),
            n_ctx: context.map(|n| n as usize),
            build: props["build_info"].as_str().map(str::to_string),
        })
    }

    /// Extra detail for the reference; an old server may not give it.
    fn props(&self) -> Value {
        let mut request = self.agent.get(format!("{}/props", self.url));
        if let Some(model) = &self.model {
            request = request.query("model", model);
        }
        request
            .call()
            .ok()
            .and_then(|mut r| r.body_mut().read_json().ok())
            .unwrap_or(Value::Null)
    }

    fn post(&self, path: &str, mut body: Value) -> Result<Value> {
        if let Some(model) = &self.model {
            body["model"] = json!(model);
        }
        let mut response = self
            .agent
            .post(format!("{}{path}", self.url))
            .send_json(&body)
            .with_context(|| {
                format!(
                    "No answer from llama-server at {}. Check that it is running and that the address and port are right.",
                    self.url
                )
            })?;
        let status = response.status();
        let text = response
            .body_mut()
            .read_to_string()
            .with_context(|| format!("The answer from {}{path} broke off. Try again.", self.url))?;
        if !status.is_success() {
            let reason = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                .unwrap_or_else(|| shorten(&text));
            bail!(
                "llama-server refused {path} with {}: {reason}. Check --model or --server-model, and that the prompt fits the server's context.",
                status.as_u16()
            );
        }
        serde_json::from_str(&text)
            .map_err(|_| self.unexpected(path, &Value::String(shorten(&text))))
    }

    fn unexpected(&self, path: &str, answer: &Value) -> anyhow::Error {
        anyhow!(
            "{}{path} did not answer the way llama-server does. Check that the address is a llama-server's. It said: {}",
            self.url,
            shorten(&answer.to_string())
        )
    }
}

fn shorten(text: &str) -> String {
    if text.chars().count() <= 200 {
        return text.to_string();
    }
    text.chars().take(200).chain("...".chars()).collect()
}
