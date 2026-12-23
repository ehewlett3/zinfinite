//! Talking to the text model: any OpenAI-compatible service, or a script in tests.

use crate::config::{Config, TextConfig};
use crate::lax;
use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Call {
    /// Which job this is: "referee", "narrator", "room"... Recorded with its cost.
    pub role: &'static str,
    pub system: String,
    pub user: String,
    pub max_tokens: u32,
    pub temperature: f32,
}

#[derive(Debug, Clone)]
pub struct CallLog {
    pub role: &'static str,
    pub tokens_in: i64,
    pub tokens_cached: i64,
    pub tokens_out: i64,
    pub ms: i64,
    /// Milliseconds until the first words of a streamed answer.
    pub first_ms: i64,
    pub ok: bool,
}

/// The `base_url` that means the Claude program on this machine instead of a service. For trying the game out without
/// an API key: it answers on the player's own Claude plan. Slower to start than a service, and not for real play.
pub const STAND_IN: &str = "claude-cli";

type Script = Arc<dyn Fn(&Call) -> Result<String> + Send + Sync>;

pub struct Llm {
    http: reqwest::Client,
    cfg: TextConfig,
    key: String,
    script: Option<Script>,
    luna: crate::codex::Codex,
    log: Mutex<Vec<CallLog>>,
    /// Every question and answer goes here when ZINFINITE_TRACE names a file. For debugging prompts.
    trace: Option<std::path::PathBuf>,
}

