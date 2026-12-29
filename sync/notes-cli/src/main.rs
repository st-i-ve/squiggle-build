//! `notes`: see README.md and skill/notes/SKILL.md.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use notes_cli::markdown::{Shown, show};
use notes_cli::{Hit, Notes};
use notes_sync::client::Client;
use serde_json::{Value, json};

#[derive(Parser)]
#[command(
    name = "notes",
    version,
    about = "Reads and writes your notes on your own server",
    after_help = "PAGE is a page's title, its id or the start of its id.\n\
                  BLOCK is a reference that \"notes read\" shows, such as a1b2c3@9f8e7d.\n\
                  TEXT is Markdown. \"-\" reads it from the standard input.\n\n\
                  The server's address and the token are read from ~/.config/notes/address and\n\
                  ~/.config/notes/token. NOTES_CONFIG names another folder."
)]
struct Args {
    /// Answer in JSON
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check the connection
    Status,
    /// All pages, nested ones indented
    List {
        /// The pages in the Trash instead
        #[arg(long)]
        trash: bool,
    },
    /// Find pages and blocks that have all of the words
    Search {
        #[arg(required = true)]
        words: Vec<String>,
    },
    /// Show a page as Markdown, with a reference in front of every block
    Read {
        page: String,
        /// Without references
        #[arg(long)]
        plain: bool,
        /// An earlier version, from "notes history"
        #[arg(long)]
        version: Option<u64>,
    },
    /// Make a page
    Create {
        title: String,
        #[arg(allow_hyphen_values = true)]
        text: Option<String>,
        /// The page to nest it in
        #[arg(long = "in", value_name = "PAGE")]
        parent: Option<String>,
    },
    /// Add text to the end of a page, or below a block
    Append {
        page: String,
        #[arg(allow_hyphen_values = true)]
        text: String,
        #[arg(long, value_name = "BLOCK")]
        after: Option<String>,
    },
    /// Replace the text of one block. Refused if the block was changed since it was read
    Edit {
        page: String,
        block: String,
        #[arg(allow_hyphen_values = true)]
        text: String,
    },
    /// Tick a to-do
    Tick {
        page: String,
        block: String,
        /// Take the tick away
        #[arg(long)]
        undo: bool,
    },
    /// Rows of tables and databases. A card on a board is a row, too
    Row {
        #[command(subcommand)]
        command: RowCommand,
    },
    /// Change the title of a page
    Rename { page: String, title: String },
    /// Move a page, and what is nested in it, to the Trash
    Trash { page: String },
    /// Bring a page back from the Trash
    Restore { page: String },
    /// Earlier versions of a page
    History { page: String },
    /// Bring back an earlier version of a page
    Revert { page: String, version: u64 },
}

#[derive(Subcommand)]
enum RowCommand {
    /// Add a row or card
    Add {
        page: String,
        block: String,
        /// Such as "Name=Buy fleece" "Status=To do"
        #[arg(value_name = "COLUMN=TEXT")]
        cells: Vec<String>,
    },
    /// Change cells of a row. Refused if the row was changed since it was read
    Set {
        page: String,
        block: String,
        row: String,
        #[arg(value_name = "COLUMN=TEXT", required = true)]
        cells: Vec<String>,
    },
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

fn config_folder() -> Result<PathBuf, String> {
    let named = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    named("NOTES_CONFIG")
        .or_else(|| Some(named("XDG_CONFIG_HOME")?.join("notes")))
        .or_else(|| Some(named("HOME").or_else(|| named("USERPROFILE"))?.join(".config/notes")))
        .ok_or_else(|| "NOTES_CONFIG has to name the folder with the address and the token".into())
}

/// Files that others on this machine can read are not used.
fn secret(path: &Path) -> Result<String, String> {
    let problem = |error: std::io::Error| format!("{} could not be read: {error}", path.display());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(path).map_err(problem)?.permissions().mode();
        if mode & 0o077 != 0 {
            let path = path.display();
            return Err(format!("Others can read {path}. Run: chmod 600 {path}"));
        }
    }
    fs::read_to_string(path).map_err(problem)
}

fn connect() -> Result<Notes, String> {
    let folder = config_folder()?;
    let address = folder.join("address");
    let address = fs::read_to_string(&address)
        .map_err(|error| format!("{} could not be read: {error}", address.display()))?;
    Ok(Notes::new(Client::new(&address, &secret(&folder.join("token"))?)?))
}

fn text(typed: &str) -> Result<String, String> {
    if typed != "-" {
        return Ok(typed.into());
    }
    let mut out = String::new();
    std::io::stdin().read_to_string(&mut out).map_err(|error| error.to_string())?;
    Ok(out)
}

fn as_json(shown: &Shown) -> Value {
    let mut out = json!({ "ref": shown.reference, "id": shown.id, "type": shown.kind,
        "depth": shown.depth, "markdown": shown.markdown });
    if let Some(rows) = &shown.rows {
        out["rows"] = rows.clone();
    }
    out
}

