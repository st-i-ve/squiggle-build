//! What a link shows about itself. Everything comes from the address; nothing is fetched.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Web,
    YouTube,
    GitHub,
    Figma,
    Loom,
    GoogleDrive,
    Vimeo,
    Spotify,
    Notion,
    Miro,
    Reddit,
    Wikipedia,
    X,
    StackOverflow,
    GitLab,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub service: Service,
    pub title: String,
    /// What kind of thing it is, such as "GitHub issue".
    pub kind: String,
}

struct Address<'a> {
    host: String,
    parts: Vec<&'a str>,
    query: &'a str,
}

fn split(url: &str) -> Option<Address<'_>> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let rest = rest.split('#').next().unwrap_or_default();
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    let host = parts.next()?;
    // "https://youtube.com@evil.example" is not YouTube, and neither is a port of it.
    let host = host.rsplit('@').next()?.split(':').next()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").or(host.strip_prefix("m.")).unwrap_or(&host).to_string();
    Some(Address { host, parts: parts.collect(), query })
}

/// "my-file%20name" as "my file name".
fn words(part: &str) -> String {
    let mut bytes = Vec::with_capacity(part.len());
    let mut rest = part.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let hex = tail.get(..2).and_then(|two| std::str::from_utf8(two).ok());
        match hex.filter(|_| byte == b'%').and_then(|two| u8::from_str_radix(two, 16).ok()) {
            Some(real) => {
                bytes.push(real);
                rest = &tail[2..];
            }
            None => {
                bytes.push(byte);
                rest = tail;
            }
        }
    }
    let text = String::from_utf8_lossy(&bytes).replace(['-', '_', '+'], " ");
    // Text from an address must not turn lines around or break them.
    let hidden = |c: char| c.is_control() || ('\u{200b}'..='\u{202e}').contains(&c) || ('\u{2060}'..='\u{2069}').contains(&c);
    text.chars().filter(|c| !hidden(*c)).take(200).collect::<String>().trim().to_string()
}

