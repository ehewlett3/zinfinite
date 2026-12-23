//! `zinfinite setup-pictures`: the local picture maker, stable-diffusion.cpp with FLUX.2 klein 4B. Program and models
//! come from their makers (Apache-2.0 and MIT licences) and are not part of Zinfinite.

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use std::io::Write;
use std::path::Path;
use std::process::Command;

const RELEASE: &str =
    "https://github.com/leejet/stable-diffusion.cpp/releases/download/master-1287-6e5e6da/sd-master-6e5e6da-bin-";
const MODELS: [(&str, &str); 3] = [
    (
        "flux2-vae-small.safetensors",
        "black-forest-labs/FLUX.2-small-decoder/resolve/main/full_encoder_small_decoder.safetensors",
    ),
    ("flux-2-klein-4b-Q4_0.gguf", "leejet/FLUX.2-klein-4B-GGUF/resolve/main/flux-2-klein-4b-Q4_0.gguf"),
    ("Qwen3-4B-Q4_K_M.gguf", "unsloth/Qwen3-4B-GGUF/resolve/main/Qwen3-4B-Q4_K_M.gguf"),
];

/// The build for this kind of machine, if its makers offer one.
fn build() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("Linux-Ubuntu-24.04-x86_64-vulkan.zip"),
        ("macos", "aarch64") => Some("Darwin-macOS-26.7.3-arm64.zip"),
        ("windows", "x86_64") => Some("win-vulkan-x64.zip"),
        _ => None,
    }
}

pub async fn run(dir: &Path) -> Result<()> {
    let (bin, models) = (dir.join("bin"), dir.join("models"));
    std::fs::create_dir_all(&bin)?;
    std::fs::create_dir_all(&models)?;
    println!("Setting up pictures in {} (about 5 GB in all).", dir.display());
    let server = bin.join(if cfg!(windows) { "sd-server.exe" } else { "sd-server" });
    if !server.exists() {
        let Some(build) = build() else {
            bail!(
                "there is no ready-made picture program for this kind of machine. Build stable-diffusion.cpp yourself, put \
                 sd-server in {} and run this again for the models",
                bin.display()
            )
        };
        let zip = bin.join("sd.zip");
        get(&format!("{RELEASE}{build}"), &zip).await?;
        unpack(&zip, &bin)?;
        if !server.exists() {
            bail!("{} did not come out of the download", server.display());
        }
        let _ = std::fs::remove_file(zip);
    }
    for (name, from) in MODELS {
        get(&format!("https://huggingface.co/{from}"), &models.join(name)).await?;
    }
    println!("Ready. `zinfinite images` draws a test picture; /config pictures, then BUILT-IN, uses it in the game.");
    Ok(())
}

/// Downloads a file unless it is there, going on from where an interrupted attempt left off.
async fn get(url: &str, to: &Path) -> Result<()> {
    if to.exists() {
        return Ok(());
    }
    let name = to.file_name().unwrap_or_default().to_string_lossy().to_string();
    let part = to.with_file_name(format!("{name}.part"));
    let http = reqwest::Client::builder()
        .user_agent("zinfinite")
        .connect_timeout(std::time::Duration::from_secs(20))
        .read_timeout(std::time::Duration::from_secs(60))
        .build()?;
    let mut tries = 0;
    loop {
        match piece(&http, url, &part, &name).await {
            Ok(()) => break,
            Err(e) if tries < 5 => {
                tries += 1;
                println!("\n{name}: {e:#}; trying again");
                tokio::time::sleep(std::time::Duration::from_secs(2 * tries)).await;
            }
            Err(e) => return Err(e.context(format!("fetching {name}; run this again to carry on"))),
        }
    }
    println!();
    std::fs::rename(&part, to)?;
    Ok(())
}
async fn piece(http: &reqwest::Client, url: &str, part: &Path, name: &str) -> Result<()> {
    let have = std::fs::metadata(part).map_or(0, |m| m.len());
    let mut req = http.get(url);
    if have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    let r = req.send().await?;
    if have > 0 && r.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        // Nothing is left to fetch.
        return Ok(());
    }
    let r = r.error_for_status()?;
    let on = r.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    let mut done = if on { have } else { 0 };
    let all = r.content_length().map(|n| n + done);
    let mut out = std::fs::OpenOptions::new().create(true).write(true).append(on).truncate(!on).open(part)?;
    let (mut body, mut shown) = (r.bytes_stream(), u64::MAX);
    while let Some(bytes) = body.next().await {
        let bytes = bytes.context("the connection broke off")?;
        out.write_all(&bytes)?;
        done += bytes.len() as u64;
        let mb = done / 10_000_000 * 10;
        if mb != shown {
            shown = mb;
            print!("\r{name}: {mb} of {} MB ", all.unwrap_or(done) / 1_000_000);
            let _ = std::io::stdout().flush();
        }
    }
    out.sync_all()?;
    if all.is_some_and(|n| n != done) {
        bail!("it came to an end too soon");
    }
    Ok(())
}
/// Every system has something that opens a zip file, though not the same thing.
fn unpack(zip: &Path, to: &Path) -> Result<()> {
    let ran = |c: &mut Command| c.status().is_ok_and(|s| s.success());
    if ran(Command::new("tar").arg("-xf").arg(zip).arg("-C").arg(to).stderr(std::process::Stdio::null()))
        || ran(Command::new("unzip").arg("-oq").arg(zip).arg("-d").arg(to))
        || ran(Command::new("python3").args(["-m", "zipfile", "-e"]).arg(zip).arg(to))
    {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let server = to.join("sd-server");
            if server.exists() {
                std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755))?;
            }
        }
        return Ok(());
    }
    bail!("could not unpack {}: is `unzip` installed?", zip.display())
}
