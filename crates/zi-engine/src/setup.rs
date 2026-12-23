//! Choosing the text AI and the picture maker: on the first run, and by `/config` on the title screen.
//! One line takes either a key or an address. Whatever is typed is tried out before it is saved.
//!
//! A key is only ever sent to the service it belongs to: never to several, to see which one likes it.

use crate::codex;
use crate::config::{Before, Config, PictureConfig, TextConfig};
use crate::game::Out;
use crate::llm::Llm;
use crate::pictures::{self, Artist};
use crate::ui::{Style, UiEvent};
use anyhow::{Context, Result, anyhow, bail};
use reqwest::{StatusCode, Url};
use serde_json::Value;
use std::net::IpAddr;
use std::time::Duration;

pub struct Service {
    pub name: &'static str,
    pub base: &'static str,
    /// Taken without asking if the service has it.
    model: &'static str,
}
const SERVICES: [Service; 5] = [
    Service { name: "DeepSeek", base: "https://api.deepseek.com", model: "deepseek-flash" },
    Service { name: "OpenAI", base: "https://api.openai.com/v1", model: "" },
    Service { name: "Anthropic", base: "https://api.anthropic.com/v1", model: "" },
    Service { name: "Gemini", base: "https://generativelanguage.googleapis.com/v1beta/openai", model: "" },
    Service { name: "OpenRouter", base: "https://openrouter.ai/api/v1", model: "" },
];

/// The online service an address belongs to. All of these need a key.
pub fn service(base: &str) -> Option<&'static Service> {
    let host = Url::parse(base).ok()?.host_str()?.to_string();
    SERVICES.iter().find(|s| Url::parse(s.base).is_ok_and(|u| u.host_str() == Some(&host)))
}
fn called(name: &str) -> Option<&'static Service> {
    SERVICES.iter().find(|s| s.name.eq_ignore_ascii_case(name.trim()))
}
/// Whose key this is, if its shape says so beyond doubt.
fn whose(key: &str) -> Option<&'static Service> {
    let hex = |s: &str| s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    called(match key {
        k if k.starts_with("sk-ant-") => "Anthropic",
        k if k.starts_with("sk-or-") => "OpenRouter",
        k if k.starts_with("sk-proj-") || k.starts_with("sk-svcacct-") || k.contains("T3BlbkFJ") => "OpenAI",
        k if k.starts_with("AIza") || k.starts_with("AQ.") => "Gemini",
        k if k.strip_prefix("sk-").is_some_and(hex) => "DeepSeek",
        _ => return None,
    })
}

#[derive(Debug, PartialEq)]
enum Entry {
    Address(String),
    Key(String),
}

/// Whether this is an address, or the beginning of one, rather than a key.
fn address_like(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    if ["http://", "https://"].iter().any(|p| low.starts_with(p) || p.starts_with(&low)) {
        return true;
    }
    let host = s.split('/').next().unwrap_or("");
    let (name, port) = host.rsplit_once(':').map_or((host, None), |(h, p)| (h, Some(p)));
    let plain = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.');
    if name.eq_ignore_ascii_case("localhost") || port.is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit()) && plain) {
        return true;
    }
    let numbers = name.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let last = name.rsplit('.').next().unwrap_or("");
    plain
        && name.contains('.')
        && !name.bytes().any(|b| b.is_ascii_uppercase())
        && (numbers || (2..=12).contains(&last.len()) && last.bytes().all(|b| b.is_ascii_lowercase()))
}
/// How a line shows on the screen while a key may be typed: all but the start of anything that could be one.
pub fn masked(s: &str) -> String {
    let harmless = ["localhost", "built-in", "luna", "back", "codex", "ollama"]
        .iter()
        .any(|w| w.starts_with(&s.to_ascii_lowercase()));
    let short = s.chars().count() <= 6;
    if short || harmless || address_like(s.trim()) || called(s).is_some() {
        return s.into();
    }
    s.chars().enumerate().map(|(i, c)| if i < 4 { c } else { '*' }).collect()
}

