//! The settings file (`zinfinite config` says where it is), and where files live.

use crate::machine;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub text: TextConfig,
    pub pictures: PictureConfig,
    pub web: WebConfig,
    pub play: PlayConfig,
    /// Extra folders to look in for adventure files, besides the installed ones.
    pub adventure_dirs: Vec<PathBuf>,
    #[serde(skip)]
    pub data_dir: PathBuf,
    #[serde(skip)]
    pub config_file: PathBuf,
    /// Made by `stand_in`: a trial, not somebody's game.
    #[serde(skip)]
    pub trying_out: bool,
    /// For tests: the same dice every time.
    #[serde(skip)]
    pub seed: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TextConfig {
    /// Any OpenAI-compatible service: `https://api.deepseek.com`, `http://127.0.0.1:11434/v1` (Ollama)...
    pub base_url: String,
    pub model: String,
    /// The key itself, as `/config` saves it. It comes before the other ways of giving one.
    pub api_key: String,
    /// A file holding either the bare key or a `DEEPSEEK_API_KEY=...` line.
    pub api_key_file: Option<PathBuf>,
    pub timeout_secs: u64,
    /// Dollars per million tokens: input, cached input, output. Only used by the cost report.
    pub price: [f64; 3],
    /// The service Luna was chosen over, for BACK in `/config`. Its key stays where it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Before>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Before {
    pub base_url: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PictureConfig {
    /// "auto" draws each place when it is new or has changed, "ask" only on /illustrate, "off" never.
    /// With any provider but "local", which cost money, "auto" means "ask".
    pub mode: String,
    /// "local" (stable-diffusion.cpp's sd-server, run by this program), "url" (a server that speaks OpenAI's
    /// images API) or "gemini".
    pub provider: String,
    /// "codex" draws what `/illustrate` asks for on the player's ChatGPT plan, and leaves the rest to `provider`.
    pub illustrate: String,
    /// Whether the player has said what they want. Until then they are asked once.
    pub chosen: bool,
    /// For "url": what `/images/generations` is added to, and a key and a model if it wants them.
    pub url: String,
    pub api_key: String,
    pub model: String,
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    /// Folder holding `bin/` and `models/` for the local image server.
    pub local_dir: Option<PathBuf>,
    pub local_port: u16,
    /// Extra arguments for sd-server.
    pub local_args: Vec<String>,
    pub gemini_model: String,
    pub gemini_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WebConfig {
    pub bind: String,
    /// Who else may connect: "" nobody (`bind` alone decides), "lan" the local network, "lan+tailscale" the
    /// tailnet too. With either, the port of `bind` is opened on every IPv4 interface and the internet is refused.
    pub network: String,
    /// Argon2id hash, written by `zinfinite web set-password`.
    pub password_hash: String,
    /// Extra origin accepted behind a proxy, e.g. "https://my-machine.example.ts.net".
    pub public_origin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayConfig {
    /// "color", "white", "green", "amber" or "blue".
    pub theme: String,
    pub show_rolls: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            text: TextConfig::default(),
            pictures: PictureConfig::default(),
            web: WebConfig::default(),
            play: PlayConfig::default(),
            adventure_dirs: vec![],
            data_dir: default_data_dir(),
            config_file: default_config_file(),
            trying_out: false,
            seed: None,
        }
    }
}
impl Default for TextConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.deepseek.com".into(),
            model: "deepseek-flash".into(),
            api_key: String::new(),
            api_key_file: None,
            timeout_secs: 90,
            price: [0.15, 0.003, 0.60],
            before: None,
        }
    }
}
impl Default for PictureConfig {
    fn default() -> Self {
        Self {
            mode: "auto".into(),
            provider: "local".into(),
            illustrate: String::new(),
            chosen: false,
            url: String::new(),
            api_key: String::new(),
            model: String::new(),
            width: 512,
            height: 384,
            steps: 4,
            local_dir: None,
            local_port: 7844,
            local_args: vec![],
            gemini_model: "gemini-nano-banana-3".into(),
            gemini_key: String::new(),
        }
    }
}
impl PictureConfig {
    pub fn by_codex(&self) -> bool {
        self.illustrate == "codex"
    }
    /// Whether a picture may cost money. Such a service must never draw unasked.
    pub fn paid(&self) -> bool {
        self.provider == "gemini" || self.provider == "url" && !self.api_key.is_empty()
    }
}
impl Default for WebConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:7843".into(),
            network: String::new(),
            password_hash: String::new(),
            public_origin: String::new(),
        }
    }
}
impl Default for PlayConfig {
    fn default() -> Self {
        Self { theme: "white".into(), show_rolls: true }
    }
}

