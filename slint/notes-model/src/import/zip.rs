//! Reads a .zip where it is, or a folder as if it were one. Nothing is unpacked to disk, and no path in it is ever used as a
//! path on this PC.
//!
//! Notion wraps its export in a second .zip. If that one is stored without compression, which
//! is the usual case, it is read in place; otherwise it is unpacked into memory.

use crate::os::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use flate2::Crc;
use flate2::read::DeflateDecoder;

pub const MAX_ENTRIES: usize = 200_000;
/// Everything together, unpacked.
const MAX_TOTAL: u64 = 100 << 30;
/// A compressed .zip inside the .zip has to fit into memory.
const MAX_INNER: u64 = 1 << 30;
/// The list of files at the end of a .zip.
const MAX_LIST: u64 = 256 << 20;

pub trait Source: Read + Seek + Send {}
impl<T: Read + Seek + Send> Source for T {}

#[derive(Clone, Debug)]
pub struct Entry {
    /// Clean: `/` between the parts, no `..`, not absolute.
    pub path: String,
    /// Unpacked.
    pub size: u64,
    packed: u64,
    crc: u32,
    method: u16,
    /// Where its header starts.
    offset: u64,
    /// 0 is the file itself, others are `inner`, counted from 1.
    place: usize,
    /// Its bytes start at `offset`, without a head as in a .zip.
    bare: bool,
    /// A file of its own, in a folder.
    disk: Option<PathBuf>,
}

pub struct Archive {
    file: Box<dyn Source>,
    inner: Vec<Vec<u8>>,
    entries: Vec<Entry>,
    /// The size of everything seen so far, unpacked.
    total: u64,
    /// Files that were left out, each with the reason.
    refused: Vec<String>,
}

fn bad(text: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, text)
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    bytes.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32_at(bytes, at)) | u64::from(u32_at(bytes, at + 4)) << 32
}

/// `None` for a path that points outside.
fn clean(name: &str) -> Option<String> {
    let name = name.replace('\\', "/");
    let drive = name.as_bytes().get(1..3) == Some(b":/".as_slice());
    if name.starts_with('/') || drive || name.contains('\0') {
        return None;
    }
    let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    (!parts.is_empty() && !parts.contains(&"..")).then(|| parts.join("/"))
}

fn ends_with(path: &str, endings: &[&str]) -> bool {
    let low = path.to_ascii_lowercase();
    endings.iter().any(|ending| low.ends_with(ending))
}

impl Archive {
    pub fn open(file: Box<dyn Source>) -> Result<Archive, String> {
        let mut archive = Archive {
            file,
            inner: Vec::new(),
            entries: Vec::new(),
            total: 0,
            refused: Vec::new(),
        };
        archive.open_all().map_err(|error| error.to_string())?;
        archive.strip_root();
        let mut seen = std::collections::HashSet::new();
        let refused = &mut archive.refused;
        archive.entries.retain(|entry| {
            let new = seen.insert(entry.path.clone());
            if !new {
                refused.push(format!("{}: is in the export twice", entry.path));
            }
            new
        });
        Ok(archive)
    }

    /// A folder with everything in it, or one file.
    pub fn on_disk(path: &Path) -> Result<Archive, String> {
        let mut archive = Archive {
            file: Box::new(io::Cursor::new(Vec::new())),
            inner: Vec::new(),
            entries: Vec::new(),
            total: 0,
            refused: Vec::new(),
        };
        let mut open = vec![(path.to_path_buf(), String::new())];
        while let Some((path, name)) = open.pop() {
            archive.add_path(&path, name, &mut open).map_err(|error| error.to_string())?;
        }
        archive.entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(archive)
    }