fn entry(typed: &str) -> Result<Entry> {
    // As pasted from a shell or an .env file.
    let mut s = typed.trim().trim_start_matches("export ").trim();
    if let Some((name, value)) = s.split_once('=')
        && !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        s = value;
    }
    let s = s.trim().trim_matches(['"', '\'']);
    if address_like(s) {
        return address(s).map(Entry::Address);
    }
    if s.len() < 12 || !s.bytes().all(|b| b.is_ascii_graphic()) {
        bail!("That is neither a key nor an address");
    }
    Ok(Entry::Key(s.into()))
}

/// This machine, the local network or a tailnet.
fn nearby(u: &Url) -> bool {
    let host = u.host_str().unwrap_or("").trim_matches(['[', ']']).to_ascii_lowercase();
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => a.is_loopback() || a.is_private() || a.is_link_local() || tailnet(&IpAddr::V4(a)),
        Ok(IpAddr::V6(a)) => a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local(),
        Err(_) => !host.contains('.') || [".local", ".lan", ".internal", ".ts.net"].iter().any(|e| host.ends_with(e)),
    }
}
/// Tidies an address down to what `/models` and the rest are added to.
fn address(s: &str) -> Result<String> {
    let wrong = || anyhow!("That address makes no sense");
    let mut u = if s.contains("://") {
        Url::parse(s).map_err(|_| wrong())?
    } else {
        let u = Url::parse(&format!("http://{s}")).map_err(|_| wrong())?;
        if nearby(&u) { u } else { Url::parse(&format!("https://{s}")).map_err(|_| wrong())? }
    };
    if !["http", "https"].contains(&u.scheme()) || u.host_str().is_none() {
        return Err(wrong());
    }
    if !u.username().is_empty() || u.password().is_some() {
        bail!("Leave the name and password out of the address");
    }
    u.set_query(None);
    u.set_fragment(None);
    let mut out = u.as_str().trim_end_matches('/').to_string();
    for end in ["/chat/completions", "/images/generations", "/models", "/api/tags", "/api/generate", "/api/chat"] {
        if let Some(s) = out.strip_suffix(end) {
            out = s.into();
        }
    }
    Ok(out)
}
/// A key must not cross the open internet unencrypted.
fn safe_for_key(base: &str) -> Result<()> {
    let u = Url::parse(base)?;
    if u.scheme() != "https" && !nearby(&u) {
        bail!("A key would travel unprotected to that address; use one that starts with https");
    }
    Ok(())
}

/// What answered at an address.
enum Found {
    Models(String, Vec<String>),
    /// Something is there, but it has no list of models. The likely bases, best first.
    NoList(Vec<String>),
    WantsKey(String),
}
async fn look(address: &str, key: &str) -> Result<Found> {
    let http = reqwest::Client::builder()
        .user_agent("zinfinite")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()?;
    let known = service(address);
    let bases = match known {
        Some(s) => vec![s.base.to_string()],
        None if address.ends_with("/v1") => vec![address.to_string()],
        None => vec![format!("{address}/v1"), address.to_string()],
    };
    for base in &bases {
        let mut req = http.get(format!("{base}/models"));
        if !key.is_empty() {
            req = req.bearer_auth(key);
        }
        if known.is_some_and(|s| s.name == "Anthropic") {
            req = req.header("x-api-key", key).header("anthropic-version", "2023-06-01");
        }
        let r = req.send().await.map_err(|e| {
            let what = if e.is_timeout() { "took too long to answer" } else { "could not be reached" };
            anyhow!("{address} {what}")
        })?;
        match r.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN if key.is_empty() => {
                return Ok(Found::WantsKey(base.clone()));
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => bail!("The key was refused"),
            // This is how Gemini says it.
            StatusCode::BAD_REQUEST if known.is_some() => bail!("The key was refused"),
            s if s.is_server_error() || s == StatusCode::TOO_MANY_REQUESTS => {
                bail!("{address} answered with error {s}")
            }
            s if !s.is_success() => continue,
            _ => {}
        }
        let Ok(v) = r.json::<Value>().await else { continue };
        if let Some(list) = v["data"].as_array() {
            let id = |m: &Value| Some(m["id"].as_str()?.trim_start_matches("models/").to_string());
            return Ok(Found::Models(base.clone(), list.iter().filter_map(id).collect()));
        }
    }
    Ok(Found::NoList(bases))
}

