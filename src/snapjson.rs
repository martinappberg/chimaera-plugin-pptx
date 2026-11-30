//! A snapshot's stored form (`snapshot::Snapshot::to_bytes`) read back in
//! one pass, straight into the snapshot: no JSON value tree, which took
//! seven times the file. It reads exactly what `Snapshot::from_value` reads
//! through serde_json (the tests hold it to that on every stored form and
//! on odd ones): what JSON serde_json refuses, it refuses; a field of the
//! wrong type reads as `Value`'s accessors read it (a default, or nothing).

use crate::snapshot::{Now, ShapeSnap, SlideSnap, Snapshot, PARA_HASHES_MAX};

/// serde_json's default limit on nesting: 127 levels read, 128 refused.
const DEPTH_MAX: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Num {
    U(u64),
    I(i64),
    F,
}

impl Num {
    fn as_u64(self) -> Option<u64> {
        match self {
            Num::U(u) => Some(u),
            Num::I(i) => u64::try_from(i).ok(),
            Num::F => None,
        }
    }
    fn as_i64(self) -> Option<i64> {
        match self {
            Num::U(u) => i64::try_from(u).ok(),
            Num::I(i) => Some(i),
            Num::F => None,
        }
    }
}

/// One JSON value, as much as the reader keeps of it.
#[derive(Debug, Clone, PartialEq)]
enum Scalar {
    Null,
    Bool(bool),
    Num(Num),
    Str(String),
    /// An array or object, read and let go.
    Other,
}

impl Scalar {
    fn str(self) -> Option<String> {
        match self {
            Scalar::Str(s) => Some(s),
            _ => None,
        }
    }
    fn u64(&self) -> Option<u64> {
        match self {
            Scalar::Num(n) => n.as_u64(),
            _ => None,
        }
    }
    fn i64(&self) -> Option<i64> {
        match self {
            Scalar::Num(n) => n.as_i64(),
            _ => None,
        }
    }
    fn bool(&self) -> Option<bool> {
        match self {
            Scalar::Bool(b) => Some(*b),
            _ => None,
        }
    }
    /// A hash kept as its digits.
    fn hash(&self) -> Option<u64> {
        match self {
            Scalar::Str(s) => s.parse().ok(),
            _ => None,
        }
    }
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
    depth: usize,
}

type R<T> = Result<T, ()>;