    fn add_path(&mut self, path: &Path, name: String, open: &mut Vec<(PathBuf, String)>) -> io::Result<()> {
        // A link could lead anywhere, also in circles.
        let about = fs::symlink_metadata(path)?;
        if about.is_dir() {
            let list = match fs::read_dir(path) {
                Ok(list) => list,
                Err(error) if name.is_empty() => return Err(error),
                Err(error) => {
                    self.refused.push(format!("{name}: {error}"));
                    return Ok(());
                }
            };
            for entry in list {
                let entry = entry?;
                let own = entry.file_name().to_string_lossy().into_owned();
                // Settings of the other app, such as .obsidian, and its trash.
                if !own.starts_with('.') && own != "Thumbs.db" && own != "desktop.ini" {
                    let own = if name.is_empty() { own } else { format!("{name}/{own}") };
                    open.push((entry.path(), own));
                }
            }
        } else if about.is_file() {
            let own = || path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            self.total = self.total.saturating_add(about.len());
            self.entries.push(Entry {
                path: if name.is_empty() { own() } else { name },
                size: about.len(),
                packed: 0,
                crc: 0,
                method: 0,
                offset: 0,
                place: 0,
                bare: false,
                disk: Some(path.to_path_buf()),
            });
            if self.entries.len() > MAX_ENTRIES || self.total > MAX_TOTAL {
                return Err(bad("the folder is larger than this app accepts"));
            }
        }
        Ok(())
    }

    /// Adds a file that was found inside a page. It comes after all others.
    pub fn add_bytes(&mut self, name: &str, bytes: Vec<u8>) {
        let size = bytes.len() as u64;
        self.inner.push(bytes);
        self.entries.push(Entry {
            path: name.to_string(),
            size,
            packed: size,
            crc: 0,
            method: 0,
            offset: 0,
            place: self.inner.len(),
            bare: true,
            disk: None,
        });
    }