#[derive(Clone, Copy, PartialEq)]
pub enum About {
    Text,
    Pictures,
    Network,
}
enum Want {
    /// A key or an address.
    Entry,
    KeyFor(String),
    /// A key whose owner is not known.
    Whose(String),
    Model {
        base: String,
        key: String,
        names: Vec<String>,
    },
}

/// The conversation. Pressing Enter on an empty line always leaves things as they are.
pub struct Setup {
    about: About,
    /// What to ask about after this, last first.
    after: Vec<About>,
    want: Want,
    /// Something was saved since this was last looked at.
    pub changed: bool,
    /// What came of the last question, to be shown once the title screen is back.
    pub last_word: String,
}

const OLLAMA: &str = "http://localhost:11434";
/// At most this many models are listed; any other can be named.
const LISTED: usize = 30;

impl Setup {
    pub async fn start(out: &Out, cfg: &Config, topics: &[About]) -> Setup {
        out.send(UiEvent::Clear).await;
        out.block(Style::Title, "SETTING UP").await;
        let mut after: Vec<About> = topics.iter().rev().copied().collect();
        let about = after.pop().unwrap_or(About::Text);
        let s = Setup { about, after, want: Want::Entry, changed: false, last_word: String::new() };
        s.ask(out, cfg).await;
        s
    }
    pub async fn leave(out: &Out) {
        out.send(UiEvent::Private { on: false }).await;
    }

    async fn ask(&self, out: &Out, cfg: &Config) {
        out.send(UiEvent::Private { on: self.about != About::Network && !matches!(self.want, Want::Model { .. }) })
            .await;
        let text = match (&self.want, self.about) {
            (Want::Entry, About::Text) => {
                let (now, enter) = if cfg.text_missing() {
                    ("The story needs a text AI, and there is none yet.".to_string(), "Enter leaves it for later")
                } else {
                    (format!("The story is told by {}.", text_now(&cfg.text)), "Enter keeps it")
                };
                let back = match &cfg.text.before {
                    Some(b) if cfg.text.base_url == codex::BASE => format!(" BACK returns to {}.", b.model),
                    _ => String::new(),
                };
                format!(
                    "THE TEXT AI\n\n{now}\n\nAn AI tells the story, and you choose which:\n\n\
                     Free, on this computer: install Ollama from ollama.com, fetch a model with it, and type OLLAMA here. It \
                     wants a good graphics card.\n\n\
                     Online, for a fraction of a cent a turn: paste an API key from DeepSeek, OpenAI, Anthropic, Gemini or \
                     OpenRouter. DeepSeek is what the game was made with.\n\n\
                     On a ChatGPT plan: type LUNA. It needs OpenAI's Codex program, signed in.\n\n\
                     Or type the address of any other model on your machine or network.{back} {enter}."
                )
            }
            (Want::Entry, About::Pictures) => {
                let enter = if cfg.pictures.chosen {
                    "Enter keeps it"
                } else if pictures::missing_file(&cfg.image_dir()).is_none() {
                    "Enter uses the built-in one, which is installed"
                } else {
                    "Enter goes without pictures"
                };
                let now = if cfg.pictures.chosen {
                    format!("Pictures: {}.", pictures_now(&cfg.pictures))
                } else {
                    "Browsers can show pictures of the story.".into()
                };
                format!(
                    "PICTURES\n\n{now}\n\nPaste an API key (Gemini or OpenAI), or type the address of an image server that has \
                     OpenAI's /v1/images/generations. BUILT-IN uses the program's own local one; OFF has none. CODEX draws \
                     only what /illustrate asks for, on your ChatGPT plan, and leaves the pictures of places as they are. {enter}."
                )
            }
            (Want::Entry, About::Network) => {
                let port = port(cfg);
                format!(
                    "THE BROWSER INTERFACE\n\nIt can be reached from {}.\n\nWho may open the game in a browser, with \
                     the web password?\n\n1. This machine only\n\n2. The local network\n\n3. The local network and your \
                     Tailscale devices\n\nThe internet is refused in every case. On the local network the password and \
                     whatever is typed travel unencrypted (port {port}). Enter keeps it as it is.",
                    network_now(&cfg.web.network)
                )
            }
            (Want::KeyFor(base), _) => {
                format!("{base} wants a key. Paste it here, or press Enter to go back.")
            }
            (Want::Whose(_), _) => {
                "Whose key is that? Type the name (DeepSeek, OpenAI, Anthropic, Gemini, OpenRouter) or \
                 the address of the service it belongs to. Until then it is sent nowhere. Enter goes back."
                    .into()
            }
            (Want::Model { names, .. }, _) => {
                let mut t = String::new();
                for (i, n) in names.iter().take(LISTED).enumerate() {
                    t += &format!("{:>3}. {n}\n", i + 1);
                }
                if names.len() > LISTED {
                    t += &format!("     and {} more\n", names.len() - LISTED);
                }
                if !t.is_empty() {
                    out.block(Style::Sheet, t.trim_end()).await;
                }
                "Which model? Type a number or a name. Enter goes back.".into()
            }
        };
        out.block(Style::Text, text).await;
    }