impl<'a> P<'a> {
    fn ws(&mut self) {
        while let Some(c) = self.b.get(self.i) {
            if matches!(c, b' ' | b'\n' | b'\r' | b'\t') {
                self.i += 1;
            } else {
                break;
            }
        }
    }
    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.b.get(self.i).copied()
    }
    fn eat(&mut self, c: u8) -> R<()> {
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(())
        }
    }
    fn lit(&mut self, word: &[u8]) -> R<()> {
        if self.b[self.i..].starts_with(word) {
            self.i += word.len();
            Ok(())
        } else {
            Err(())
        }
    }

    fn hex4(&mut self) -> R<u32> {
        let h = self.b.get(self.i..self.i + 4).ok_or(())?;
        let s = std::str::from_utf8(h).map_err(|_| ())?;
        if !s.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(());
        }
        self.i += 4;
        u32::from_str_radix(s, 16).map_err(|_| ())
    }

    fn string(&mut self) -> R<String> {
        self.eat(b'"')?;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let start = self.i;
            while let Some(&c) = self.b.get(self.i) {
                if c == b'"' || c == b'\\' || c < 0x20 {
                    break;
                }
                self.i += 1;
            }
            out.extend_from_slice(&self.b[start..self.i]);
            match self.b.get(self.i).copied() {
                Some(b'"') => {
                    self.i += 1;
                    return String::from_utf8(out).map_err(|_| ());
                }
                Some(b'\\') => {
                    self.i += 1;
                    let e = *self.b.get(self.i).ok_or(())?;
                    self.i += 1;
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            let cp = if (0xD800..0xDC00).contains(&hi) {
                                if self.b.get(self.i..self.i + 2) != Some(b"\\u") {
                                    return Err(());
                                }
                                self.i += 2;
                                let lo = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&lo) {
                                    return Err(());
                                }
                                0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                            } else if (0xDC00..0xE000).contains(&hi) {
                                return Err(());
                            } else {
                                hi
                            };
                            char::from_u32(cp).ok_or(())?
                        }
                        _ => return Err(()),
                    };
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                _ => return Err(()),
            }
        }
    }

    fn number(&mut self) -> R<Num> {
        let start = self.i;
        let digits = |p: &mut P| {
            let s = p.i;
            while p.b.get(p.i).is_some_and(u8::is_ascii_digit) {
                p.i += 1;
            }
            p.i - s
        };
        let neg = self.b.get(self.i) == Some(&b'-');
        if neg {
            self.i += 1;
        }
        let int_start = self.i;
        let n = digits(self);
        if n == 0 || (n > 1 && self.b[int_start] == b'0') {
            return Err(());
        }
        let mut float = false;
        if self.b.get(self.i) == Some(&b'.') {
            self.i += 1;
            if digits(self) == 0 {
                return Err(());
            }
            float = true;
        }
        if matches!(self.b.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.b.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if digits(self) == 0 {
                return Err(());
            }
            float = true;
        }
        if float {
            return Ok(Num::F);
        }
        let text = std::str::from_utf8(&self.b[start..self.i]).map_err(|_| ())?;
        Ok(if neg {
            // serde_json reads "-0" as the float -0.0.
            text.parse::<i64>()
                .ok()
                .filter(|n| *n != 0)
                .map_or(Num::F, Num::I)
        } else {
            text.parse::<u64>().map(Num::U).unwrap_or(Num::F)
        })
    }

    /// Any value: kept when it is a scalar, else read through.
    fn value(&mut self) -> R<Scalar> {
        match self.peek().ok_or(())? {
            b'"' => self.string().map(Scalar::Str),
            b't' => self.lit(b"true").map(|_| Scalar::Bool(true)),
            b'f' => self.lit(b"false").map(|_| Scalar::Bool(false)),
            b'n' => self.lit(b"null").map(|_| Scalar::Null),
            b'[' => {
                self.array(&mut |p, _| p.value().map(|_| ()))?;
                Ok(Scalar::Other)
            }
            b'{' => {
                self.object(&mut |p, _| p.value().map(|_| ()))?;
                Ok(Scalar::Other)
            }
            b'-' | b'0'..=b'9' => self.number().map(Scalar::Num),
            _ => Err(()),
        }
    }

    fn nest(&mut self) -> R<()> {
        self.depth += 1;
        if self.depth >= DEPTH_MAX {
            return Err(());
        }
        Ok(())
    }

    /// An array, each element to `each` (with its index).
    fn array(&mut self, each: &mut dyn FnMut(&mut P<'a>, usize) -> R<()>) -> R<()> {
        self.eat(b'[')?;
        self.nest()?;
        if self.peek() == Some(b']') {
            self.i += 1;
            self.depth -= 1;
            return Ok(());
        }
        let mut k = 0;
        loop {
            each(self, k)?;
            k += 1;
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    self.depth -= 1;
                    return Ok(());
                }
                _ => return Err(()),
            }
        }
    }

    /// An object, each member's value to `each` (with its key).
    fn object(&mut self, each: &mut dyn FnMut(&mut P<'a>, &str) -> R<()>) -> R<()> {
        self.eat(b'{')?;
        self.nest()?;
        if self.peek() == Some(b'}') {
            self.i += 1;
            self.depth -= 1;
            return Ok(());
        }
        loop {
            if self.peek() != Some(b'"') {
                return Err(());
            }
            let key = self.string()?;
            self.eat(b':')?;
            each(self, &key)?;
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    self.depth -= 1;
                    return Ok(());
                }
                _ => return Err(()),
            }
        }
    }

    /// A value that may be an array: its elements to `each`; Ok(false)
    /// when it was not one (read through).
    fn maybe_array(&mut self, each: &mut dyn FnMut(&mut P<'a>, usize) -> R<()>) -> R<bool> {
        if self.peek() == Some(b'[') {
            self.array(each)?;
            Ok(true)
        } else {
            self.value()?;
            Ok(false)
        }
    }

    /// Integers of an array as `filter_map(as_i64)` keeps them, exactly
    /// four; None for anything else.
    fn four(&mut self) -> R<Option<[i64; 4]>> {
        let mut v: Vec<i64> = Vec::new();
        let was = self.maybe_array(&mut |p, _| {
            if let Some(n) = p.value()?.i64() {
                v.push(n);
            }
            Ok(())
        })?;
        Ok((was && v.len() == 4).then(|| [v[0], v[1], v[2], v[3]]))
    }
}