fn default_data_dir() -> PathBuf {
    std::env::var_os("ZINFINITE_DATA").map(PathBuf::from).unwrap_or_else(machine::data_dir)
}
fn default_config_file() -> PathBuf {
    std::env::var_os("ZINFINITE_CONFIG").map(PathBuf::from).unwrap_or_else(|| machine::config_dir().join("config.toml"))
}

impl Config {
    /// Reads the config file if there is one. A missing file means defaults.
    pub fn load() -> Result<Self> {
        Self::load_from(&default_config_file())
    }
    pub fn load_from(file: &Path) -> Result<Self> {
        let mut c: Config = match std::fs::read_to_string(file) {
            Ok(s) => toml::from_str(&s).with_context(|| format!("reading {}", file.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", file.display())),
        };
        if [&c.text.api_key, &c.pictures.api_key, &c.pictures.gemini_key].iter().any(|k| !k.is_empty()) {
            // Written by hand, perhaps, and open to others on this machine.
            machine::make_private(file);
        }
        c.data_dir = default_data_dir();
        c.config_file = file.to_path_buf();
        Ok(c)
    }
    /// Settings for trying the game out on the Claude program, or on Codex for "luna", away from the player's own games, keys and pictures.
    pub fn stand_in(model: &str, dir: &Path) -> Result<Config> {
        std::fs::create_dir_all(dir)?;
        let dir = dir.canonicalize()?;
        let real = default_data_dir();
        anyhow::ensure!(dir != real.canonicalize().unwrap_or(real), "that folder holds the real games; give another");
        let mut c =
            Config { config_file: dir.join("config.toml"), data_dir: dir, trying_out: true, ..Config::default() };
        let luna = model == "luna" || model.starts_with("gpt-");
        c.text.base_url = if luna { crate::codex::BASE } else { crate::llm::STAND_IN }.into();
        c.text.model = if model == "luna" { crate::codex::MODEL } else { model }.into();
        c.text.timeout_secs = 180;
        // What Haiku would cost by the token. On a plan nothing is charged.
        c.text.price = [0.10, 0.01, 0.50];
        c.pictures.chosen = true;
        c.pictures.mode = "off".into();
        Ok(c)
    }
    /// Changes these settings here and in the file, leaving alone whatever else has been written there since.
    pub fn change(&mut self, f: impl Fn(&mut Config)) -> Result<()> {
        let mut saved = Config::load_from(&self.config_file)?;
        f(&mut saved);
        saved.save().context("saving the config")?;
        f(self);
        Ok(())
    }
    /// Writes the config readable only by its owner: it may hold keys and a password hash.
    pub fn save(&self) -> Result<()> {
        use std::io::Write;
        if let Some(d) = self.config_file.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = self.config_file.with_extension("toml.new");
        // A leftover would keep its old permissions.
        let _ = std::fs::remove_file(&tmp);
        let mut f = machine::private(&mut std::fs::OpenOptions::new()).create_new(true).write(true).open(&tmp)?;
        f.write_all(toml::to_string_pretty(self)?.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, &self.config_file)?;
        Ok(())
    }
    pub fn saves_dir(&self) -> PathBuf {
        self.data_dir.join("saves")
    }
    pub fn image_dir(&self) -> PathBuf {
        self.pictures.local_dir.clone().unwrap_or_else(|| self.data_dir.join("image"))
    }
    /// Whether the text AI is an online service that still lacks its key.
    pub fn text_missing(&self) -> bool {
        crate::setup::service(&self.text.base_url).is_some() && self.text_key().is_empty()
    }
    /// The text key: config, then environment, then a key file. The environment's are DeepSeek's and go nowhere else.
    pub fn text_key(&self) -> String {
        if !self.text.api_key.trim().is_empty() {
            return self.text.api_key.trim().into();
        }
        let deepseek = crate::setup::service(&self.text.base_url).is_some_and(|s| s.name == "DeepSeek");
        if deepseek
            && let Ok(k) = std::env::var("DEEPSEEK_API_KEY")
            && !k.trim().is_empty()
        {
            return k.trim().into();
        }
        let file = std::env::var_os("ZINFINITE_KEY_FILE")
            .filter(|_| deepseek)
            .map(PathBuf::from)
            .or_else(|| self.text.api_key_file.clone());
        let Some(body) = file.and_then(|f| std::fs::read_to_string(f).ok()) else { return String::new() };
        for l in body.lines() {
            if let Some(v) = l.trim().strip_prefix("DEEPSEEK_API_KEY=") {
                return v.trim().trim_matches(['"', '\'']).into();
            }
        }
        let bare = body.trim();
        if bare.contains(['\n', '=', ' ']) { String::new() } else { bare.into() }
    }
}
