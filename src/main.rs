mod ai;
mod cli;
mod config;
mod daemon;
mod mc;
mod wiki;

use std::env;

#[tokio::main]
async fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        #[cfg(windows)]
        Some("--desktop-protocol") => {
            println!("mcbot-desktop-v1");
            0
        }
        Some("daemon") => match daemon::run_daemon().await {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("[mcbot-daemon] fatal: {}", e);
                1
            }
        },
        Some("config-admin") => config::run_config_admin_stdin().await,
        _ => cli::run_cli(&args).await,
    };
    if code != 0 {
        std::process::exit(code);
    }
}
