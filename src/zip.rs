//! Just enough of a zip reader for an Office package: the central
//! directory from the tail, then single entries by name (stored or
//! deflated), read through a `Source` that answers byte ranges — so a deck
//! larger than one host read is read in pieces and its media are never
//! inflated.

/// Byte ranges of the package.
#[allow(clippy::len_without_is_empty)]
pub trait Source {
    fn len(&self) -> u64;
    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>, String>;
}

impl Source for [u8] {
    fn len(&self) -> u64 {
        <[u8]>::len(self) as u64
    }
    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>, String> {
        let start = usize::try_from(offset).map_err(|_| "offset past the end")?;
        let end = start.saturating_add(len).min(<[u8]>::len(self));
        self.get(start..end)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| "read past the end of the package".to_string())
    }
}

impl Source for Vec<u8> {
    fn len(&self) -> u64 {
        self.as_slice().len() as u64
    }
    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>, String> {
        Source::read(self.as_slice(), offset, len)
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    method: u16,
    compressed: u64,
    pub size: u64,
    local: u64,
}

pub struct Zip {
    pub entries: Vec<Entry>,
}

/// An XML part larger than this is not an XML part an agent wrote.
pub const PART_MAX: u64 = 32 << 20;
const ENTRIES_MAX: usize = 20_000;

fn u16le(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn u32le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

impl Zip {
    pub fn open(src: &dyn Source) -> Result<Zip, String> {
        let len = src.len();
        if len < 22 {
            return Err("not a zip package (too short)".into());
        }
        // The end record sits in the last 64 KiB + 22 bytes (its comment).
        let tail_len = len.min(65_557);
        let tail = src.read(len - tail_len, tail_len as usize)?;
        let eocd = (0..=tail.len() - 22)
            .rev()
            .find(|&i| tail[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
            .ok_or("not a zip package (no end record)")?;
        let count = u16le(&tail, eocd + 10) as usize;
        let cd_size = u32le(&tail, eocd + 12) as u64;
        let cd_off = u32le(&tail, eocd + 16) as u64;
        if count == 0xffff || cd_off == 0xffff_ffff {
            return Err("a zip64 package (over 4 GiB or 65,535 parts) is not supported".into());
        }
        if count > ENTRIES_MAX || cd_off + cd_size > len {
            return Err("the package's directory is damaged".into());
        }
        let cd = src.read(cd_off, cd_size as usize)?;
        let mut entries = Vec::with_capacity(count);
        let mut at = 0usize;
        for _ in 0..count {
            if at + 46 > cd.len() || cd[at..at + 4] != [0x50, 0x4b, 0x01, 0x02] {
                return Err("the package's directory is damaged".into());
            }
            let flags = u16le(&cd, at + 8);
            let method = u16le(&cd, at + 10);
            let compressed = u32le(&cd, at + 20) as u64;
            let size = u32le(&cd, at + 24) as u64;
            let name_len = u16le(&cd, at + 28) as usize;
            let extra_len = u16le(&cd, at + 30) as usize;
            let comment_len = u16le(&cd, at + 32) as usize;
            let local = u32le(&cd, at + 42) as u64;
            let name_end = at + 46 + name_len;
            if name_end > cd.len() {
                return Err("the package's directory is damaged".into());
            }
            if flags & 1 != 0 {
                return Err("an encrypted package can't be read".into());
            }
            let name = String::from_utf8_lossy(&cd[at + 46..name_end]).into_owned();
            entries.push(Entry {
                name,
                method,
                compressed,
                size,
                local,
            });
            at = name_end + extra_len + comment_len;
        }
        Ok(Zip { entries })
    }

    pub fn has(&self, name: &str) -> bool {
        self.entries.iter().any(|e| e.name == name)
    }

    /// One part's bytes, inflated; at most `PART_MAX`.
    pub fn read(&self, src: &dyn Source, name: &str) -> Result<Vec<u8>, String> {
        let e = self
            .entries
            .iter()
            .find(|e| e.name == name)
            .ok_or_else(|| format!("the package has no {name}"))?;
        if e.size > PART_MAX || e.compressed > PART_MAX {
            return Err(format!("{name} is over {} MiB", PART_MAX >> 20));
        }
        let head = src.read(e.local, 30)?;
        if head.len() < 30 || head[..4] != [0x50, 0x4b, 0x03, 0x04] {
            return Err(format!("{name}: damaged local header"));
        }
        let data_at = e.local + 30 + u16le(&head, 26) as u64 + u16le(&head, 28) as u64;
        let raw = src.read(data_at, e.compressed as usize)?;
        match e.method {
            0 => Ok(raw),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(&raw, e.size as usize + 1)
                .map_err(|err| format!("{name}: can't inflate ({err:?})")),
            m => Err(format!("{name}: compression method {m} is not supported")),
        }
    }

    pub fn read_text(&self, src: &dyn Source, name: &str) -> Result<String, String> {
        let bytes = self.read(src, name)?;
        String::from_utf8(bytes).map_err(|_| format!("{name} is not UTF-8 text"))
    }
}
