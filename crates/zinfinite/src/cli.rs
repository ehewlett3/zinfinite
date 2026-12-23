//! The command line. Add new subcommands to `Command` and a match arm in `run`.

use crate::owner::hub::HubMsg;
#[cfg(unix)]
use crate::owner::proto::ClientMsg;
use crate::owner::proto::Control;
use crate::owner::serve;
use crate::{client, tools, web};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use std::io::IsTerminal;
use zi_engine::config::Config;

#[derive(Parser)]
#[command(name = "zinfinite", version, about = "AI-run text adventures in the Infocom style")]
pub struct Cli {
    /// Run the game inside this process, with no background owner.
    #[arg(long)]
    direct: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Serve the browser interface (in the foreground when no action is given).
    Web {
        #[command(subcommand)]
        action: Option<WebAction>,
    },
    /// Show where the config file is and what it says, without the secrets.
    Config,
    /// Play lines from standard input and print the result, without a screen.
    Play {
        /// Draw pictures too, as if a browser were watching.
        #[arg(long)]
        pictures: bool,
        /// Use the Claude program on this machine instead of the text AI, with games kept in this folder.
        #[arg(long, value_name = "FOLDER")]
        stand_in: Option<std::path::PathBuf>,
        /// "haiku" or another Claude model, or "luna", which goes through Codex on your ChatGPT plan.
        #[arg(long, default_value = "haiku")]
        model: String,
    },
    /// Let a model play an adventure, using the Claude program instead of the API key, and report what went wrong.
    Playtest {
        /// The adventure's file name without .txt.
        #[arg(default_value = "house-below-the-hill")]
        adventure: String,
        #[arg(long, default_value_t = 25)]
        turns: u32,
        /// Where the games go. The player's own are never touched.
        #[arg(long, value_name = "FOLDER")]
        dir: Option<std::path::PathBuf>,
        /// "haiku" or another Claude model, or "luna", which goes through Codex on your ChatGPT plan.
        #[arg(long, default_value = "haiku")]
        model: String,
        /// Go on with the last game in the folder given with --dir, for as many turns again.
        #[arg(long, requires = "dir")]
        carry_on: bool,
        /// What sort of player to be.
        #[arg(long, default_value = "curious and practical; does the errand first, but tries things on the way")]
        player: String,
    },
    /// Check adventure files.
    Check { files: Vec<std::path::PathBuf> },
    /// What the text AI has cost, by game.
    Costs,
    /// The licences of Zinfinite and of the Zork adventures in it
    #[command(alias = "licenses")]
    Licences,
    /// Draw a test picture and time it.
    Images {
        #[arg(default_value = "A stone cellar with a brass-bound trapdoor, muted storybook illustration.")]
        prompt: String,
        #[arg(long, default_value_t = 3)]
        count: u32,
    },
    /// Fetch the free local picture maker (about 5 GB). Safe to run again: it carries on where it stopped.
    SetupPictures {
        /// Put it in this folder instead of the usual one.
        folder: Option<std::path::PathBuf>,
    },
    /// Stop the background game process, after it finishes saving.
    Stop,
    /// The background process itself; started automatically.
    #[command(hide = true)]
    Owner {
        /// Taking over from an earlier run, web interface and all.
        #[arg(long)]
        again: bool,
    },
}

#[derive(Subcommand, Clone, Copy)]
pub enum WebAction {
    /// Start it inside the background game process.
    Start,
    Stop,
    Status,
    /// Set the password for signing in.
    SetPassword,
}