/// Every line under the first one starts at the same place.
fn print_blocks(all: &[Shown], plain: bool) {
    let widest = all.iter().map(|shown| shown.reference.len()).max().unwrap_or(0) + 2;
    let is_item = |kind: &str| ["bullet", "numbered", "todo"].contains(&kind);
    for (at, shown) in all.iter().enumerate() {
        // Or else two paragraphs would read as one.
        if plain && at > 0 && !(is_item(&shown.kind) && is_item(&all[at - 1].kind)) {
            println!();
        }
        let indent = " ".repeat(4 * shown.depth);
        for (n, line) in shown.markdown.split('\n').enumerate() {
            match (plain, n) {
                (true, _) => println!("{indent}{line}"),
                (_, 0) => println!("{:widest$}{indent}{line}", shown.reference),
                _ => println!("{:widest$}{indent}{line}", ""),
            }
        }
    }
}

fn print_hits(hits: &[Hit]) {
    let mut last = "";
    for hit in hits {
        if hit.page != last {
            println!("{}  {}", hit.page, hit.title);
            last = &hit.page;
        }
        if !hit.block.is_empty() {
            println!("    {}  {}", hit.block, hit.line);
        }
    }
    if hits.is_empty() {
        println!("Nothing found");
    }
}

fn run(args: Args) -> Result<(), String> {
    let json = args.json;
    let mut notes = connect()?;
    let changed = |all: &[Shown]| {
        if json {
            println!("{}", Value::from(all.iter().map(as_json).collect::<Vec<_>>()));
        } else {
            print_blocks(all, false);
        }
    };
    let done = |id: &str, said: &str| {
        if json { println!("{}", json!({ "id": id })) } else { println!("{said}") }
    };
    match args.command {
        Command::Status => {
            let (device, read_only) = notes.status()?;
            if json {
                println!("{}", json!({ "device": device, "read_only": read_only }));
            } else {
                println!("Connected as \"{device}\"{}", if read_only { ", read only" } else { "" });
            }
        }
        Command::List { trash } => {
            let list = notes.list(trash)?;
            if json {
                let list = list.iter().map(|e| json!({ "id": e.id, "title": e.title, "depth": e.depth }));
                println!("{}", Value::from(list.collect::<Vec<_>>()));
            } else {
                for entry in list {
                    println!("{}  {}{}", entry.id, "    ".repeat(entry.depth), entry.title);
                }
            }
        }
        Command::Search { words } => {
            let hits = notes.search(&words.join(" "))?;
            if json {
                let hits = hits.iter().map(|hit| {
                    json!({ "page": hit.page, "title": hit.title, "block": hit.block, "line": hit.line })
                });
                println!("{}", Value::from(hits.collect::<Vec<_>>()));
            } else {
                print_hits(&hits);
            }
        }
        Command::Read { page, plain, version } => {
            let page = notes.page(&page, version)?;
            let blocks = show(&page.value);
            if json {
                println!("{}", json!({ "id": page.id, "title": page.title, "trashed": page.trashed,
                    "version": page.version, "blocks": blocks.iter().map(as_json).collect::<Vec<_>>() }));
            } else {
                let trash = if page.trashed { ", in the Trash" } else { "" };
                if plain {
                    println!("# {}\n", page.title);
                } else {
                    println!("{} (page {}, version {}{trash})\n", page.title, page.id, page.version);
                }
                print_blocks(&blocks, plain);
            }
        }
        Command::Create { title, text: typed, parent } => {
            let typed = typed.map(|typed| text(&typed)).transpose()?.unwrap_or_default();
            let id = notes.create(&title, parent.as_deref(), &typed)?;
            done(&id, &format!("Made the page {id}"));
        }
        Command::Append { page, text: typed, after } => {
            changed(&notes.append(&page, after.as_deref(), &text(&typed)?)?);
        }
        Command::Edit { page, block, text: typed } => {
            changed(&notes.edit(&page, &block, &text(&typed)?)?);
        }
        Command::Tick { page, block, undo } => changed(&notes.tick(&page, &block, !undo)?),
        Command::Row { command } => {
            let row = match &command {
                RowCommand::Add { page, block, cells } => notes.row(page, block, None, cells)?,
                RowCommand::Set { page, block, row, cells } => {
                    notes.row(page, block, Some(row), cells)?
                }
            };
            if json { println!("{}", json!({ "ref": row })) } else { println!("Row {row}") }
        }
        Command::Rename { page, title } => done(&notes.rename(&page, &title)?, "Renamed"),
        Command::Trash { page } => done(&notes.trash(&page)?, "Moved to the Trash"),
        Command::Restore { page } => done(&notes.restore(&page)?, "Back from the Trash"),
        Command::History { page } => {
            let all = notes.history(&page)?;
            if json {
                println!("{}", serde_json::to_string(&all).map_err(|error| error.to_string())?);
            } else {
                for past in all {
                    let when = notes_cli::when(past.by.at);
                    println!("{:>6}  {when} UTC  {} ({})", past.version, past.by.device, past.by.via);
                }
            }
        }
        Command::Revert { page, version } => {
            done(&notes.revert(&page, version)?, &format!("Version {version} is back"));
        }
    }
    Ok(())
}