    /// Takes one line. True when there is nothing more to ask.
    pub async fn answer(&mut self, out: &Out, cfg: &mut Config, l: &str) -> bool {
        let echo = match self.want {
            Want::KeyFor(_) => "*".repeat(l.len().min(8)),
            Want::Model { .. } => l.into(),
            _ if masked(l) != l => format!("{}********", l.chars().take(4).collect::<String>()),
            _ => l.into(),
        };
        out.block(Style::Echo, echo).await;
        if l.is_empty() && !matches!(self.want, Want::Entry) {
            self.want = Want::Entry;
            self.ask(out, cfg).await;
            return false;
        }
        out.busy(Some("Trying it out")).await;
        let r = match self.about {
            About::Text => self.text(cfg, l).await,
            About::Pictures => self.pictures(cfg, l).await,
            About::Network => network(out, cfg, l).await,
        };
        out.busy(None).await;
        match r {
            Ok(Some(done)) => {
                // Somebody putting off the text AI on the first run isn't asked about the rest.
                let later = self.about == About::Text && cfg.text_missing() && !self.after.contains(&About::Network);
                let done = if done.is_empty() { done } else { format!("[{done}]") };
                let Some(next) = self.after.pop().filter(|_| !later) else {
                    self.last_word = done;
                    return true;
                };
                if !done.is_empty() {
                    out.notice(done).await;
                }
                (self.about, self.want) = (next, Want::Entry);
                self.ask(out, cfg).await;
            }
            Ok(None) => self.ask(out, cfg).await,
            Err(e) => out.notice(format!("[{e:#}. Nothing has been changed; try again.]")).await,
        }
        false
    }