impl Llm {
    fn trace(&self, c: &Call, answer: &str, ms: i64) {
        use std::io::Write;
        let Some(p) = &self.trace else { return };
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "######## {} ({ms} ms)\n{}\n-------- answer\n{answer}\n", c.role, c.user);
        }
    }
    pub fn new(cfg: &Config) -> Result<Llm> {
        Ok(Llm {
            http: reqwest::Client::builder()
                .user_agent("zinfinite")
                .connect_timeout(Duration::from_secs(10))
                .build()?,
            key: cfg.text_key(),
            cfg: cfg.text.clone(),
            script: None,
            luna: Default::default(),
            log: Mutex::default(),
            // The stand-in is for finding out what went wrong, so it always keeps notes.
            trace: std::env::var_os("ZINFINITE_TRACE")
                .map(Into::into)
                .or_else(|| cfg.trying_out.then(|| cfg.data_dir.join("trace.log"))),
        })
    }
    /// Answers from a function instead of a network. For tests.
    pub fn scripted(f: impl Fn(&Call) -> Result<String> + Send + Sync + 'static) -> Llm {
        Llm {
            http: reqwest::Client::new(),
            cfg: TextConfig::default(),
            key: String::new(),
            script: Some(Arc::new(f)),
            luna: Default::default(),
            log: Mutex::default(),
            trace: None,
        }
    }
    /// Asks the Claude program, shut off from tools, settings, projects and API keys: only the question goes in.
    async fn ask_claude(&self, c: &Call, log: &mut CallLog) -> Result<String> {
        use tokio::io::AsyncWriteExt;
        static AT_ONCE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
        let _turn = AT_ONCE.acquire().await?;
        let mut p = tokio::process::Command::new(crate::machine::program("claude"));
        p.args(["-p", "--model", &self.cfg.model, "--safe-mode", "--strict-mcp-config", "--no-session-persistence"])
            // It thinks first all the same (1,000 to 3,000 tokens): the program has no switch that stops Haiku. The API does.
            .args(["--effort", "low"])
            .args(["--tools", "", "--output-format", "json", "--system-prompt", &c.system])
            .env_clear()
            .envs(crate::machine::bare_env())
            .current_dir(std::env::temp_dir())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        let mut child = p.spawn().context("starting the claude program")?;
        let mut stdin = child.stdin.take().context("no way in")?;
        let ask = async {
            stdin.write_all(c.user.as_bytes()).await?;
            drop(stdin);
            anyhow::Ok(child.wait_with_output().await?)
        };
        let out = tokio::time::timeout(Duration::from_secs(self.cfg.timeout_secs), ask)
            .await
            .map_err(|_| anyhow!("the stand-in took too long"))??;
        let v: Value = serde_json::from_slice(&out.stdout).context("the stand-in gave no answer")?;
        let u = &v["usage"];
        let n = |k: &str| u[k].as_i64().unwrap_or(0);
        log.tokens_cached = n("cache_read_input_tokens");
        log.tokens_in = n("input_tokens") + n("cache_creation_input_tokens") + log.tokens_cached;
        log.tokens_out = n("output_tokens");
        let said = v["result"].as_str().unwrap_or_default().to_string();
        if v["is_error"].as_bool() != Some(false) {
            bail!("the stand-in could not answer: {}", crate::spec::clip(&said, 200));
        }
        Ok(said)
    }
    pub fn is_scripted(&self) -> bool {
        self.script.is_some()
    }
    /// Asks something small in the way the game asks, so that a model that can't play is found out now.
    pub async fn try_out(&self) -> Result<()> {
        let c = Call {
            role: "test",
            system: "You answer with one JSON object and nothing else.".into(),
            user: "Answer in JSON, exactly: {\"ready\": true}".into(),
            max_tokens: 200,
            temperature: 0.2,
        };
        let v: Value = self.json(c).await?;
        if !v.is_object() {
            bail!("the text AI answered, but not in the form the game needs");
        }
        Ok(())
    }
    /// Takes everything logged since the last time.
    pub fn drain_log(&self) -> Vec<CallLog> {
        std::mem::take(&mut *self.log.lock().unwrap_or_else(|e| e.into_inner()))
    }
    fn note(&self, l: CallLog) {
        self.log.lock().unwrap_or_else(|e| e.into_inner()).push(l);
    }

    fn body(&self, c: &Call, json_mode: bool, stream: bool) -> Value {
        let mut b = json!({
            "model": self.cfg.model,
            "messages": [{"role": "system", "content": c.system}, {"role": "user", "content": c.user}],
        });
        let service = crate::setup::service(&self.cfg.base_url).map_or("", |s| s.name);
        if matches!(service, "OpenAI" | "Anthropic") {
            // Their newer models refuse a temperature, and spend part of the allowance on thinking.
            b["max_completion_tokens"] = json!(c.max_tokens + 4000);
        } else {
            b["max_tokens"] = json!(c.max_tokens);
            b["temperature"] = json!(c.temperature);
        }
        // Anthropic refuses this format; its answers are found among whatever else it says.
        if json_mode && service != "Anthropic" {
            b["response_format"] = json!({"type": "json_object"});
        }
        if stream {
            b["stream"] = json!(true);
            b["stream_options"] = json!({"include_usage": true});
        }
        // Thinking is on by default and would double the wait.
        if service == "DeepSeek" {
            b["thinking"] = json!({"type": "disabled"});
        } else if self.cfg.base_url.contains("11434") {
            b["reasoning_effort"] = json!("none");
        }
        b
    }
    async fn post(&self, body: &Value) -> Result<reqwest::Response> {
        let url = format!("{}/chat/completions", self.cfg.base_url.trim_end_matches('/'));
        let mut req = self.http.post(url).json(body);
        if !self.key.is_empty() {
            req = req.bearer_auth(&self.key);
        }
        let send = tokio::time::timeout(Duration::from_secs(self.cfg.timeout_secs), req.send());
        let r = send.await.map_err(|_| anyhow!("the text AI took too long"))?.map_err(|e| {
            if e.is_connect() { anyhow!("could not reach the text AI") } else { anyhow!(e.without_url()) }
        })?;
        let status = r.status();
        if status.is_success() {
            return Ok(r);
        }
        let why = match status.as_u16() {
            401 | 403 => "the text AI refused the key".to_string(),
            404 => "the text AI has no such model".into(),
            402 => "the text AI account is out of credit".into(),
            429 => "the text AI says to slow down".into(),
            s => format!("the text AI answered with error {s}"),
        };
        Err(anyhow!(why).context(Retry(status.as_u16() == 429 || status.is_server_error())))
    }

    /// Asks for a JSON object. Tries once more if the answer is blank, broken or refused in passing.
    pub async fn json<T: DeserializeOwned>(&self, c: Call) -> Result<T> {
        let mut last = anyhow!("no answer");
        for attempt in 0..2 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(600)).await;
            }
            match self.once(&c).await {
                Ok(s) => match lax::read(&s) {
                    Ok(v) => return Ok(v),
                    Err(e) => last = anyhow!("the text AI's {} answer made no sense: {e}", c.role),
                },
                Err(e) => {
                    let give_up = e.downcast_ref::<Retry>().is_some_and(|r| !r.0);
                    last = e;
                    if give_up {
                        break;
                    }
                }
            }
        }
        Err(last)
    }
    async fn once(&self, c: &Call) -> Result<String> {
        let t = Instant::now();
        let mut log =
            CallLog { role: c.role, tokens_in: 0, tokens_cached: 0, tokens_out: 0, ms: 0, first_ms: 0, ok: false };
        let r = async {
            if let Some(f) = &self.script {
                return f(c);
            }
            if self.cfg.base_url == STAND_IN {
                return self.ask_claude(c, &mut log).await;
            }
            if self.cfg.base_url == crate::codex::BASE {
                let patience = Duration::from_secs(self.cfg.timeout_secs);
                return self.luna.ask(&self.cfg.model, c, patience, &mut log, &mut |_| {}).await;
            }
            let r = self.post(&self.body(c, true, false)).await?;
            let v: Value = tokio::time::timeout(Duration::from_secs(self.cfg.timeout_secs), r.json())
                .await
                .map_err(|_| anyhow!("the text AI took too long"))?
                .context("reading the text AI's answer")?;
            usage(&v["usage"], &mut log);
            Ok(v["choices"][0]["message"]["content"].as_str().unwrap_or_default().to_string())
        }
        .await;
        log.ms = t.elapsed().as_millis() as i64;
        log.ok = r.is_ok();
        let why = r.as_ref().err().map(|e| format!("(error: {e:#})"));
        self.trace(c, r.as_deref().unwrap_or(why.as_deref().unwrap_or_default()), log.ms);
        self.note(log);
        r
    }

    /// Asks for prose and hands it over as it arrives.
    pub async fn stream(&self, c: Call, on: &mut (dyn FnMut(&str) + Send)) -> Result<String> {
        if let Some(f) = &self.script {
            let s = f(&c)?;
            on(&s);
            return Ok(s);
        }
        if self.cfg.base_url == STAND_IN {
            let s = self.once(&c).await?;
            on(&s);
            return Ok(s);
        }
        let t = Instant::now();
        let mut log =
            CallLog { role: c.role, tokens_in: 0, tokens_cached: 0, tokens_out: 0, ms: 0, first_ms: 0, ok: false };
        if self.cfg.base_url == crate::codex::BASE {
            let patience = Duration::from_secs(self.cfg.timeout_secs.min(45));
            let r = self.luna.ask(&self.cfg.model, &c, patience, &mut log, on).await;
            log.ms = t.elapsed().as_millis() as i64;
            log.ok = r.is_ok();
            let why = r.as_ref().err().map(|e| format!("(error: {e:#})"));
            self.trace(&c, r.as_deref().unwrap_or(why.as_deref().unwrap_or_default()), log.ms);
            self.note(log);
            return r;
        }
        let body = self.body(&c, false, true);
        let r = match self.post(&body).await {
            Err(e) if e.downcast_ref::<Retry>().is_none_or(|r| r.0) => {
                tokio::time::sleep(Duration::from_millis(600)).await;
                self.post(&body).await?
            }
            r => r?,
        };
        let mut bytes = r.bytes_stream();
        let (mut buf, mut all) = (Vec::<u8>::new(), String::new());
        let idle = Duration::from_secs(self.cfg.timeout_secs.min(45));
        let mut cut = None;
        'read: loop {
            let chunk = match tokio::time::timeout(idle, bytes.next()).await {
                Err(_) => {
                    cut = Some("the text AI stopped in mid-sentence");
                    break;
                }
                Ok(None) => break,
                Ok(Some(Err(_))) => {
                    cut = Some("the connection to the text AI dropped");
                    break;
                }
                Ok(Some(Ok(c))) => c,
            };
            buf.extend_from_slice(&chunk);
            while let Some(n) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=n).collect();
                let line = String::from_utf8_lossy(&line);
                let Some(data) = line.trim().strip_prefix("data:") else { continue };
                if data.trim() == "[DONE]" {
                    break 'read;
                }
                let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
                usage(&v["usage"], &mut log);
                if let Some(d) = v["choices"][0]["delta"]["content"].as_str().filter(|d| !d.is_empty()) {
                    if all.is_empty() {
                        log.first_ms = t.elapsed().as_millis() as i64;
                    }
                    all.push_str(d);
                    on(d);
                }
            }
        }
        log.ms = t.elapsed().as_millis() as i64;
        log.ok = cut.is_none() && !all.trim().is_empty();
        self.trace(&c, &all, log.ms);
        self.note(log);
        match cut {
            Some(why) => bail!(why),
            None if all.trim().is_empty() => bail!("the text AI had nothing to say"),
            None => Ok(all),
        }
    }
}

fn usage(u: &Value, log: &mut CallLog) {
    if u.is_object() {
        log.tokens_in = u["prompt_tokens"].as_i64().unwrap_or(0);
        log.tokens_out = u["completion_tokens"].as_i64().unwrap_or(0);
        log.tokens_cached = u["prompt_cache_hit_tokens"]
            .as_i64()
            .or_else(|| u["prompt_tokens_details"]["cached_tokens"].as_i64())
            .unwrap_or(0);
    }
}

/// Marks an error as worth trying again, or not.
#[derive(Debug)]
struct Retry(bool);
impl std::fmt::Display for Retry {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("the text AI could not answer")
    }
}
