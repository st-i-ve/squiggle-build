//! `notes-server`: see DESIGN.md and README.md.

use std::io::IsTerminal;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use notes_server::http;
use notes_server::store::{Limits, Store};
use notes_server::web::Site;

#[derive(Parser)]
#[command(name = "notes-server", version, about = "Keeps your notes in step between your own devices")]
struct Args {
    /// The folder with all data. It is made if it is not there
    #[arg(long, env = "NOTES_DATA", default_value = "notes-data", global = true)]
    data: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server
    Serve {
        /// The address to listen on: this machine's NetBird address and a port
        #[arg(long, default_value = "127.0.0.1:8484")]
        listen: SocketAddr,
        /// Also listen on an address that is not private
        #[arg(long)]
        allow_public: bool,
        /// The folder with the app for the browser, if it is to be had here
        #[arg(long)]
        web: Option<PathBuf>,
        /// Largest page
        #[arg(long, default_value_t = 8)]
        max_page_mb: u64,
        /// Largest attachment
        #[arg(long, default_value_t = 200)]
        max_file_mb: u64,
        /// All attachments together
        #[arg(long, default_value_t = 20)]
        max_files_gb: u64,
    },
    /// Devices and their tokens
    Token {
        #[command(subcommand)]
        command: TokenCommand,
    },
    /// The name and the password that browsers log in with
    Login {
        #[command(subcommand)]
        command: LoginCommand,
    },
    /// Copy everything into a new folder, also while the server runs
    Backup { to: PathBuf },
}

#[derive(Subcommand)]
enum LoginCommand {
    /// Set them, or change them. It asks for the password and does not show it
    Set { name: String },
    /// Nobody can log in any more. Browsers that are connected stay so: see "token revoke"
    Off,
    /// The name
    Show,
}

#[derive(Subcommand)]
enum TokenCommand {
    /// Make a token for a device. It is shown once
    Add {
        name: String,
        /// This device may read but not change anything
        #[arg(long)]
        read_only: bool,
        /// Write the token into a new file that only you can read, instead of showing it
        #[arg(long)]
        out: Option<PathBuf>,
    },
    List,
    /// The device cannot connect any more. What it has stays on it
    Revoke { name: String },
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<(), String> {
    const MB: u64 = 1024 * 1024;
    let open = |limits| Store::open(&args.data, limits).map_err(|error| error.to_string());
    match args.command {
        Command::Serve { listen, allow_public, web, max_page_mb, max_file_mb, max_files_gb } => {
            http::check_address(listen, allow_public)?;
            let limits = Limits {
                page: max_page_mb.saturating_mul(MB),
                file: max_file_mb.saturating_mul(MB),
                files: max_files_gb.saturating_mul(1024 * MB),
            };
            let site = match &web {
                Some(folder) => Site::read(folder).map_err(|error| format!("{}: {error}", folder.display()))?,
                None => Site::default(),
            };
            serve(listen, open(limits)?, open(limits)?, site)
        }
        Command::Token { command } => {
            let store = open(Limits::default())?;
            token(&store, command)
        }
        Command::Login { command } => login(&open(Limits::default())?, command),
        Command::Backup { to } => {
            open(Limits::default())?.backup(&to).map_err(|error| error.to_string())?;
            println!("Copied everything to {}", to.display());
            Ok(())
        }
    }
}

/// From the keyboard, without showing it, or the next line of what another program sends.
fn password(question: &str) -> Result<String, String> {
    if std::io::stdin().is_terminal() {
        return rpassword::prompt_password(question).map_err(|error| error.to_string());
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).map_err(|error| error.to_string())?;
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

fn login(store: &Store, command: LoginCommand) -> Result<(), String> {
    match command {
        LoginCommand::Set { name } => {
            let first = password("Password for the browser: ")?;
            if first != password("The same again: ")? {
                return Err("They were not the same, so nothing changed".into());
            }
            store.set_login(&name, &first).map_err(|error| error.to_string())?;
            println!("{} can log in now", name.trim());
        }
        LoginCommand::Off => {
            store.remove_login().map_err(|error| error.to_string())?;
            println!("Nobody can log in any more");
        }
        LoginCommand::Show => match store.login_name().map_err(|error| error.to_string())? {
            Some(name) => println!("{name}"),
            None => println!("No login is set"),
        },
    }
    Ok(())
}

fn token(store: &Store, command: TokenCommand) -> Result<(), String> {
    match command {
        TokenCommand::Add { name, read_only, out } => {
            if out.as_ref().is_some_and(|out| out.exists()) {
                return Err("This file is already there".into());
            }
            let token = store.add_device(&name, read_only).map_err(|error| error.to_string())?;
            match out {
                Some(out) => {
                    if let Err(error) = write_secret(&out, &token) {
                        let _ = store.revoke(&name);
                        return Err(format!("{} could not be written: {error}", out.display()));
                    }
                    println!("The token of {name} is in {}", out.display());
                }
                None => {
                    println!("{token}");
                    eprintln!("This is the token of {name}. It is not shown again.");
                }
            }
        }
        TokenCommand::List => {
            for device in store.devices().map_err(|error| error.to_string())? {
                let state = match (device.revoked, device.read_only) {
                    (true, _) => "revoked",
                    (_, true) => "reads",
                    _ => "reads and writes",
                };
                let days = (notes_server::store::now() - device.seen) / 86400;
                let seen = match (device.seen, days) {
                    (0, _) => "never used".to_string(),
                    (_, 0) => "used today".to_string(),
                    (_, days) => format!("used {days} days ago"),
                };
                println!("{}\t{state}\t{seen}", device.name);
            }
        }
        TokenCommand::Revoke { name } => {
            store.revoke(&name).map_err(|error| error.to_string())?;
            println!("{name} cannot connect any more");
        }
    }
    Ok(())
}

fn write_secret(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    writeln!(options.open(path)?, "{text}")
}

/// `upkeep` is a second connection to the same data, so that cleaning up holds nobody up.
#[tokio::main]
async fn serve(listen: SocketAddr, store: Store, mut upkeep: Store, site: Site) -> Result<(), String> {
    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .map_err(|error| format!("{listen} cannot be used: {error}"))?;
    tokio::spawn(async move {
        loop {
            let done = tokio::task::spawn_blocking(move || {
                if let Err(error) = upkeep.clean_up() {
                    eprintln!("error: cleaning up: {error}");
                }
                upkeep
            });
            match done.await {
                Ok(back) => upkeep = back,
                Err(_) => return,
            }
            tokio::time::sleep(Duration::from_secs(24 * 60 * 60)).await;
        }
    });
    println!("Listening on {listen}");
    http::serve(listener, store, site, stopped()).await.map_err(|error| error.to_string())
}

async fn stopped() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut end) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = ctrl_c => {}
                _ = end.recv() => {}
            }
            return;
        }
    }
    #[cfg(not(unix))]
    ctrl_c.await;
}