    /// Works out address, key and model from what was typed, asking for whatever is lacking (`None`).
    async fn find(&mut self, l: &str) -> Result<Option<Choice>> {
        let (address, key) = match &self.want {
            Want::Model { base, key, names } => {
                let n: usize = l.trim_end_matches('.').parse().unwrap_or(0);
                let model = names.get(n.wrapping_sub(1)).cloned().unwrap_or_else(|| l.to_string());
                return Ok(Some(Choice { bases: vec![base.clone()], key: key.clone(), model, listed: true }));
            }
            Want::KeyFor(base) => (base.clone(), l.trim_matches(['"', '\'']).to_string()),
            Want::Whose(key) => {
                let base = match called(l) {
                    Some(s) => s.base.to_string(),
                    None if address_like(l) => address(l)?,
                    None => bail!("That is not a service I know, nor an address"),
                };
                (base, key.clone())
            }
            Want::Entry => match entry(l)? {
                Entry::Address(a) => (a, String::new()),
                Entry::Key(k) => match whose(&k) {
                    Some(s) => (s.base.to_string(), k),
                    None => {
                        self.want = Want::Whose(k);
                        return Ok(None);
                    }
                },
            },
        };
        if !key.is_empty() {
            safe_for_key(&address)?;
        }
        let known = service(&address);
        if self.about == About::Pictures
            && let Some(s) = known.filter(|s| !["OpenAI", "Gemini"].contains(&s.name))
        {
            bail!("{} can't be used for pictures here", s.name);
        }
        let (base, mut names) = match look(&address, &key).await? {
            Found::WantsKey(base) => {
                self.want = Want::KeyFor(base);
                return Ok(None);
            }
            Found::NoList(bases) if self.about == About::Pictures => {
                return Ok(Some(Choice { bases, key, model: String::new(), listed: false }));
            }
            Found::NoList(bases) => (bases[0].clone(), vec![]),
            Found::Models(base, names) => (base, names),
        };
        let has = |n: &str, words: &[&str]| words.iter().any(|w| n.to_lowercase().contains(w));
        let draws = ["image", "flux", "diffusion", "dall-e", "imagen", "sdxl"];
        let not_text = ["embed", "whisper", "tts", "moderation", "audio", "realtime", "transcribe", "rerank"];
        let suits = |n: &String| match self.about {
            About::Text => !has(n, &draws) && !has(n, &not_text),
            _ => has(n, &draws),
        };
        if names.iter().any(suits) {
            names.retain(suits);
        } else if self.about == About::Pictures && known.is_some() {
            bail!("The key works, but gives no access to a model that draws");
        }
        names.sort();
        let ready = known.filter(|s| names.iter().any(|n| n == s.model)).map(|s| s.model.to_string());
        if let Some(model) = ready.or_else(|| (names.len() == 1).then(|| names[0].clone())) {
            return Ok(Some(Choice { bases: vec![base], key, model, listed: true }));
        }
        if names.is_empty() && self.about == About::Pictures {
            return Ok(Some(Choice { bases: vec![base], key, model: String::new(), listed: true }));
        }
        self.want = Want::Model { base, key, names };
        Ok(None)
    }

    async fn text(&mut self, cfg: &mut Config, l: &str) -> Result<Option<String>> {
        if l.is_empty() {
            return Ok(Some(String::new()));
        }
        let mut new = cfg.clone();
        let on_luna = cfg.text.base_url == codex::BASE;
        match (&self.want, l.to_lowercase().as_str()) {
            (Want::Entry, "luna") => {
                if !on_luna {
                    let TextConfig { base_url, model, .. } = cfg.text.clone();
                    new.text.before = Some(Before { base_url, model });
                }
                (new.text.base_url, new.text.model) = (codex::BASE.into(), codex::MODEL.into());
            }
            (Want::Entry, "back") if on_luna && cfg.text.before.is_some() => {
                if let Some(b) = new.text.before.take() {
                    (new.text.base_url, new.text.model) = (b.base_url, b.model);
                }
            }
            (_, word) => {
                let ollama = matches!(self.want, Want::Entry) && word == "ollama";
                let found = self.find(if ollama { OLLAMA } else { l }).await;
                let found = if ollama {
                    found.context("Ollama doesn't seem to be running on this computer, or has no model yet")
                } else {
                    found
                };
                let Some(c) = found? else { return Ok(None) };
                new.text.base_url = c.bases[0].clone();
                new.text.api_key = c.key;
                new.text.api_key_file = None;
                new.text.model = c.model;
                new.text.before = None;
            }
        }
        Llm::new(&new)?.try_out().await?;
        let t = new.text;
        cfg.change(|c| c.text = t.clone())?;
        self.changed = true;
        Ok(Some(format!("It works, and is saved. The story will be told by {}.", text_now(&cfg.text))))
    }