    /// Lists what is in the .zip files with this ending as if they were folders. Word's files
    /// are such .zip files, for one.
    pub fn look_into(&mut self, ending: &str) {
        for i in 0..self.entries.len() {
            let whole = self.entries[i].clone();
            if !ends_with(&whole.path, &[ending]) {
                continue;
            }
            let from = self.entries.len();
            let result = self.open_part(&whole);
            for entry in &mut self.entries[from..] {
                entry.path = format!("{}/{}", whole.path, entry.path);
            }
            if let Err(error) = result {
                self.refused.push(format!("{}: {error}", whole.path));
            }
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn refused(&self) -> &[String] {
        &self.refused
    }

    fn open_all(&mut self) -> io::Result<()> {
        let len = self.file.seek(SeekFrom::End(0))?;
        self.list(0, 0, len)?;
        // A .zip that only holds more of them. One among pages is a file the user attached.
        for _ in 0..3 {
            let pages = self.entries.iter().any(|e| ends_with(&e.path, &[".html", ".md", ".csv"]));
            let is_part = |e: &Entry| !e.path.contains('/') && ends_with(&e.path, &[".zip"]);
            if pages || !self.entries.iter().any(is_part) {
                break;
            }
            let (parts, rest): (Vec<Entry>, Vec<Entry>) =
                std::mem::take(&mut self.entries).into_iter().partition(is_part);
            self.entries = rest;
            for part in parts {
                if let Err(error) = self.open_part(&part) {
                    self.refused.push(format!("{}: {error}", part.path));
                }
            }
        }
        Ok(())
    }

    fn open_part(&mut self, part: &Entry) -> io::Result<()> {
        if part.method == 0 && part.disk.is_none() {
            let start = self.data_start(part)?;
            return self.list(part.place, start, part.size);
        }
        if part.size > MAX_INNER {
            return Err(bad("is too large to unpack in memory; unpack it once and choose the .zip inside"));
        }
        let mut bytes = Vec::new();
        self.read_entry(part.clone())?.read_to_end(&mut bytes)?;
        let len = bytes.len() as u64;
        self.inner.push(bytes);
        self.list(self.inner.len(), 0, len)
    }

    /// Notion puts everything into a folder called `Export-…`.
    fn strip_root(&mut self) {
        for entry in &mut self.entries {
            if let Some((first, rest)) = entry.path.split_once('/')
                && first.starts_with("Export-")
                && first.len() > 30
            {
                entry.path = rest.to_string();
            }
        }
    }

    fn read_at(&mut self, place: usize, at: u64, out: &mut [u8]) -> io::Result<usize> {
        if place == 0 {
            self.file.seek(SeekFrom::Start(at))?;
            return self.file.read(out);
        }
        let bytes = &self.inner[place - 1];
        let start = usize::try_from(at).unwrap_or(usize::MAX).min(bytes.len());
        let count = out.len().min(bytes.len() - start);
        out[..count].copy_from_slice(&bytes[start..start + count]);
        Ok(count)
    }

    fn bytes_at(&mut self, place: usize, at: u64, len: usize) -> io::Result<Vec<u8>> {
        let mut out = vec![0; len];
        let mut done = 0;
        while done < len {
            match self.read_at(place, at + done as u64, &mut out[done..])? {
                0 => return Err(bad("the .zip is cut off")),
                count => done += count,
            }
        }
        Ok(out)
    }

    /// Adds the files of the .zip that lies at `start` and is `len` long.
    fn list(&mut self, place: usize, start: u64, len: u64) -> io::Result<()> {
        // The end record, and before it a comment of up to 65535 bytes.
        let tail_len = len.min(22 + 65_535);
        let tail_at = start + len - tail_len;
        let tail = self.bytes_at(place, tail_at, tail_len as usize)?;
        let end = (0..tail.len().saturating_sub(21))
            .rev()
            .find(|at| tail[*at..].starts_with(b"PK\x05\x06"))
            .ok_or_else(|| bad("this is not a .zip file, or it is not complete"))?;
        let mut count = u64::from(u16_at(&tail, end + 10));
        let mut list_len = u64::from(u32_at(&tail, end + 12));
        let mut list_at = u64::from(u32_at(&tail, end + 16));
        let large = count == 0xffff || list_len == 0xffff_ffff || list_at == 0xffff_ffff;
        if large && end >= 20 && tail[end - 20..].starts_with(b"PK\x06\x07") {
            let at = start.saturating_add(u64_at(&tail, end - 12));
            let record = self.bytes_at(place, at, 56)?;
            if !record.starts_with(b"PK\x06\x06") {
                return Err(bad("the .zip is damaged"));
            }
            count = u64_at(&record, 32);
            list_len = u64_at(&record, 40);
            list_at = u64_at(&record, 48);
        }
        if count > MAX_ENTRIES as u64 || list_len > MAX_LIST {
            return Err(bad("the .zip holds too many files"));
        }
        if list_at.checked_add(list_len).is_none_or(|end| end > len) {
            return Err(bad("the .zip is damaged"));
        }
        let list = self.bytes_at(place, start + list_at, list_len as usize)?;
        let mut at = 0;
        while at + 46 <= list.len() && list[at..].starts_with(b"PK\x01\x02") {
            let name_len = usize::from(u16_at(&list, at + 28));
            let extra_len = usize::from(u16_at(&list, at + 30));
            let next = at + 46 + name_len + extra_len + usize::from(u16_at(&list, at + 32));
            if next > list.len() {
                return Err(bad("the .zip is damaged"));
            }
            let name = &list[at + 46..at + 46 + name_len];
            let extra = &list[at + 46 + name_len..at + 46 + name_len + extra_len];
            self.add(place, start, &list[at..at + 46], name, extra)?;
            at = next;
        }
        Ok(())
    }

    fn add(
        &mut self,
        place: usize,
        start: u64,
        head: &[u8],
        name: &[u8],
        extra: &[u8],
    ) -> io::Result<()> {
        let mut packed = u64::from(u32_at(head, 20));
        let mut size = u64::from(u32_at(head, 24));
        let mut offset = u64::from(u32_at(head, 42));
        let mut better_name = None;
        let mut at = 0;
        while at + 4 <= extra.len() {
            let end = (at + 4 + usize::from(u16_at(extra, at + 2))).min(extra.len());
            let field = &extra[at + 4..end];
            match u16_at(extra, at) {
                // Large files: only the numbers that did not fit are there, in this order.
                1 => {
                    let mut from = 0;
                    for number in [&mut size, &mut packed, &mut offset] {
                        if *number == 0xffff_ffff && from + 8 <= field.len() {
                            *number = u64_at(field, from);
                            from += 8;
                        }
                    }
                }
                // The name in UTF-8.
                0x7075 if field.len() > 5 => better_name = std::str::from_utf8(&field[5..]).ok(),
                _ => {}
            }
            at = end;
        }
        // Notion writes UTF-8 without saying so.
        let name = match std::str::from_utf8(name) {
            Ok(name) => name.to_string(),
            Err(_) => better_name
                .map_or_else(|| String::from_utf8_lossy(name).into_owned(), str::to_string),
        };
        if name.ends_with(['/', '\\']) {
            return Ok(());
        }
        let Some(path) = clean(&name) else {
            self.refused.push(format!("{name}: its path points outside the export"));
            return Ok(());
        };
        let last = path.rsplit('/').next().unwrap_or_default();
        if path.starts_with("__MACOSX/") || last == ".DS_Store" || last == "Thumbs.db" {
            return Ok(());
        }
        let method = u16_at(head, 10);
        if u16_at(head, 8) & 1 != 0 {
            self.refused.push(format!("{path}: has a password"));
            return Ok(());
        }
        if method != 0 && method != 8 {
            self.refused.push(format!("{path}: is packed in a way I cannot read"));
            return Ok(());
        }
        let entry = Entry {
            path,
            size,
            packed,
            crc: u32_at(head, 16),
            method,
            offset: start.saturating_add(offset),
            place,
            bare: false,
            disk: None,
        };
        self.total = self.total.saturating_add(entry.size);
        self.entries.push(entry);
        if self.entries.len() > MAX_ENTRIES || self.total > MAX_TOTAL {
            return Err(bad("the export is larger than this app accepts"));
        }
        Ok(())
    }

    fn data_start(&mut self, entry: &Entry) -> io::Result<u64> {
        let head = self.bytes_at(entry.place, entry.offset, 30)?;
        if !head.starts_with(b"PK\x03\x04") {
            return Err(bad("the .zip is damaged"));
        }
        let skip = 30 + u64::from(u16_at(&head, 26)) + u64::from(u16_at(&head, 28));
        Ok(entry.offset + skip)
    }

    /// The unpacked bytes of a file. Reading fails at the end if they are damaged.
    pub fn read(&mut self, entry: usize) -> io::Result<EntryReader<'_>> {
        let entry = self.entries.get(entry).cloned().ok_or_else(|| bad("no such file"))?;
        self.read_entry(entry)
    }

    fn read_entry(&mut self, entry: Entry) -> io::Result<EntryReader<'_>> {
        if let Some(path) = &entry.disk {
            let file = File::open(path)?;
            let left = file.metadata()?.len();
            return Ok(EntryReader { body: Body::Disk(file), crc: Crc::new(), wanted: None, left });
        }
        let at = if entry.bare { entry.offset } else { self.data_start(&entry)? };
        let part = Part { archive: self, place: entry.place, at, left: entry.packed };
        let body = if entry.method == 0 {
            Body::Stored(part)
        } else {
            Body::Packed(DeflateDecoder::new(part))
        };
        Ok(EntryReader { body, crc: Crc::new(), wanted: (!entry.bare).then_some(entry.crc), left: entry.size })
    }