fn shape(p: &mut P) -> R<ShapeSnap> {
    let mut sh = ShapeSnap {
        id: 0,
        name: String::new(),
        cid: None,
        kind: String::new(),
        rect: None,
        text_hash: 0,
        text: String::new(),
        rot: None,
        cells: None,
        format: None,
        image: None,
        crop: None,
        paras: None,
        para_hashes: None,
        spacing: None,
        text_links: None,
        link: None,
        para_texts: Now::default(),
    };
    p.maybe_array(&mut |p, k| {
        match k {
            0 => sh.id = p.value()?.u64().unwrap_or(0) as u32,
            1 => sh.name = p.value()?.str().unwrap_or_default(),
            2 => sh.cid = p.value()?.str(),
            3 => sh.kind = p.value()?.str().unwrap_or_default(),
            4 => sh.rect = p.four()?,
            5 => sh.text_hash = p.value()?.hash().unwrap_or(0),
            6 => sh.text = p.value()?.str().unwrap_or_default(),
            7 => sh.rot = p.value()?.i64(),
            8 => sh.cells = p.value()?.hash(),
            9 => sh.format = p.value()?.hash(),
            10 => {
                let mut v: Vec<Scalar> = Vec::new();
                let was = p.maybe_array(&mut |p, i| {
                    let x = p.value()?;
                    if i < 2 {
                        v.push(x);
                    }
                    Ok(())
                })?;
                sh.image = (|| {
                    if !was {
                        return None;
                    }
                    let size = v.first()?.u64()?;
                    let crc = u32::try_from(v.get(1)?.u64()?).ok()?;
                    Some((size, crc))
                })();
            }
            11 => sh.crop = p.four()?,
            12 => sh.paras = p.value()?.hash(),
            13 => {
                let mut v: Vec<u64> = Vec::new();
                let was = p.maybe_array(&mut |p, i| {
                    let x = p.value()?;
                    if i < PARA_HASHES_MAX {
                        v.push(x.hash().unwrap_or(0));
                    }
                    Ok(())
                })?;
                sh.para_hashes = was.then_some(v);
            }
            14 => sh.spacing = p.value()?.hash(),
            15 => sh.text_links = p.value()?.hash(),
            16 => sh.link = p.value()?.hash(),
            _ => {
                p.value()?;
            }
        }
        Ok(())
    })?;
    Ok(sh)
}

fn slide(p: &mut P) -> R<SlideSnap> {
    let mut s = SlideSnap {
        id: 0,
        pos: 0,
        cid: None,
        title: String::new(),
        hidden: false,
        notes: 0,
        notes_cut: None,
        transition: None,
        effects: Vec::new(),
        shapes: Vec::new(),
    };
    if p.peek() != Some(b'{') {
        p.value()?;
        return Ok(s);
    }
    p.object(&mut |p, key| {
        match key {
            "id" => s.id = p.value()?.u64().unwrap_or(0) as u32,
            "pos" => s.pos = p.value()?.u64().unwrap_or(0) as usize,
            "cid" => s.cid = p.value()?.str(),
            "title" => s.title = p.value()?.str().unwrap_or_default(),
            "hidden" => s.hidden = p.value()?.bool().unwrap_or(false),
            "notes" => s.notes = p.value()?.hash().unwrap_or(0),
            "notes_cut" => s.notes_cut = p.value()?.hash(),
            "transition" => s.transition = p.value()?.str(),
            "effects" => {
                let mut v = Vec::new();
                p.maybe_array(&mut |p, _| {
                    if let Some(e) = p.value()?.str() {
                        v.push(e);
                    }
                    Ok(())
                })?;
                s.effects = v;
            }
            "shapes" => {
                let mut v = Vec::new();
                p.maybe_array(&mut |p, _| {
                    v.push(shape(p)?);
                    Ok(())
                })?;
                s.shapes = v;
            }
            _ => {
                p.value()?;
            }
        }
        Ok(())
    })?;
    Ok(s)
}

/// The snapshot in `b`, or None (not JSON, not version 2, no slides).
pub fn snapshot(b: &[u8]) -> Option<Snapshot> {
    let mut p = P { b, i: 0, depth: 0 };
    let mut version: Option<Scalar> = None;
    let mut slides: Option<Vec<SlideSnap>> = None;
    let (mut stamp, mut texts, mut notes_full) = (String::new(), false, false);
    let read = (|| -> R<bool> {
        if p.peek() != Some(b'{') {
            p.value()?;
            return Ok(false);
        }
        p.object(&mut |p, key| {
            match key {
                "v" => version = Some(p.value()?),
                "slides" => {
                    let mut v = Vec::new();
                    let was = p.maybe_array(&mut |p, _| {
                        v.push(slide(p)?);
                        Ok(())
                    })?;
                    slides = was.then_some(v);
                }
                "stamp" => stamp = p.value()?.str().unwrap_or_default(),
                "texts" => texts = p.value()?.bool().unwrap_or(false),
                "notes_full" => notes_full = p.value()?.bool().unwrap_or(false),
                _ => {
                    p.value()?;
                }
            }
            Ok(())
        })?;
        Ok(true)
    })();
    let object = read.ok()?;
    p.ws();
    if p.i != b.len() || !object {
        return None;
    }
    if version.as_ref().and_then(Scalar::i64) != Some(2) {
        return None;
    }
    Some(Snapshot {
        stamp,
        texts,
        notes_full,
        slides: slides?,
    })
}

