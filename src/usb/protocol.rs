use super::{Error, Result};
use crc32fast::{Hasher, hash};

pub const HELLO: &str = "BT17A.1/7";
pub const BLOCK: usize = 64 * 1024;
pub const GROUP: usize = 4 * BLOCK;

pub fn request(op: &[u8; 4], offset: usize, length: usize) -> [u8; 16] {
    let mut bytes = [0; 16];
    bytes[..4].copy_from_slice(op);
    bytes[4..8].copy_from_slice(&(offset as u32).to_le_bytes());
    bytes[8..12].copy_from_slice(&(length as u32).to_le_bytes());
    bytes
}

#[derive(Debug)]
pub struct Storage {
    pub peak_us: u32,
    pub sync_us: u32,
    pub prefetched: u32,
    pub total_us: u32,
}

pub struct Group<'a> {
    pub offset: usize,
    pub full: usize,
    data: &'a [u8],
    table: [u8; 16],
}

impl<'a> Group<'a> {
    pub fn new(offset: usize, data: &'a [u8]) -> Self {
        let mut table = [0; 16];
        for (slot, block) in table.chunks_exact_mut(4).zip(data.chunks(BLOCK)) {
            slot.copy_from_slice(&hash(block).to_le_bytes());
        }
        Self {
            offset,
            data,
            table,
            full: (1 << data.len().div_ceil(BLOCK)) - 1,
        }
    }

    pub fn encode(&self, mask: usize) -> Vec<u8> {
        let mut header = request(b"PUT4", self.offset, mask);
        let mut crc = Hasher::new();
        crc.update(&header[..12]);
        crc.update(&self.table);
        header[12..].copy_from_slice(&crc.finalize().to_le_bytes());
        let mut frame = Vec::with_capacity(32 + self.data.len());
        frame.extend(header);
        frame.extend(self.table);
        for (i, block) in self.data.chunks(BLOCK).enumerate() {
            if mask & (1 << i) != 0 {
                frame.extend_from_slice(block);
            }
        }
        frame
    }

    pub fn confirm(&self, line: &str, size: usize, mask: &mut usize) -> Result<Option<Storage>> {
        let end = self.offset + self.data.len();
        let crc = hash(&self.table);
        if line.starts_with("NAK ") {
            let fields: Vec<_> = line.split(' ').collect();
            if let ["NAK", offset, bits, reason @ ("CRC" | "SHORT")] = fields.as_slice()
                && *offset == self.offset.to_string()
                && let Some(mask_value @ 1..=15) = decimal(bits)
                && *bits == mask_value.to_string()
            {
                let bits = mask_value as usize;
                *mask = if bits & !self.full == 0 {
                    bits
                } else {
                    self.full
                };
                return Err(Error::Invalid(if *reason == "CRC" {
                    "CRC"
                } else {
                    "SHORT"
                }));
            }
            return Err(Error::Invalid("NAK HEADER"));
        }
        if end < size {
            return if line == format!("ACK {end} {crc:08X}") {
                Ok(None)
            } else {
                Err(Error::Invalid("ACK"))
            };
        }
        if let Some(stats) = line.strip_prefix(&format!("STORED {size} {crc:08X} ")) {
            let mut fields = stats.split(' ');
            let mut next = || {
                fields
                    .next()
                    .and_then(decimal)
                    .ok_or(Error::Invalid("STORED"))
            };
            let storage = Storage {
                peak_us: next()?,
                sync_us: next()?,
                prefetched: next()?,
                total_us: next()?,
            };
            if fields.next().is_none() {
                return Ok(Some(storage));
            }
        }
        Err(Error::Invalid("STORED"))
    }
}

pub fn decimal(s: &str) -> Option<u32> {
    s.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| s.parse().ok())
        .flatten()
}

pub fn done(line: &str) -> Result<u32> {
    line.strip_prefix("DONE ")
        .filter(|s| {
            s.len() == 8
                && s.bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())
        })
        .and_then(|s| u32::from_str_radix(s, 16).ok())
        .ok_or(Error::Invalid("DONE"))
}
