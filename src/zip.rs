//! Just enough of a zip reader for an Office package: the central
//! directory from the tail, then single entries by name (stored or
//! deflated), read through a `Source` that answers byte ranges — so a deck
//! larger than one host read is read in pieces and its media are never
//! inflated. `Writer` makes a package back: parts copied as their stored
//! bytes (no inflate, no deflate) beside new ones deflated here; no zip64.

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
    /// The CRC-32 the directory gives: with the size, the part's stamp.
    pub crc: u32,
}

pub struct Zip {
    pub entries: Vec<Entry>,
    /// Lowercased name → index: part names compare without case (OPC).
    index: std::collections::HashMap<String, usize>,
    /// Each part read is held to the directory's size and CRC-32: set for a
    /// file read by range while others may write it (`Ranged`), so a part
    /// of a newer version is never taken for one of the version listed.
    pub verify: bool,
}

/// What a part that does not match its directory entry says (with
/// `verify`): the file changed while it was read, or it is damaged.
pub const MISMATCH: &str =
    "does not match the package's directory (the file changed while it was read, or it is damaged)";

/// What a local header's extra field takes, as most zips write it.
const LOCAL_EXTRA_GUESS: u64 = 64;
/// What one host read returns at most.
pub const HOST_READ_MAX: usize = 8 << 20;

/// A file read by range through `read(offset, cap)` (the host's ranged
/// read of a workspace file): never held whole, only what is asked for.
pub struct Ranged<'a> {
    pub len: u64,
    read: Box<dyn Fn(u64, u32) -> Result<Vec<u8>, String> + 'a>,
    /// Host reads made.
    pub calls: std::cell::Cell<usize>,
}

impl<'a> Ranged<'a> {
    pub fn new(
        len: u64,
        read: Box<dyn Fn(u64, u32) -> Result<Vec<u8>, String> + 'a>,
    ) -> Ranged<'a> {
        Ranged {
            len,
            read,
            calls: Default::default(),
        }
    }

    fn fetch(&self, offset: u64, len: usize) -> Result<Vec<u8>, String> {
        let mut out: Vec<u8> = Vec::new();
        while out.len() < len {
            let want = (len - out.len()).min(HOST_READ_MAX) as u32;
            self.calls.set(self.calls.get() + 1);
            let got = (self.read)(offset + out.len() as u64, want)?;
            if got.is_empty() {
                break;
            }
            if out.is_empty() && got.len() >= len {
                return Ok(got);
            }
            out.reserve_exact(got.len());
            out.extend_from_slice(&got);
        }
        Ok(out)
    }
}

impl Source for Ranged<'_> {
    fn len(&self) -> u64 {
        self.len
    }
    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>, String> {
        let end = offset.saturating_add(len as u64).min(self.len);
        self.fetch(offset, end.saturating_sub(offset) as usize)
    }
}

/// An XML part larger than this is not an XML part an agent wrote.
/// (A part is read whole and inflated, stored and inflated at once: 12 MiB
/// of each, the most XML an edit loads in all, in a component of 64.)
pub const PART_MAX: u64 = 12 << 20;
/// A package's directory, at most: 20,000 entries of usual names take
/// about 2 MiB.
pub const DIRECTORY_MAX: u64 = 4 << 20;
const ENTRIES_MAX: usize = 20_000;