#[cfg(test)]
mod tests {
    use crate::snapshot::Snapshot;
    use crate::{pptx, zip};

    fn same(b: &[u8]) {
        let want = Snapshot::from_value(b);
        let got = super::snapshot(b);
        assert_eq!(
            got,
            want,
            "{}",
            String::from_utf8_lossy(&b[..b.len().min(300)])
        );
    }

    /// Every stored form of the corpus, and odd and broken ones, read as
    /// serde_json's value tree reads them.
    #[test]
    fn a_snapshot_reads_back_as_through_the_value_tree() {
        for n in [
            "transitions",
            "agent-written-raw",
            "interactive",
            "paragraphs",
        ] {
            let p = format!(
                "{}/tests/fixtures/timing/decks/{n}.pptx",
                env!("CARGO_MANIFEST_DIR")
            );
            let Ok(bytes) = std::fs::read(p) else {
                continue;
            };
            let z = zip::Zip::open(&bytes).unwrap();
            let snap = Snapshot::of(&pptx::read(&z, &bytes).unwrap(), "1:2");
            let b = snap.to_bytes().unwrap();
            same(&b);
            assert_eq!(super::snapshot(&b).unwrap().slides.len(), snap.slides.len());
        }
        let odd: &[&str] = &[
            r#"{"v":2,"slides":[]}"#,
            r#"{"v":2}"#,
            r#"{"v":3,"slides":[]}"#,
            r#"{"v":2.0,"slides":[]}"#,
            r#"{"v":"2","slides":[]}"#,
            r#"{"v":2,"slides":{}}"#,
            r#"{"v":2,"slides":[null,1,"x",[],{}]}"#,
            r#" { "slides" : [ { "id" : 257 , "pos" : 1 , "shapes" : [ [ 2 , "aé😀\n" , null , "text" , [1,2,"x",3,4] , "123" , "t" , -5 , "9" , null , [10, 4294967296] , [1,2,3] , "1" , ["1","x",2] , null , null , "18446744073709551615" ], 7, null, {"a":1} ] , "effects" : ["a", 1, null, "b"] , "hidden" : 1 , "notes" : 5, "notes_cut": "x", "title": ["t"] } ] , "v" : 2 , "stamp" : 3 , "texts" : true , "notes_full" : "yes" } "#,
            r#"{"v":2,"slides":[{"id":-1,"pos":1.5,"shapes":[[4294967297]]}]}"#,
            r#"{"v":2,"slides":[{"id":1}],"slides":"no"}"#,
            r#"{"v":2,"slides":[{"id":1}],"v":1}"#,
            r#"{"v":2,"slides":[{"shapes":[[1,"\x"]]}]}"#,
            r#"{"v":2,"slides":[]} x"#,
            r#"{"v":2,"slides":[],}"#,
            r#"{"v":2,"slides":[01]}"#,
            r#"{"v":2,"slides":[{"id":1e3}]}"#,
            r#"{"v":2,"slides":[{"title":"\ud800"}]}"#,
            r#"{"v":2,"slides":[{"title":"a	b"}]}"#,
            r#"[]"#,
            r#""#,
            r#"{"v":2,"slides":[{"id":99999999999999999999999}]}"#,
            r#"{"v":2,"slides":[{"shapes":[[1,"n",null,"k",null,"1","",0,null,null,[1],null,null,[],null,null,null]]}]}"#,
        ];
        for o in odd {
            same(o.as_bytes());
        }
        for zero in [
            r#"{"v":2,"slides":[{"id":-0,"pos":-0}]}"#,
            r#"{"v":-0,"slides":[]}"#,
        ] {
            same(zero.as_bytes());
        }
        // The top object is a level: 127 in all read, 128 refused.
        for (n, ok) in [(126usize, true), (127, false)] {
            let t = format!(
                "{{\"v\":2,\"slides\":[],\"x\":{}{}}}",
                "[".repeat(n),
                "]".repeat(n)
            );
            same(t.as_bytes());
            assert_eq!(super::snapshot(t.as_bytes()).is_some(), ok, "{n}");
        }
        let deep = format!(
            "{{\"v\":2,\"slides\":[],\"x\":{}{}}}",
            "[".repeat(200),
            "]".repeat(200)
        );
        same(deep.as_bytes());
        let ok_deep = format!(
            "{{\"v\":2,\"slides\":[],\"x\":{}{}}}",
            "[".repeat(100),
            "]".repeat(100)
        );
        same(ok_deep.as_bytes());
    }
}