    async fn pictures(&mut self, cfg: &mut Config, l: &str) -> Result<Option<String>> {
        let mut p = cfg.pictures.clone();
        let builtin = pictures::missing_file(&cfg.image_dir());
        let word = l.to_lowercase();
        let mut done = "";
        let codex = matches!(self.want, Want::Entry) && word == "codex";
        if !codex && !word.is_empty() {
            p.illustrate = String::new();
        }
        match (&self.want, word.as_str()) {
            (Want::Entry, "codex") => {
                codex::ready().await?;
                p.illustrate = "codex".into();
                // With nothing to draw the places, or no wish for it, there is only what is asked for.
                if p.mode == "off" || p.provider == "local" && !builtin_ready(cfg) {
                    p.mode = "ask".into();
                }
                done = "It is signed in, and that is saved. ";
            }
            (Want::Entry, "") if p.chosen => return Ok(Some(String::new())),
            (Want::Entry, "" | "built-in" | "builtin" | "built in") if builtin.is_none() => p.provider = "local".into(),
            (Want::Entry, "" | "off" | "none" | "no") => p.mode = "off".into(),
            (Want::Entry, "built-in" | "builtin" | "built in") => {
                let f = builtin.map(|f| f.display().to_string()).unwrap_or_default();
                bail!(
                    "It isn't installed: {f} is missing. In a terminal, `zinfinite setup-pictures` fetches it (about 5 GB)"
                )
            }
            _ => {
                let Some(c) = self.find(l).await? else { return Ok(None) };
                if service(&c.bases[0]).is_some_and(|s| s.name == "Gemini") {
                    (p.provider, p.gemini_key, p.gemini_model) = ("gemini".into(), c.key, c.model);
                    done = "The key was accepted, and is saved. ";
                } else {
                    (p.provider, p.api_key, p.model) = ("url".into(), c.key, c.model);
                    if p.api_key.is_empty() {
                        p.url = draws_at(cfg, &p, &c.bases).await?;
                        done = "It drew a test picture, and is saved. ";
                    } else if c.listed {
                        p.url = c.bases[0].clone();
                        done = "The key was accepted, and is saved. ";
                    } else {
                        bail!(
                            "That service has no list of models, so its key can't be checked without paying for a picture"
                        );
                    }
                }
            }
        }
        let off = matches!((&self.want, word.as_str()), (Want::Entry, "off" | "none" | "no"));
        if p.mode == "off" && !off && (p.provider != "local" || builtin_ready(cfg)) {
            p.mode = "auto".into();
        }
        p.chosen = true;
        cfg.change(|c| c.pictures = p.clone())?;
        self.changed = true;
        Ok(Some(format!("{done}Pictures: {}.", pictures_now(&cfg.pictures))))
    }
}
async fn network(out: &Out, cfg: &mut Config, l: &str) -> Result<Option<String>> {
    let to = match l.trim_end_matches('.') {
        "" => return Ok(Some(String::new())),
        "1" => "",
        "2" => "lan",
        "3" => "lan+tailscale",
        _ => bail!("Type 1, 2 or 3"),
    };
    // The password is set by another command, perhaps since this program started.
    if !to.is_empty() && Config::load_from(&cfg.config_file)?.web.password_hash.is_empty() {
        bail!("Set a web password first, in a terminal: zinfinite web set-password");
    }
    cfg.change(|c| c.web.network = to.into())?;
    out.send(UiEvent::Network).await;
    let mut t = format!("Saved. The browser interface can be reached from {}", network_now(to));
    for a in addresses(cfg) {
        t += &format!(", http://{a}");
    }
    Ok(Some(t + "."))
}
fn port(cfg: &Config) -> u16 {
    cfg.web.bind.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(7843)
}
fn network_now(network: &str) -> &'static str {
    match network {
        "lan" => "the local network",
        "lan+tailscale" => "the local network and your Tailscale devices",
        _ => "this machine only",
    }
}
/// Where others find the browser interface, as far as this machine can tell.
pub fn addresses(cfg: &Config) -> Vec<String> {
    // "Connecting" UDP sends nothing; it only picks the interface that would be used.
    let from = |to: &str| {
        let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        s.connect((to, 9)).ok()?;
        match s.local_addr().ok()?.ip() {
            IpAddr::V4(a) => Some(a),
            _ => None,
        }
    };
    let lan = from("192.0.2.1").filter(|a| a.is_private());
    let tail = from("100.100.100.100").filter(|a| tailnet(&IpAddr::V4(*a)));
    let found = match cfg.web.network.as_str() {
        "lan" => [lan, None],
        "lan+tailscale" => [lan, tail],
        _ => [None, None],
    };
    found.into_iter().flatten().map(|a| format!("{a}:{}", port(cfg))).collect()
}
/// The addresses Tailscale gives out.
pub fn tailnet(a: &IpAddr) -> bool {
    matches!(a, IpAddr::V4(a) if a.octets()[0] == 100 && (64..128).contains(&a.octets()[1]))
}
fn builtin_ready(cfg: &Config) -> bool {
    pictures::missing_file(&cfg.image_dir()).is_none()
}

