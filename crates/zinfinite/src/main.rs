use clap::Parser;
use zinfinite::cli::{Cli, run};
use zinfinite::owner::reboot;

fn main() {
    reboot::exe();
    let cli = Cli::parse();
    let result = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        // The runtime is gone by the end of this arm, and everything it was running with it.
        Ok(runtime) => runtime.block_on(run(cli)),
        Err(e) => Err(e.into()),
    };
    if let Err(e) = result {
        eprintln!("zinfinite: {e:#}");
        // Started by a double click, the window would be gone before anybody could read that.
        if cfg!(windows) && std::env::args_os().len() == 1 {
            eprintln!("\nPress Enter to close.");
            let _ = std::io::stdin().read_line(&mut String::new());
        }
        std::process::exit(1);
    }
    reboot::become_new();
}