/// The card of a web address, or `None` if it is not one.
pub fn card(url: &str) -> Option<Card> {
    use Service as S;
    let Address { host, parts, query } = split(url)?;
    let first = parts.first().copied().unwrap_or_default();
    let named = |at: usize| parts.get(at).map(|part| words(part)).filter(|name| !name.is_empty());
    let make = |service, title: Option<String>, kind: &str| {
        let title = title.unwrap_or_else(|| host.clone());
        Some(Card { service, title, kind: kind.to_string() })
    };
    let field = |name: &str| {
        query.split('&').find_map(|pair| pair.strip_prefix(name)?.strip_prefix('=')).map(words)
    };
    match host.as_str() {
        "youtube.com" | "youtu.be" | "music.youtube.com" | "youtube-nocookie.com" => match first {
            "playlist" => make(S::YouTube, Some("Playlist".into()), "YouTube playlist"),
            "shorts" => make(S::YouTube, Some("Short video".into()), "YouTube Short"),
            "live" => make(S::YouTube, Some("Live video".into()), "YouTube live video"),
            "results" => make(S::YouTube, field("search_query"), "YouTube search"),
            name if name.starts_with('@') => make(S::YouTube, Some(name.into()), "YouTube channel"),
            "channel" | "c" | "user" => make(S::YouTube, named(1), "YouTube channel"),
            "" => make(S::YouTube, Some("YouTube".into()), "Website"),
            _ => {
                let title = match field("t").filter(|time| !time.is_empty()) {
                    Some(time) => format!("Video, from {}", clock(&time)),
                    None => "Video".into(),
                };
                make(S::YouTube, Some(title), "YouTube video")
            }
        },
        "github.com" | "gitlab.com" => {
            let (service, name) =
                if host == "github.com" { (S::GitHub, "GitHub") } else { (S::GitLab, "GitLab") };
            let [owner, repo, rest @ ..] = parts.as_slice() else {
                let title = if first.is_empty() { name.to_string() } else { first.to_string() };
                return make(service, Some(title), &format!("{name} profile"));
            };
            let repo = format!("{owner}/{}", repo.trim_end_matches(".git"));
            let rest = if rest.first() == Some(&"-") { &rest[1..] } else { rest };
            let numbered = |what: &str| rest.get(1).map(|n| format!("{repo} {what}{n}"));
            match rest.first().copied().unwrap_or_default() {
                "issues" if rest.len() > 1 => {
                    make(service, numbered("#"), &format!("{name} issue"))
                }
                "pull" | "merge_requests" if rest.len() > 1 => {
                    make(service, numbered("#"), &format!("{name} pull request"))
                }
                "discussions" if rest.len() > 1 => {
                    make(service, numbered("#"), &format!("{name} discussion"))
                }
                "commit" => {
                    let short = rest.get(1).map(|id| id.chars().take(7).collect::<String>());
                    make(service, short.map(|id| format!("{repo} {id}")), &format!("{name} commit"))
                }
                "releases" => make(service, Some(repo), &format!("{name} releases")),
                "blob" if rest.len() > 2 => {
                    let file = rest.last().copied().unwrap_or_default();
                    make(service, Some(format!("{file} in {repo}")), &format!("{name} file"))
                }
                _ => make(service, Some(repo), &format!("{name} repository")),
            }
        }
        "figma.com" => {
            let kind = match first {
                "proto" => "Figma prototype",
                "board" => "FigJam board",
                "slides" | "deck" => "Figma slides",
                "file" | "design" => "Figma design",
                "community" => "Figma Community",
                _ => "Figma",
            };
            make(S::Figma, named(2).or(Some("Figma".into())), kind)
        }
        "loom.com" => {
            // The name, if there is one, is in front of an id of 32 letters and digits.
            let name = named(1).and_then(|name| Some(name.rsplit_once(' ')?.0.to_string()));
            make(S::Loom, name.or(Some("Loom recording".into())), "Loom video")
        }
        "drive.google.com" | "docs.google.com" | "sheets.google.com" | "slides.google.com" => {
            let kind = match first {
                "document" => "Google document",
                "spreadsheets" => "Google spreadsheet",
                "presentation" => "Google slides",
                "forms" => "Google form",
                "drawings" => "Google drawing",
                _ if parts.contains(&"folders") => "Google Drive folder",
                "file" | "open" | "uc" => "Google Drive file",
                _ => "Google Drive",
            };
            make(S::GoogleDrive, Some(kind.into()), "Google Drive")
        }
        "vimeo.com" | "player.vimeo.com" => make(S::Vimeo, Some("Video".into()), "Vimeo video"),
        "open.spotify.com" => {
            let kind = parts.iter().find_map(|part| {
                ["track", "album", "playlist", "episode", "show", "artist"]
                    .into_iter()
                    .find(|kind| kind == part)
            });
            let title = match kind {
                Some("track") => "Song",
                Some("album") => "Album",
                Some("playlist") => "Playlist",
                Some("episode") => "Podcast episode",
                Some("show") => "Podcast",
                Some("artist") => "Artist",
                _ => "Spotify",
            };
            make(S::Spotify, Some(title.into()), "Spotify")
        }
        "miro.com" => make(S::Miro, Some("Board".into()), "Miro board"),
        "reddit.com" | "old.reddit.com" => match parts.as_slice() {
            ["r", sub, "comments", _, title, ..] => {
                make(S::Reddit, Some(words(title)), &format!("Reddit post in r/{sub}"))
            }
            ["r", sub, ..] => make(S::Reddit, Some(format!("r/{sub}")), "Reddit community"),
            _ => make(S::Reddit, Some("Reddit".into()), "Website"),
        },
        "x.com" | "twitter.com" => match parts.as_slice() {
            [user, "status", ..] => make(S::X, Some(format!("Post by @{user}")), "X"),
            [user, ..] => make(S::X, Some(format!("@{user}")), "X profile"),
            _ => make(S::X, Some("X".into()), "Website"),
        },
        "stackoverflow.com" => {
            make(S::StackOverflow, named(2), "Stack Overflow question")
        }
        name if name == "notion.so" || name.ends_with(".notion.site") => {
            let title = parts.last().map(|part| words(part)).and_then(|name| {
                Some(name.rsplit_once(' ')?.0.to_string())
            });
            make(S::Notion, title.or(Some("Notion page".into())), "Notion page")
        }
        name if name.ends_with(".wikipedia.org") => {
            make(S::Wikipedia, named(1), "Wikipedia article")
        }
        _ => make(S::Web, None, "Website"),
    }
}

/// "95" and "95s" as "1:35". Anything else stays.
fn clock(time: &str) -> String {
    match time.trim_end_matches('s').parse::<u32>() {
        Ok(all) if all >= 3600 => {
            format!("{}:{:02}:{:02}", all / 3600, all / 60 % 60, all % 60)
        }
        Ok(all) => format!("{}:{:02}", all / 60, all % 60),
        Err(_) => time.to_string(),
    }
}

/// What a file is, as far as its name says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Pdf,
    Audio,
    Video,
    Other,
}

pub fn file_kind(name: &str) -> FileKind {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending).to_ascii_lowercase();
    match ending.as_str() {
        "pdf" => FileKind::Pdf,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "wma" => FileKind::Audio,
        "mp4" | "mov" | "avi" | "mkv" | "webm" | "m4v" | "wmv" => FileKind::Video,
        _ => FileKind::Other,
    }
}
