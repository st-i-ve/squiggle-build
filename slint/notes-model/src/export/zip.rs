//! Writes a .zip.

use std::io::{self, Read, Seek, SeekFrom, Write};

use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};

struct Entry {
    name: String,
    crc: u32,
    packed: u32,
    size: u32,
    at: u32,
}

pub struct Writer<W: Write + Seek> {
    out: W,
    entries: Vec<Entry>,
}

/// 2026-01-01, because a wrong time is worse than a round one.
const DATE: u16 = (2026 - 1980) << 9 | 1 << 5 | 1;

fn small(number: u64) -> io::Result<u32> {
    let too_large = || io::Error::other("this would be larger than 4 GB, which a .zip cannot hold");
    u32::try_from(number).ok().filter(|n| *n < u32::MAX).ok_or_else(too_large)
}

impl<W: Write + Seek> Writer<W> {
    pub fn new(out: W) -> Self {
        Writer { out, entries: Vec::new() }
    }

    fn head(entry: &Entry) -> Vec<u8> {
        let mut head = Vec::new();
        // Version 2.0, names in UTF-8, packed.
        for number in [20u16, 0x800, 8, 0, DATE] {
            head.extend(number.to_le_bytes());
        }
        for number in [entry.crc, entry.packed, entry.size] {
            head.extend(number.to_le_bytes());
        }
        head.extend((entry.name.len() as u16).to_le_bytes());
        head.extend([0; 2]);
        head
    }

    pub fn add(&mut self, name: &str, source: &mut dyn Read) -> io::Result<()> {
        let at = small(self.out.stream_position()?)?;
        let mut entry = Entry { name: name.into(), crc: 0, packed: 0, size: 0, at };
        let start = |entry: &Entry| [b"PK\x03\x04".as_slice(), &Self::head(entry), name.as_bytes()].concat();
        self.out.write_all(&start(&entry))?;
        let from = self.out.stream_position()?;
        let mut crc = Crc::new();
        let mut size = 0;
        let mut pack = DeflateEncoder::new(&mut self.out, Compression::fast());
        let mut part = vec![0; 1 << 16];
        loop {
            let count = source.read(&mut part)?;
            if count == 0 {
                break;
            }
            crc.update(&part[..count]);
            size += count as u64;
            pack.write_all(&part[..count])?;
        }
        pack.finish()?;
        let end = self.out.stream_position()?;
        entry.crc = crc.sum();
        entry.size = small(size)?;
        entry.packed = small(end - from)?;
        // The sizes are only known now.
        self.out.seek(SeekFrom::Start(u64::from(at)))?;
        self.out.write_all(&start(&entry))?;
        self.out.seek(SeekFrom::Start(end))?;
        self.entries.push(entry);
        if self.entries.len() >= usize::from(u16::MAX) {
            return Err(io::Error::other("a .zip cannot hold more than 65534 files"));
        }
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<()> {
        let at = small(self.out.stream_position()?)?;
        for entry in &self.entries {
            let mut line = b"PK\x01\x02\x14\0".to_vec();
            line.extend(Self::head(entry));
            line.extend([0; 10]);
            line.extend(entry.at.to_le_bytes());
            line.extend(entry.name.as_bytes());
            self.out.write_all(&line)?;
        }
        let len = small(self.out.stream_position()? - u64::from(at))?;
        let count = (self.entries.len() as u16).to_le_bytes();
        let mut end = b"PK\x05\x06\0\0\0\0".to_vec();
        end.extend(count);
        end.extend(count);
        end.extend(len.to_le_bytes());
        end.extend(at.to_le_bytes());
        end.extend([0; 2]);
        self.out.write_all(&end)?;
        self.out.flush()
    }
}
