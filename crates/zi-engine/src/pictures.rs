//! Drawing scenes, one at a time, newest wish first. The local image server is started when a
//! picture is first wanted and stopped after a few idle minutes, so the graphics memory is free.

use crate::config::{Config, PictureConfig};
use crate::game::Bg;
use crate::llm::{Call, Llm};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};
use tokio::sync::Notify;
use tokio::sync::mpsc::UnboundedSender;

const IDLE: Duration = Duration::from_secs(300);

#[derive(Clone)]
pub struct Job {
    /// Same key, same picture.
    pub key: String,
    /// Notes to be put into plain words for the painter first, if there is a `teller`; else the prompt itself.
    pub prompt: String,
    pub teller: Option<(Arc<Llm>, String)>,
    pub file: PathBuf,
    /// The player asked for it by `/illustrate`.
    pub asked: bool,
    pub done: UnboundedSender<Bg>,
}

pub struct Painter {
    queue: Arc<Mutex<VecDeque<Job>>>,
    wake: Arc<Notify>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Painter {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Painter {
    pub fn start(cfg: &Config) -> Painter {
        let queue = Arc::new(Mutex::new(VecDeque::<Job>::new()));
        let wake = Arc::new(Notify::new());
        let (q, n) = (queue.clone(), wake.clone());
        let mut artist = Artist::new(cfg);
        let by_codex = cfg.pictures.by_codex();
        let task = tokio::spawn(async move {
            // These take a minute, and the others don't wait for them.
            let mut slow = tokio::task::JoinSet::new();
            loop {
                while slow.try_join_next().is_some() {}
                let job = q.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
                let Some(job) = job else {
                    if tokio::time::timeout(IDLE, n.notified()).await.is_err() {
                        artist.rest().await;
                        n.notified().await;
                    }
                    continue;
                };
                if job.asked && by_codex {
                    slow.spawn(async move {
                        let r = draw_by_codex(&job).await;
                        let _ = job.done.send(Bg::Painted { key: job.key, result: r.map_err(|e| format!("{e:#}")) });
                    });
                    continue;
                }
                let r = if job.file.exists() { Ok(()) } else { artist.draw(&job).await };
                let failed = r.is_err();
                let _ = job.done.send(Bg::Painted { key: job.key, result: r.map_err(|e| format!("{e:#}")) });
                if failed {
                    // Whatever is wrong is wrong for all of them.
                    q.lock().unwrap_or_else(|e| e.into_inner()).clear();
                }
            }
        });
        Painter { queue, wake, task }
    }
    /// Replaces everything still waiting.
    pub fn want(&self, jobs: Vec<Job>) {
        *self.queue.lock().unwrap_or_else(|e| e.into_inner()) = jobs.into();
        self.wake.notify_one();
    }
}

/// The local image server and its models.
fn files(dir: &Path) -> [PathBuf; 4] {
    let m = |f: &str| dir.join("models").join(f);
    [
        dir.join("bin").join(if cfg!(windows) { "sd-server.exe" } else { "sd-server" }),
        m("flux-2-klein-4b-Q4_0.gguf"),
        m("Qwen3-4B-Q4_K_M.gguf"),
        m("flux2-vae-small.safetensors"),
    ]
}
/// What the local image server still lacks, if anything.
pub fn missing_file(dir: &Path) -> Option<PathBuf> {
    files(dir).into_iter().find(|f| !f.exists())
}

/// Draws one picture at a time, by whichever means is configured.
pub struct Artist {
    cfg: PictureConfig,
    dir: PathBuf,
    http: reqwest::Client,
    server: Option<Child>,
}
impl Artist {
    pub fn new(cfg: &Config) -> Artist {
        Artist { cfg: cfg.pictures.clone(), dir: cfg.image_dir(), http: reqwest::Client::new(), server: None }
    }
    pub async fn draw(&mut self, job: &Job) -> Result<()> {
        if job.asked && self.cfg.by_codex() {
            return draw_by_codex(job).await;
        }
        let prompt = worded(job).await;
        let bytes = match self.cfg.provider.as_str() {
            "gemini" => self.gemini(&prompt).await?,
            "url" => self.images(&self.cfg.url, &prompt).await?,
            _ => {
                self.wake_server().await?;
                self.images(&self.url("/v1"), &prompt).await?
            }
        };
        keep(job, &bytes)
    }
    /// Draws something at the configured address and looks whether it is a picture.
    pub async fn sample(&self) -> Result<()> {
        let bytes = self.images(&self.cfg.url, "A small stone cottage on a green hill.").await?;
        let known = [&b"\x89PNG"[..], b"\xff\xd8\xff", b"RIFF"];
        if !known.iter().any(|k| bytes.starts_with(k)) {
            bail!("what came back is not a picture");
        }
        Ok(())
    }
    pub async fn rest(&mut self) {
        if let Some(mut c) = self.server.take() {
            let _ = c.kill().await;
        }
    }
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.cfg.local_port)
    }
    async fn up(&self) -> bool {
        tokio::net::TcpStream::connect(("127.0.0.1", self.cfg.local_port)).await.is_ok()
    }
    /// Starts the image server if it isn't running, and waits until it answers.
    pub async fn wake_server(&mut self) -> Result<()> {
        if let Some(c) = &mut self.server {
            match c.try_wait()? {
                None => return Ok(()),
                Some(_) => self.server = None,
            }
        }
        if self.up().await {
            return Ok(());
        }
        if let Some(f) = missing_file(&self.dir) {
            bail!("pictures aren't set up yet: {} is missing", f.display());
        }
        let [bin, net, llm, vae] = files(&self.dir);
        let log = std::fs::File::create(self.dir.join("server.log"))?;
        let mut cmd = Command::new(&bin);
        cmd.arg("--diffusion-model").arg(net).arg("--llm").arg(llm).arg("--vae").arg(vae);
        cmd.args(["--listen-ip", "127.0.0.1", "--listen-port", &self.cfg.local_port.to_string()]);
        cmd.args(["--cfg-scale", "1", "--steps", &self.cfg.steps.to_string()]);
        cmd.args(["--attn-type", "off,diffusion=flash"]);
        cmd.args(&self.cfg.local_args);
        // On a laptop with two graphics chips, Vulkan may otherwise pick the slow one.
        let nvidia = "/usr/share/vulkan/icd.d/nvidia_icd.json";
        if std::path::Path::new(nvidia).exists() && std::env::var_os("VK_DRIVER_FILES").is_none() {
            cmd.env("VK_DRIVER_FILES", nvidia);
        }
        cmd.env("LD_LIBRARY_PATH", self.dir.join("bin"));
        cmd.stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log).kill_on_drop(true);
        self.server = Some(cmd.spawn().context("starting the image server")?);
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(180) {
            if self.up().await {
                return Ok(());
            }
            if let Some(c) = &mut self.server
                && c.try_wait()?.is_some()
            {
                self.server = None;
                bail!("the image server stopped as it started; see {}", self.dir.join("server.log").display());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        self.rest().await;
        bail!("the image server took too long to start")
    }
    /// OpenAI's images API, which the local server speaks too.
    async fn images(&self, base: &str, prompt: &str) -> Result<Vec<u8>> {
        let openai = crate::setup::service(base).is_some_and(|s| s.name == "OpenAI");
        // OpenAI draws only in a few sizes.
        let size = if openai { "1536x1024".into() } else { format!("{}x{}", self.cfg.width, self.cfg.height) };
        let mut body = json!({
            "prompt": prompt, "n": 1, "size": size,
            "output_format": "jpeg", "output_compression": 88,
        });
        let ours = self.cfg.provider == "url";
        if ours && !self.cfg.model.is_empty() {
            body["model"] = json!(self.cfg.model);
        }
        let mut r = self.http.post(format!("{base}/images/generations")).timeout(Duration::from_secs(180));
        if ours && !self.cfg.api_key.is_empty() {
            r = r.bearer_auth(&self.cfg.api_key);
        }
        let r = r.json(&body);
        let v: Value = r.send().await.context("asking for a picture")?.error_for_status()?.json().await?;
        decode(v["data"][0]["b64_json"].as_str())
    }
    async fn gemini(&self, prompt: &str) -> Result<Vec<u8>> {
        if self.cfg.gemini_key.is_empty() {
            bail!("there is no gemini_key; /config on the title screen takes one");
        }
        let url = format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
            self.cfg.gemini_model
        );
        let r = self
            .http
            .post(url)
            .header("x-goog-api-key", &self.cfg.gemini_key)
            .json(&json!({"contents": [{"parts": [{"text": prompt}]}]}))
            .timeout(Duration::from_secs(120));
        let v: Value = r.send().await?.error_for_status()?.json().await?;
        let parts = v["candidates"][0]["content"]["parts"].as_array().cloned().unwrap_or_default();
        decode(parts.iter().find_map(|p| p["inlineData"]["data"].as_str()))
    }
}
async fn draw_by_codex(job: &Job) -> Result<()> {
    keep(job, &crate::codex::draw(&worded(job).await).await?)
}
fn keep(job: &Job, bytes: &[u8]) -> Result<()> {
    let tmp = job.file.with_extension("new");
    if let Some(dir) = job.file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&tmp, bytes).with_context(|| format!("saving {}", tmp.display()))?;
    std::fs::rename(&tmp, &job.file)?;
    Ok(())
}
/// A painter takes "a basin ringed with prints" for a washtub among framed pictures.
async fn worded(job: &Job) -> String {
    #[derive(Default, serde::Deserialize)]
    struct Told {
        #[serde(default)]
        picture: String,
    }
    let Some((llm, style)) = &job.teller else { return job.prompt.clone() };
    let user = format!("{}\nAnswer in JSON.", job.prompt);
    let system = include_str!("../../../prompts/paint.md").to_string();
    let told: Result<Told> = llm.json(Call { role: "picture", system, user, max_tokens: 400, temperature: 0.5 }).await;
    let told = told.map(|t| t.picture).unwrap_or_default();
    format!("{} {style}", if told.is_empty() { &job.prompt } else { &told })
}
fn decode(b64: Option<&str>) -> Result<Vec<u8>> {
    let s = b64.ok_or_else(|| anyhow!("the picture service sent no picture"))?;
    Ok(base64::engine::general_purpose::STANDARD.decode(s)?)
}