fn u16le(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn u32le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

impl Entry {
    /// Its bytes as stored.
    pub fn compressed_len(&self) -> u64 {
        self.compressed
    }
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
        // A directory is read whole: never more than its entries can need
        // (a record and three names of at most 65,535 bytes each) or than
        // `DIRECTORY_MAX`, whatever the end record says.
        if count > ENTRIES_MAX
            || cd_off + cd_size > len
            || cd_size > count as u64 * (46 + 3 * 65_535)
            || cd_size > DIRECTORY_MAX
        {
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
            let crc = u32le(&cd, at + 16);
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
                crc,
            });
            at = name_end + extra_len + comment_len;
        }
        let mut index = std::collections::HashMap::with_capacity(entries.len());
        for (i, e) in entries.iter().enumerate() {
            index.entry(e.name.to_lowercase()).or_insert(i);
        }
        Ok(Zip {
            entries,
            index,
            verify: false,
        })
    }

    pub fn has(&self, name: &str) -> bool {
        self.entry(name).is_some()
    }

    /// The part by name: exact first, then ignoring case.
    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.index
            .get(&name.to_lowercase())
            .map(|i| &self.entries[*i])
            .filter(|e| e.name == name)
            .or_else(|| self.entries.iter().find(|e| e.name == name))
            .or_else(|| {
                self.index
                    .get(&name.to_lowercase())
                    .map(|i| &self.entries[*i])
            })
    }

    /// A part's stored bytes as the package keeps them (compressed or not),
    /// with what a copy needs: method, CRC, size. At most `max` bytes.
    pub fn raw(&self, src: &dyn Source, name: &str, max: u64) -> Result<Raw, String> {
        let e = self
            .entry(name)
            .ok_or_else(|| format!("the package has no {name}"))?;
        if e.compressed > max {
            return Err(format!("{name} is over {} MiB", max >> 20));
        }
        let data = self.stored(src, e)?;
        Ok(Raw {
            method: e.method,
            crc: e.crc,
            size: e.size,
            data,
        })
    }

    /// The entry's stored bytes. Its local header and data come in one read
    /// when the header's name and extra field are as long as is usual (a
    /// file read by range costs one host call a part, never two).
    fn stored(&self, src: &dyn Source, e: &Entry) -> Result<Vec<u8>, String> {
        let name = &e.name;
        let guess = 30 + e.name.len() as u64 + LOCAL_EXTRA_GUESS;
        let want = (guess + e.compressed).min(src.len().saturating_sub(e.local));
        let mut got = src.read(e.local, want as usize)?;
        if got.len() < 30 || got[..4] != [0x50, 0x4b, 0x03, 0x04] {
            return Err(format!("{name}: damaged local header"));
        }
        let skip = 30 + u16le(&got, 26) as u64 + u16le(&got, 28) as u64;
        if skip + e.compressed <= got.len() as u64 {
            got.truncate((skip + e.compressed) as usize);
            got.drain(..skip as usize);
            return Ok(got);
        }
        drop(got);
        let raw = src.read(e.local + skip, e.compressed as usize)?;
        if raw.len() as u64 != e.compressed {
            return Err(format!("{name}: cut short"));
        }
        Ok(raw)
    }

    /// One part's bytes, inflated; at most `PART_MAX`.
    pub fn read(&self, src: &dyn Source, name: &str) -> Result<Vec<u8>, String> {
        let e = self
            .entry(name)
            .ok_or_else(|| format!("the package has no {name}"))?;
        if e.size > PART_MAX || e.compressed > PART_MAX {
            return Err(format!("{name} is over {} MiB", PART_MAX >> 20));
        }
        let raw = self.stored(src, e);
        if self.verify && raw.is_err() {
            return Err(format!("{name} {MISMATCH}"));
        }
        let raw = raw?;
        let out = match e.method {
            0 => Ok(raw),
            8 => {
                let out =
                    miniz_oxide::inflate::decompress_to_vec_with_limit(&raw, e.size as usize + 1);
                drop(raw);
                match out {
                    Err(_) if self.verify => return Err(format!("{name} {MISMATCH}")),
                    o => o.map_err(|err| format!("{name}: can't inflate ({err:?})")),
                }
            }
            m => Err(format!("{name}: compression method {m} is not supported")),
        }?;
        if self.verify && (out.len() as u64 != e.size || crc32(&out) != e.crc) {
            return Err(format!("{name} {MISMATCH}"));
        }
        Ok(out)
    }

    pub fn read_text(&self, src: &dyn Source, name: &str) -> Result<String, String> {
        let bytes = self.read(src, name)?;
        String::from_utf8(bytes).map_err(|_| format!("{name} is not UTF-8 text"))
    }
}