pub async fn run(cli: Cli) -> Result<()> {
    let cfg = Config::load()?;
    match cli.command {
        None if cli.direct => direct(cfg).await,
        None => background::play(cfg).await,
        Some(Command::Owner { again }) => background::be(cfg, again).await,
        Some(Command::Web { action: None }) => {
            // Somebody trying this for the first time should not have to look up another command.
            let cfg = if cfg.web.password_hash.is_empty() && std::io::stdin().is_terminal() {
                println!("The browser interface needs a password of your choosing.");
                set_password(cfg)?;
                Config::load()?
            } else {
                cfg
            };
            web::check_password_set(&cfg)?;
            background::web_foreground(cfg).await
        }
        Some(Command::Web { action: Some(WebAction::SetPassword) }) => set_password(cfg),
        Some(Command::Web { action: Some(WebAction::Start) }) => {
            web::check_password_set(&cfg)?;
            background::web_start(cfg).await
        }
        Some(Command::Web { action: Some(WebAction::Stop) }) => background::tell_running(Control::WebStop).await,
        Some(Command::Web { action: Some(WebAction::Status) }) => background::tell_running(Control::WebStatus).await,
        Some(Command::Stop) => background::tell_running(Control::Stop).await,
        Some(Command::Play { pictures, stand_in: None, .. }) => tools::play(cfg, pictures).await,
        Some(Command::Play { stand_in: Some(dir), model, .. }) => {
            tools::play(Config::stand_in(&model, &dir)?, false).await
        }
        Some(Command::Playtest { adventure, turns, dir, model, carry_on, player }) => {
            let dir =
                dir.unwrap_or_else(|| std::env::temp_dir().join(format!("zinfinite-playtest-{}", std::process::id())));
            tools::playtest(Config::stand_in(&model, &dir)?, &adventure, turns, carry_on, &player).await
        }
        Some(Command::Check { files }) => tools::check(&files),
        Some(Command::Costs) => tools::costs(&cfg),
        Some(Command::Licences) => tools::licences(),
        Some(Command::Images { prompt, count }) => tools::images(cfg, &prompt, count).await,
        Some(Command::SetupPictures { folder }) => crate::fetch::run(&folder.unwrap_or(cfg.image_dir())).await,
        Some(Command::Config) => show_config(cfg),
    }
}

/// Everything in one process: the hub, and this terminal as its only client.
async fn direct(cfg: Config) -> Result<()> {
    // The same protocol as the socket, over an in-memory pipe.
    let (mine, theirs) = tokio::io::duplex(256 * 1024);
    let (hub, done) = serve::start(cfg.clone(), None, false).await?;
    let bridge = tokio::spawn(serve::bridge(theirs, hub.clone(), cfg.config_file.clone()));
    let (read, write) = tokio::io::split(mine);
    let result = client::run(&cfg, read, write).await;
    hub.send(HubMsg::Shutdown("Goodbye.".into())).await;
    let _ = done.await;
    bridge.abort();
    result
}

/// Talking to the game process in the background, and starting it.
#[cfg(unix)]
mod background {
    use super::*;
    use crate::owner::proto::{OwnerMsg, PROTOCOL_VERSION, recv_owner, send_client};
    use crate::owner::runtime::{self, Paths};
    use crate::owner::{reboot, spawn};
    use tokio::net::UnixStream;

    pub async fn play(cfg: Config) -> Result<()> {
        let paths = Paths::find()?;
        let (read, write) = spawn::connect_or_start(&cfg, &paths).await?.into_split();
        client::run(&cfg, read, write).await
    }
    /// `zinfinite owner`.
    pub async fn be(cfg: Config, again: bool) -> Result<()> {
        let paths = Paths::find()?;
        if again {
            reboot::pick_up();
        }
        match runtime::try_lock(&paths)? {
            Some(lock) => serve::run(cfg, paths, lock, again).await,
            None => Ok(()), // somebody else won the election
        }
    }
    pub async fn web_start(cfg: Config) -> Result<()> {
        let paths = Paths::find()?;
        let stream = spawn::connect_or_start(&cfg, &paths).await?;
        report(control(stream, Control::WebStart).await?)
    }

    async fn control(stream: UnixStream, action: Control) -> Result<(bool, String)> {
        let (mut read, mut write) = stream.into_split();
        send_client(&mut write, &ClientMsg::Control { version: PROTOCOL_VERSION, action }).await?;
        match recv_owner(&mut read).await? {
            Some(OwnerMsg::Reply { ok, message }) => Ok((ok, message)),
            Some(OwnerMsg::Refused { reason }) => Ok((false, reason)),
            _ => bail!("the game process did not answer"),
        }
    }