    /// A page or a table as text.
    pub fn text(&mut self, entry: usize, most: u64) -> io::Result<String> {
        if self.entries.get(entry).is_some_and(|e| e.size > most) {
            return Err(bad("is too large"));
        }
        let mut bytes = Vec::new();
        self.read(entry)?.read_to_end(&mut bytes)?;
        let text = String::from_utf8(bytes)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned());
        Ok(text.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
    }
}

/// A stretch of the .zip.
struct Part<'a> {
    archive: &'a mut Archive,
    place: usize,
    at: u64,
    left: u64,
}

impl Read for Part<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let most = out.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        if most == 0 {
            return Ok(0);
        }
        let count = self.archive.read_at(self.place, self.at, &mut out[..most])?;
        self.at += count as u64;
        self.left -= count as u64;
        Ok(count)
    }
}

enum Body<'a> {
    Stored(Part<'a>),
    Packed(DeflateDecoder<Part<'a>>),
    Disk(File),
}

/// Never gives more bytes than the list of files promised.
pub struct EntryReader<'a> {
    body: Body<'a>,
    crc: Crc,
    wanted: Option<u32>,
    left: u64,
}

impl Read for EntryReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            let good = self.wanted.is_none_or(|wanted| wanted == self.crc.sum());
            return if good { Ok(0) } else { Err(bad("is damaged")) };
        }
        let most = out.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let count = match &mut self.body {
            Body::Stored(part) => part.read(&mut out[..most])?,
            Body::Packed(part) => part.read(&mut out[..most])?,
            Body::Disk(file) => file.read(&mut out[..most])?,
        };
        if count == 0 {
            return Err(bad("is damaged"));
        }
        self.crc.update(&out[..count]);
        self.left -= count as u64;
        Ok(count)
    }
}