/// A part's bytes as stored, for a copy that never inflates them.
pub struct Raw {
    pub method: u16,
    pub crc: u32,
    pub size: u64,
    pub data: Vec<u8>,
}

/// CRC-32 (IEEE), as zip keeps it.
pub fn crc32(bytes: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, v) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *v = c;
        }
        t
    });
    let mut c = !0u32;
    for b in bytes {
        c = table[((c ^ u32::from(*b)) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

/// A zip package written in memory: no zip64, so at most 65,535 entries
/// and 4 GiB (callers stop far below, at what one output write takes).
#[derive(Default)]
pub struct Writer {
    out: Vec<u8>,
    cd: Vec<u8>,
    count: usize,
    /// Names so far, lowercased: a package never holds one twice.
    names: std::collections::HashSet<String>,
}

impl Writer {
    pub fn new() -> Writer {
        Writer::default()
    }

    /// What the package would take if finished now: entries, their
    /// directory records and the end record.
    pub fn len(&self) -> usize {
        self.out.len() + self.cd.len() + 22
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// A part copied as stored elsewhere: its bytes, method, CRC and size
    /// as they were.
    pub fn raw(&mut self, name: &str, raw: &Raw) -> Result<(), String> {
        self.entry(name, raw.method, raw.crc, raw.size, &raw.data)
    }

    /// A new part, deflated here.
    pub fn deflated(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let packed = miniz_oxide::deflate::compress_to_vec(bytes, 6);
        self.entry(name, 8, crc32(bytes), bytes.len() as u64, &packed)
    }

    /// A new part, deflated fast (frames: large, written once, read once).
    pub fn deflated_fast(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let packed = miniz_oxide::deflate::compress_to_vec(bytes, 1);
        self.entry(name, 8, crc32(bytes), bytes.len() as u64, &packed)
    }

    /// A new part, stored as is.
    pub fn stored(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.entry(name, 0, crc32(bytes), bytes.len() as u64, bytes)
    }

    fn entry(
        &mut self,
        name: &str,
        method: u16,
        crc: u32,
        size: u64,
        data: &[u8],
    ) -> Result<(), String> {
        if !self.names.insert(name.to_lowercase()) {
            return Err(format!("{name} is in the package twice"));
        }
        let offset = self.out.len() as u64;
        if self.count >= 0xffff
            || size >= 0xffff_ffff
            || data.len() as u64 >= 0xffff_ffff
            || offset + data.len() as u64 + 30 + name.len() as u64 >= 0xffff_ffff
            || name.len() > 0xffff
        {
            return Err("the package would need zip64".into());
        }
        // Bit 11: the name is UTF-8. Time 00:00, date 1980-01-01.
        let common = |h: &mut Vec<u8>| {
            h.extend(20u16.to_le_bytes());
            h.extend(0x0800u16.to_le_bytes());
            h.extend(method.to_le_bytes());
            h.extend(0u16.to_le_bytes());
            h.extend(0x21u16.to_le_bytes());
            h.extend(crc.to_le_bytes());
            h.extend((data.len() as u32).to_le_bytes());
            h.extend((size as u32).to_le_bytes());
            h.extend((name.len() as u16).to_le_bytes());
            h.extend(0u16.to_le_bytes());
        };
        self.out.extend(0x0403_4b50u32.to_le_bytes());
        common(&mut self.out);
        self.out.extend(name.as_bytes());
        self.out.extend(data);
        self.cd.extend(0x0201_4b50u32.to_le_bytes());
        self.cd.extend(20u16.to_le_bytes());
        common(&mut self.cd);
        self.cd.extend([0u8; 8]); // comment, disk, internal, external (lo)
        self.cd.extend(0u16.to_le_bytes()); // external (hi)
        self.cd.extend((offset as u32).to_le_bytes());
        self.cd.extend(name.as_bytes());
        self.count += 1;
        Ok(())
    }

    pub fn finish(mut self) -> Vec<u8> {
        let cd_off = self.out.len() as u32;
        let cd_len = self.cd.len() as u32;
        self.out.extend(&self.cd);
        self.out.extend(0x0605_4b50u32.to_le_bytes());
        self.out.extend([0u8; 4]);
        self.out.extend((self.count as u16).to_le_bytes());
        self.out.extend((self.count as u16).to_le_bytes());
        self.out.extend(cd_len.to_le_bytes());
        self.out.extend(cd_off.to_le_bytes());
        self.out.extend(0u16.to_le_bytes());
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn written_parts_read_back_stored_deflated_and_copied() {
        let text = "<a>".repeat(500);
        let mut w = Writer::new();
        w.stored("s.txt", b"plain bytes").unwrap();
        w.deflated("d.xml", text.as_bytes()).unwrap();
        let first = w.finish();
        let z = Zip::open(&first).unwrap();
        assert_eq!(z.read(&first, "s.txt").unwrap(), b"plain bytes");
        assert_eq!(z.read_text(&first, "d.xml").unwrap(), text);
        let d = z.entry("d.xml").unwrap();
        assert_eq!((d.method, d.crc), (8, crc32(text.as_bytes())));
        assert!(d.compressed < d.size);
        // Copied raw into a second package: the same stored bytes, still readable.
        let mut w = Writer::new();
        for name in ["d.xml", "s.txt"] {
            let raw = z.raw(&first, name, 1 << 20).unwrap();
            w.raw(name, &raw).unwrap();
        }
        let second = w.finish();
        let z2 = Zip::open(&second).unwrap();
        assert_eq!(z2.read_text(&second, "d.xml").unwrap(), text);
        assert_eq!(z2.read(&second, "s.txt").unwrap(), b"plain bytes");
        assert_eq!(
            z.raw(&first, "d.xml", 1 << 20).unwrap().data,
            z2.raw(&second, "d.xml", 1 << 20).unwrap().data
        );
        assert!(z.raw(&first, "d.xml", 4).is_err());
    }

    #[test]
    fn names_are_unique_and_found_without_case() {
        let mut w = Writer::new();
        w.stored("ppt/A.xml", b"a").unwrap();
        assert!(w.stored("ppt/a.XML", b"b").is_err());
        let p = w.finish();
        let z = Zip::open(&p).unwrap();
        assert_eq!(z.read(&p, "PPT/a.xml").unwrap(), b"a");
        assert_eq!(z.entry("ppt/A.xml").unwrap().name, "ppt/A.xml");
        assert!(z.entry("ppt/b.xml").is_none());
    }
}

#[cfg(test)]
mod bound_tests {
    use super::*;

    /// An end record that claims a directory as large as the file is
    /// refused before the directory is read.
    #[test]
    fn a_directory_larger_than_its_entries_need_is_refused_unread() {
        let mut w = Writer::new();
        w.stored("a.xml", b"<a/>").unwrap();
        let mut z = w.finish();
        let len = z.len();
        // Pad the file and point the directory at all of it.
        let mut big = vec![0u8; 6 << 20];
        big.extend_from_slice(&z[..len - 22]);
        let mut tail = z.split_off(len - 22);
        let total = (big.len() + 22) as u32;
        tail[12..16].copy_from_slice(&(total - 22).to_le_bytes());
        tail[16..20].copy_from_slice(&0u32.to_le_bytes());
        big.extend_from_slice(&tail);
        let reads = std::cell::Cell::new(0usize);
        struct Counted<'a>(&'a [u8], &'a std::cell::Cell<usize>);
        impl Source for Counted<'_> {
            fn len(&self) -> u64 {
                self.0.len() as u64
            }
            fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>, String> {
                self.1.set(self.1.get().max(len));
                Source::read(self.0, offset, len)
            }
        }
        let e = Zip::open(&Counted(&big, &reads)).err().unwrap();
        assert_eq!(e, "the package's directory is damaged");
        assert!(reads.get() <= 65_557, "{}", reads.get());
    }
}