struct Choice {
    bases: Vec<String>,
    key: String,
    model: String,
    /// The service answered with its models, so it took the key.
    listed: bool,
}

/// Draws a picture at the first of these addresses that can.
async fn draws_at(cfg: &Config, p: &PictureConfig, bases: &[String]) -> Result<String> {
    let mut wrong = anyhow!("nothing to try");
    for base in bases {
        let mut trial = cfg.clone();
        trial.pictures = PictureConfig { url: base.clone(), ..p.clone() };
        match Artist::new(&trial).sample().await {
            Ok(()) => return Ok(base.clone()),
            Err(e) => wrong = e,
        }
    }
    Err(wrong).context("No picture came from there")
}

fn text_now(t: &TextConfig) -> String {
    if t.base_url == codex::BASE {
        return format!("{} on your ChatGPT plan", t.model);
    }
    let at = service(&t.base_url).map_or(t.base_url.as_str(), |s| s.name);
    format!("{} at {at}", t.model)
}
fn pictures_now(p: &PictureConfig) -> String {
    if p.mode == "off" {
        return "off".into();
    }
    if p.by_codex() {
        let places = if p.mode == "ask" || p.paid() { "none".into() } else { drawn_by(p) };
        return format!("for /illustrate, drawn by Codex on your ChatGPT plan; of places, {places}");
    }
    drawn_by(p)
}
fn drawn_by(p: &PictureConfig) -> String {
    match p.provider.as_str() {
        "gemini" => format!("{} at Gemini, drawn only for /illustrate because they cost money", p.gemini_model),
        "url" => {
            let at = service(&p.url).map_or(p.url.as_str(), |s| s.name);
            let paid = if p.paid() { ", drawn only for /illustrate because they may cost money" } else { "" };
            format!("{} at {at}{paid}", if p.model.is_empty() { "drawn" } else { &p.model })
        }
        _ => "drawn on this machine by the built-in image server".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_addresses_are_told_apart() {
        for (typed, is) in [
            ("http://localhost:11434/", "http://localhost:11434"),
            ("localhost:11434", "http://localhost:11434"),
            ("192.168.1.5:8080/v1/chat/completions", "http://192.168.1.5:8080/v1"),
            ("attic.local", "http://attic.local"),
            ("api.example.com/v1", "https://api.example.com/v1"),
            ("https://Example.com/v1?x=1#y", "https://example.com/v1"),
        ] {
            assert_eq!(entry(typed).unwrap(), Entry::Address(is.into()), "{typed}");
            assert_eq!(masked(typed), typed);
        }
        let deepseek = format!("sk-{}", "0a".repeat(16));
        for (typed, owner) in [
            (deepseek.as_str(), Some("DeepSeek")),
            ("sk-ant-api03-abcdefgh", Some("Anthropic")),
            ("sk-or-v1-abcdefghijk", Some("OpenRouter")),
            ("sk-proj-abcdefghijk", Some("OpenAI")),
            ("AIzaSyAbCdEfGhIjK", Some("Gemini")),
            ("AQ.Ab8RN6KabcdefgH", Some("Gemini")),
            ("sk-somethingelse", None),
        ] {
            assert_eq!(entry(typed).unwrap(), Entry::Key(typed.into()));
            assert_eq!(whose(typed).map(|s| s.name), owner, "{typed}");
            assert!(!masked(typed).contains(&typed[4..]) && masked(typed).len() == typed.len());
        }
        assert_eq!(entry(&format!("export DEEPSEEK_API_KEY=\"{deepseek}\"")).unwrap(), Entry::Key(deepseek));
        for bad in ["1", "hello", "open the big red door", "http://", "http://me:secret@host/"] {
            assert!(entry(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn keys_do_not_travel_in_the_open() {
        assert!(safe_for_key("http://example.com/v1").is_err());
        for ok in
            ["https://example.com", "http://127.0.0.1:1", "http://100.100.1.2:8000", "http://attic:1", "http://[::1]:1"]
        {
            assert!(safe_for_key(ok).is_ok(), "{ok}");
        }
    }
}