    fn report((ok, message): (bool, String)) -> Result<()> {
        if !ok {
            bail!("{message}");
        }
        println!("{message}");
        Ok(())
    }

    /// A request that only makes sense if an owner is already running.
    pub async fn tell_running(action: Control) -> Result<()> {
        let paths = Paths::find()?;
        match spawn::connect(&paths).await {
            Some(stream) => report(control(stream, action).await?),
            None => {
                println!("No game is running.");
                Ok(())
            }
        }
    }

    /// `zinfinite web`: be the owner, or keep the running owner's web server up until Ctrl-C.
    pub async fn web_foreground(cfg: Config) -> Result<()> {
        let paths = Paths::find()?;
        if let Some(lock) = runtime::try_lock(&paths)? {
            return serve::run(cfg, paths, lock, true).await;
        }
        let stream = spawn::connect_or_start(&cfg, &paths).await?;
        report(control(stream, Control::WebStart).await?)?;
        println!("Press Ctrl-C to stop the web interface.");
        tokio::signal::ctrl_c().await?;
        tell_running(Control::WebStop).await
    }
}
/// Without one, the game lives in the window it was started in.
#[cfg(not(unix))]
mod background {
    use super::*;

    pub async fn play(cfg: Config) -> Result<()> {
        let _only = only_one(&cfg)?;
        direct(cfg).await
    }
    /// Two windows writing the same saved game would spoil it.
    fn only_one(cfg: &Config) -> Result<std::fs::File> {
        std::fs::create_dir_all(&cfg.data_dir)?;
        let f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(cfg.data_dir.join("playing.lock"))?;
        if f.try_lock().is_err() {
            bail!("the game is already open in another window");
        }
        Ok(f)
    }
    pub async fn be(_: Config, _: bool) -> Result<()> {
        bail!("there is no background game process on this system")
    }
    pub async fn web_start(_: Config) -> Result<()> {
        bail!("on this system, `zinfinite web` serves browsers for as long as its window is open")
    }
    pub async fn tell_running(_: Control) -> Result<()> {
        println!("On this system the game runs in the window it was started in; /quit or Ctrl-C there ends it.");
        Ok(())
    }
    pub async fn web_foreground(cfg: Config) -> Result<()> {
        let _only = only_one(&cfg)?;
        let (hub, mut done) = serve::start(cfg, None, true).await?;
        println!("Press Ctrl-C to stop.");
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = &mut done => return Ok(()) }
        hub.send(HubMsg::Shutdown("The game was stopped.".into())).await;
        let _ = done.await;
        Ok(())
    }
}

fn read_password(prompt: &str) -> Result<String> {
    if std::io::stdin().is_terminal() {
        return Ok(rpassword::prompt_password(prompt)?);
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

fn set_password(mut cfg: Config) -> Result<()> {
    let first = read_password("New web password: ")?;
    web::auth::check_password(&first)?;
    if std::io::stdin().is_terminal() && read_password("Again: ")? != first {
        bail!("the passwords differ");
    }
    cfg.web.password_hash = web::auth::hash_password(&first)?;
    cfg.save().context("saving the config")?;
    println!("Password saved in {}.", cfg.config_file.display());
    if cfg!(unix) {
        println!("If the web interface is already running, restart it: zinfinite web stop && zinfinite web start");
    }
    Ok(())
}

fn show_config(mut cfg: Config) -> Result<()> {
    for secret in
        [&mut cfg.text.api_key, &mut cfg.pictures.api_key, &mut cfg.pictures.gemini_key, &mut cfg.web.password_hash]
    {
        if !secret.is_empty() {
            *secret = "(hidden)".into();
        }
    }
    let exists = if cfg.config_file.exists() { "" } else { " (not created yet; these are the defaults)" };
    println!("# {}{exists}\n# data: {}", cfg.config_file.display(), cfg.data_dir.display());
    print!("{}", toml::to_string_pretty(&cfg)?);
    Ok(())
}
