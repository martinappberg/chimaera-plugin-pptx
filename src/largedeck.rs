//! Tests only: a synthetic deck of a real long talk's size profile, made at
//! test time (`tests/make_large_deck.py` makes the same profile with
//! python-pptx, for a daemon), and a host that serves it as the real one
//! does: every part a call reads arrives as a copy in the plugin's memory,
//! and what the host keeps for itself is not counted (`memtest`).
//!
//! The profile is the one a real multi-agent run failed on with 0.3.0
//! (sizes only): 62 slides whose XML totals about 8.6 MiB, the largest near
//! 1 MiB, and 25 pictures of about 11 MiB that do not compress. Its two
//! kinds: many small text boxes (about 22,000 shapes), or few large
//! freeforms with long paths (a drawing placed as native shapes).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use chimaera_plugin_api::serde_json::Value;
use chimaera_plugin_api::{
    HoldBy, PackageEdit, PackageView, PartBytes, PartInfo, PartSource, WriteOutcome,
};

use crate::edit_tool::{Host, Prep};
use crate::memtest::host_side;
use crate::zip;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Text boxes of about 0.38 KiB each.
    Boxes,
    /// Freeforms of about this many KiB each.
    Drawn(usize),
}

pub struct Profile {
    pub slides: usize,
    pub slide_kib: usize,
    pub big_slide_kib: usize,
    pub pictures: usize,
    pub picture_kib: usize,
    pub big_picture_kib: usize,
    pub kind: Kind,
}

impl Profile {
    /// The failing run's profile, of either kind.
    pub fn real(kind: Kind) -> Profile {
        Profile {
            slides: 62,
            slide_kib: 125,
            big_slide_kib: 1010,
            pictures: 25,
            picture_kib: 440,
            big_picture_kib: 2300,
            kind,
        }
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

const TITLE_BODY: &str = r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title 1"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Synthetic slide {n}</a:t></a:r></a:p></p:txBody></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="Text Placeholder 2"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Point {n} a</a:t></a:r></a:p><a:p><a:r><a:t>Point {n} b</a:t></a:r></a:p><a:p><a:r><a:t>Point {n} c</a:t></a:r></a:p></p:txBody></p:sp>"#;

fn text_box(out: &mut String, id: u32, n: usize, i: usize, rng: &mut Rng) {
    let x = 274_320 + (i % 24) as u64 * 475_488;
    let y = 1_280_160 + ((i / 24) % 22) as u64 * 237_744;
    out.push_str(&format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="S{n} part {}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="457200" cy="219456"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap="none"><a:spAutoFit/></a:bodyPr><a:lstStyle/><a:p><a:r><a:rPr sz="600"/><a:t>{}</a:t></a:r></a:p></p:txBody></p:sp>"#,
        i + 1,
        rng.below(1000)
    ));
}

fn freeform(out: &mut String, id: u32, n: usize, i: usize, kib: usize, rng: &mut Rng) {
    let points = (kib * 1024 / 46).max(3);
    let span = 1_188_720u64;
    let x = 365_760 + (i % 8) as u64 * 1_371_600;
    let y = 1_280_160 + ((i / 8) % 4) as u64 * 1_280_160;
    out.push_str(&format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="S{n} drawing {}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{span}" cy="{span}"/></a:xfrm><a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l="l" t="t" r="r" b="b"/><a:pathLst><a:path w="{span}" h="{span}"><a:moveTo><a:pt x="0" y="0"/></a:moveTo>"#,
        i + 1
    ));
    for _ in 0..points {
        out.push_str(&format!(
            r#"<a:lnTo><a:pt x="{}" y="{}"/></a:lnTo>"#,
            rng.below(span),
            rng.below(span)
        ));
    }
    out.push_str(r#"<a:close/></a:path></a:pathLst></a:custGeom><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></p:spPr><p:style><a:lnRef idx="1"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="3"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="2"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></p:style><p:txBody><a:bodyPr rtlCol="0" anchor="ctr"/><a:lstStyle/><a:p><a:pPr algn="ctr"/><a:endParaRPr lang="en-US"/></a:p></p:txBody></p:sp>"#);
}

fn picture(out: &mut String, id: u32) {
    out.push_str(&format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="Picture {}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="8686800" y="182880"/><a:ext cx="914400" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,
        id - 1
    ));
}

/// A slide's XML of about `kib` KiB.
fn slide_xml(n: usize, kib: usize, kind: Kind, pic: bool, rng: &mut Rng) -> String {
    let mut s = String::with_capacity(kib * 1024 + 4096);
    s.push_str(r#"<?xml version='1.0' encoding='UTF-8' standalone='yes'?>"#);
    s.push_str(r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"#);
    s.push_str(&TITLE_BODY.replace("{n}", &n.to_string()));
    let mut id = 4u32;
    match kind {
        Kind::Boxes => {
            for i in 0..(kib * 1024 / 390).max(1) {
                text_box(&mut s, id, n, i, rng);
                id += 1;
            }
        }
        Kind::Drawn(per) => {
            for i in 0..((kib as f64 / per as f64).round() as usize).max(1) {
                freeform(&mut s, id, n, i, per, rng);
                id += 1;
            }
        }
    }
    if pic {
        picture(&mut s, id);
    }
    s.push_str(r#"</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#);
    s
}

const REL_LAYOUT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout";
const REL_IMAGE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
const REL_SLIDE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";

/// The deck's bytes: the Academic theme's package with the profile's
/// slides and pictures. Same profile and seed, same bytes.
pub fn make(p: &Profile, seed: u64) -> Vec<u8> {
    let theme = crate::themes::THEMES
        .iter()
        .find(|t| t.id == "academic")
        .expect("the academic theme")
        .pptx
        .to_vec();
    let theme = &theme;
    let tz = zip::Zip::open(theme).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = tz
        .entries
        .iter()
        .map(|e| (e.name.clone(), tz.read(theme, &e.name).unwrap()))
        .collect();
    let text = |parts: &Vec<(String, Vec<u8>)>, n: &str| -> String {
        String::from_utf8(parts.iter().find(|(k, _)| k == n).unwrap().1.clone()).unwrap()
    };
    // The layout named "Title and Content".
    let layout = parts
        .iter()
        .find(|(n, b)| {
            n.starts_with("ppt/slideLayouts/slideLayout")
                && String::from_utf8_lossy(b).contains(r#"<p:cSld name="Title and Content""#)
        })
        .map(|(n, _)| n.trim_start_matches("ppt/slideLayouts/").to_string())
        .unwrap();
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let every = (p.slides / p.pictures.max(1)).max(1);
    let mut placed = 0;
    let mut ids = String::new();
    let mut rels = text(&parts, "ppt/_rels/presentation.xml.rels");
    let mut types = text(&parts, "[Content_Types].xml");
    let mut new: Vec<(String, Vec<u8>, bool)> = Vec::new();
    for i in 0..p.slides {
        let n = i + 1;
        let kib = if i == p.slides / 2 {
            p.big_slide_kib
        } else {
            p.slide_kib
        };
        let pic = placed < p.pictures && i % every == 0;
        new.push((
            format!("ppt/slides/slide{n}.xml"),
            slide_xml(n, kib, p.kind, pic, &mut rng).into_bytes(),
            true,
        ));
        let mut r = format!(
            r#"<?xml version='1.0' encoding='UTF-8' standalone='yes'?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL_LAYOUT}" Target="../slideLayouts/{layout}"/>"#
        );
        if pic {
            placed += 1;
            let kib = if placed == 1 && p.big_picture_kib > 0 {
                p.big_picture_kib
            } else {
                p.picture_kib
            };
            // Noise behind a PNG signature: it does not compress, and no
            // tool here decodes it.
            let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
            png.extend((0..kib * 1024 / 8).flat_map(|_| rng.next().to_le_bytes()));
            new.push((format!("ppt/media/image{placed}.png"), png, false));
            r.push_str(&format!(
                r#"<Relationship Id="rId2" Type="{REL_IMAGE}" Target="../media/image{placed}.png"/>"#
            ));
        }
        r.push_str("</Relationships>");
        new.push((
            format!("ppt/slides/_rels/slide{n}.xml.rels"),
            r.into_bytes(),
            true,
        ));
        ids.push_str(&format!(r#"<p:sldId id="{}" r:id="rIdS{n}"/>"#, 256 + n));
        rels = rels.replace(
            "</Relationships>",
            &format!(
                r#"<Relationship Id="rIdS{n}" Type="{REL_SLIDE}" Target="slides/slide{n}.xml"/></Relationships>"#
            ),
        );
        types = types.replace("</Types>", &format!(r#"<Override PartName="/ppt/slides/slide{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/></Types>"#));
    }
    if !types.contains(r#"Extension="png""#) {
        types = types.replace(
            "<Override ",
            r#"<Default Extension="png" ContentType="image/png"/><Override "#,
        );
    }
    let pres = text(&parts, "ppt/presentation.xml").replacen(
        "</p:sldMasterIdLst>",
        &format!("</p:sldMasterIdLst><p:sldIdLst>{ids}</p:sldIdLst>"),
        1,
    );
    for (name, v) in [
        ("ppt/presentation.xml", pres),
        ("ppt/_rels/presentation.xml.rels", rels),
        ("[Content_Types].xml", types),
    ] {
        parts.iter_mut().find(|(k, _)| k == name).unwrap().1 = v.into_bytes();
    }
    let mut w = zip::Writer::new();
    for (n, b) in &parts {
        w.deflated_fast(n, b).unwrap();
    }
    for (n, b, xml) in &new {
        if *xml {
            w.deflated_fast(n, b).unwrap();
        } else {
            w.stored(n, b).unwrap();
        }
    }
    w.finish()
}

/// What one test makes once: (bytes, its shapes on the largest slide).
pub fn deck(kind: Kind) -> &'static Vec<u8> {
    use std::sync::OnceLock;
    static BOXES: OnceLock<Vec<u8>> = OnceLock::new();
    static DRAWN: OnceLock<Vec<u8>> = OnceLock::new();
    let cell = match kind {
        Kind::Boxes => &BOXES,
        Kind::Drawn(_) => &DRAWN,
    };
    cell.get_or_init(|| host_side(|| make(&Profile::real(kind), 1)))
}

/// The drawn kind the tests use: freeforms of 40 KiB.
pub const DRAWN: Kind = Kind::Drawn(40);

// ---- a host that serves the deck as the real one does ----

/// A file: its bytes, its sha256 stand-in and its mtime.
pub type FileOf = (Vec<u8>, String, u64);
/// What a test runs before each ranged read.
pub type OnRead = Box<dyn Fn(&DiskHost, u64)>;

pub struct DiskHost {
    pub files: RefCell<BTreeMap<String, FileOf>>,
    pub output: RefCell<BTreeMap<String, Vec<u8>>>,
    pub state: RefCell<BTreeMap<String, Value>>,
    pub clock: Cell<u64>,
    seq: Cell<u64>,
    /// Host calls made, by kind (`package_read`, `read_at`, ...).
    pub calls: RefCell<BTreeMap<&'static str, usize>>,
    /// Bytes the plugin received from the host.
    pub received: Cell<u64>,
    /// Runs before each ranged read of a deck: a test changes the file there.
    pub on_read_at: RefCell<Option<OnRead>>,
    /// PowerPoint has every deck open: a write is refused as held.
    pub hold: Cell<bool>,
}

impl Default for DiskHost {
    fn default() -> Self {
        DiskHost::new()
    }
}

impl DiskHost {
    pub fn new() -> DiskHost {
        host_side(|| DiskHost {
            files: RefCell::default(),
            output: RefCell::default(),
            state: RefCell::default(),
            clock: Cell::new(1_000_000),
            seq: Cell::new(0),
            calls: RefCell::default(),
            received: Cell::new(0),
            on_read_at: RefCell::new(None),
            hold: Cell::new(false),
        })
    }

    pub fn put(&self, path: &str, bytes: Vec<u8>) {
        host_side(|| {
            let n = self.seq.get() + 1;
            self.seq.set(n);
            self.files
                .borrow_mut()
                .insert(path.to_string(), (bytes, format!("{n:064x}"), n));
        })
    }

    pub fn bytes(&self, path: &str) -> Vec<u8> {
        host_side(|| self.files.borrow()[path].0.clone())
    }

    fn count(&self, kind: &'static str) {
        host_side(|| *self.calls.borrow_mut().entry(kind).or_default() += 1)
    }

    pub fn calls_of(&self, kind: &str) -> usize {
        host_side(|| self.calls.borrow().get(kind).copied().unwrap_or(0))
    }

    pub fn reset_calls(&self) {
        host_side(|| self.calls.borrow_mut().clear());
        self.received.set(0);
    }

    /// The plugin's copy of host bytes: allocated in its memory.
    fn give(&self, b: &[u8]) -> Vec<u8> {
        self.received.set(self.received.get() + b.len() as u64);
        b.to_vec()
    }
}

impl Host for DiskHost {
    fn session(&self) -> Option<String> {
        Some("A".into())
    }
    fn now_ms(&self) -> u64 {
        self.clock.set(self.clock.get() + 1);
        self.clock.get()
    }
    fn log(&self, _: &str) {}
    fn stat(&self, path: &str) -> Result<(u64, u64, bool), String> {
        self.count("stat");
        host_side(|| {
            let f = self.files.borrow();
            let (b, _, m) = f.get(path).ok_or(format!("{path}: no such file"))?;
            Ok((b.len() as u64, *m, false))
        })
    }
    fn read_at(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String> {
        self.count("read_at");
        if let Some(f) = self.on_read_at.borrow().as_ref() {
            f(self, offset);
        }
        let files = self.files.borrow();
        let (b, _, _) = files.get(path).ok_or(format!("{path}: no such file"))?;
        let from = (offset as usize).min(b.len());
        let to = (from + cap.min(8 << 20) as usize).min(b.len());
        Ok(self.give(&b[from..to]))
    }
    fn package_read(
        &self,
        path: &str,
        names: &[&str],
        offset: u64,
        cap: u32,
    ) -> Result<PackageView, String> {
        self.count("package_read");
        assert!(names.len() <= 64);
        let files = self.files.borrow();
        let (b, sha, _) = files.get(path).ok_or(format!("{path}: no such file"))?;
        let (z, inflated) = host_side(|| {
            let z = zip::Zip::open(b).map_err(|e| e.to_string())?;
            let mut inflated = Vec::new();
            for n in names {
                inflated.push(z.read(b, n).map_err(|e| format!("{n}: {e}"))?);
            }
            Ok::<_, String>((z, inflated))
        })?;
        let mut left = cap.min(8 << 20) as usize;
        let mut data = Vec::new();
        for (i, (n, part)) in names.iter().zip(&inflated).enumerate() {
            let from = if i == 0 { offset as usize } else { 0 }.min(part.len());
            let avail = part.len() - from;
            let take = avail.min(left);
            left -= take;
            data.push(PartBytes {
                name: n.to_string(),
                offset: from as u64,
                bytes: self.give(&part[from..from + take]),
                truncated: take < avail,
            });
        }
        let parts = z
            .entries
            .iter()
            .map(|e| PartInfo {
                name: e.name.clone(),
                size: e.size,
                crc32: e.crc,
            })
            .collect();
        host_side(|| drop((z, inflated)));
        Ok(PackageView {
            sha256: sha.clone(),
            size: b.len() as u64,
            parts,
            data,
        })
    }
    fn package_write(
        &self,
        target: &str,
        source: Option<&str>,
        expect: Option<&str>,
        edit: &PackageEdit,
    ) -> Result<WriteOutcome, String> {
        self.count("package_write");
        assert!(source.is_none(), "a large deck is written in place");
        if self.hold.get() {
            return Ok(WriteOutcome::Held(HoldBy::Office));
        }
        let out = host_side(|| -> Result<Result<Vec<u8>, WriteOutcome>, String> {
            let files = self.files.borrow();
            let (b, sha, _) = files.get(target).ok_or(format!("{target}: no such file"))?;
            if Some(sha.as_str()) != expect {
                return Ok(Err(WriteOutcome::Changed(Some(sha.clone()))));
            }
            let z = zip::Zip::open(b)?;
            let bytes_of = |s: &PartSource| -> Result<Vec<u8>, String> {
                match s {
                    PartSource::Bytes(v) => Ok(v.clone()),
                    PartSource::Output(p) => self
                        .output
                        .borrow()
                        .get(p.trim_start_matches("output:"))
                        .cloned()
                        .ok_or(format!("{p}: no such output file")),
                    PartSource::File(p) => files
                        .get(p)
                        .map(|f| f.0.clone())
                        .ok_or(format!("{p}: no such workspace file")),
                }
            };
            let mut w = zip::Writer::new();
            for e in &z.entries {
                if edit.remove.contains(&e.name) {
                    continue;
                }
                match edit.replace.iter().find(|r| r.name == e.name) {
                    Some(r) => w.deflated_fast(&e.name, &bytes_of(&r.source)?)?,
                    None => w.raw(&e.name, &z.raw(b, &e.name, u64::MAX)?)?,
                }
            }
            for a in &edit.add {
                w.deflated_fast(&a.name, &bytes_of(&a.source)?)?;
            }
            Ok(Ok(w.finish()))
        })?;
        match out {
            Err(o) => Ok(o),
            Ok(bytes) => {
                self.put(target, bytes);
                Ok(WriteOutcome::Written(host_side(|| {
                    self.files.borrow()[target].1.clone()
                })))
            }
        }
    }
    fn held(&self, _: &str) -> Result<Option<HoldBy>, String> {
        Ok(self.hold.get().then_some(HoldBy::Office))
    }
    fn watch_hold(&self, path: &str) -> Result<(), String> {
        if self.hold.get() {
            Ok(())
        } else {
            Err(format!("{path} is not held"))
        }
    }
    fn status(&self, _: &str, _: &Value) -> Result<(), String> {
        Ok(())
    }
    fn output_read(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String> {
        self.count("output_read");
        let out = self.output.borrow();
        let b = out.get(path).ok_or(format!("{path}: no such file"))?;
        let from = (offset as usize).min(b.len());
        Ok(self.give(&b[from..(from + cap as usize).min(b.len())]))
    }
    fn output_write(&self, path: &str, bytes: &[u8]) -> Result<(), String> {
        self.count("output_write");
        assert!(bytes.len() <= 8 << 20);
        host_side(|| {
            self.output
                .borrow_mut()
                .insert(path.to_string(), bytes.to_vec())
        });
        Ok(())
    }
    fn output_remove(&self, path: &str) -> Result<(), String> {
        host_side(|| {
            let under = format!("{path}/");
            self.output
                .borrow_mut()
                .retain(|k, _| k != path && !k.starts_with(&under));
        });
        Ok(())
    }
    fn output_list(&self, dir: &str) -> Vec<String> {
        let names: Vec<String> = host_side(|| {
            let under = format!("{dir}/");
            let mut v: Vec<String> = self
                .output
                .borrow()
                .keys()
                .filter_map(|k| k.strip_prefix(&under))
                .map(|r| r.split('/').next().unwrap_or(r).to_string())
                .collect();
            v.dedup();
            v
        });
        names.iter().map(|n| n.to_string()).collect()
    }
    fn state_get(&self, key: &str) -> Value {
        let v = self.state.borrow();
        v.get(key).cloned().unwrap_or(Value::Null)
    }
    fn state_keep(&self, key: &str, value: &Value) -> Result<(), String> {
        assert!(value.to_string().len() < 64 << 10);
        host_side(|| {
            self.state
                .borrow_mut()
                .insert(key.to_string(), value.clone())
        });
        Ok(())
    }
    fn setting(&self, _: &str) -> Option<Value> {
        None
    }
    fn ensure_themes(&self) {}
    /// Every SVG's fallback is the PNG beside it, as a person's export
    /// leaves one.
    fn prepare_pictures(&self, ops: &[Value]) -> Result<Prep, String> {
        let mut m = BTreeMap::new();
        for op in ops {
            let Some(svg) = op["file"].as_str().filter(|f| f.ends_with(".svg")) else {
                continue;
            };
            let png = svg.replace(".svg", ".png");
            if let Ok(head) = self.read_at(&png, 0, 64 << 10) {
                m.insert(svg.to_string(), (crate::edit::Bytes::File(png), head));
            }
        }
        Ok(Prep::Ready(m))
    }
    fn remember_job(&self, _: &str, _: &str) {}
}

/// A workspace file beside the deck (an SVG or PNG an edit places).
impl DiskHost {
    pub fn file(&self, path: &str, bytes: &[u8]) {
        self.put(path, host_side(|| bytes.to_vec()));
    }
}

/// An SVG of about `kib` KiB: many paths of about `points` points each (a
/// drawing exported from a figure tool), filled and stroked.
pub fn svg(kib: usize, points: u64, seed: u64) -> Vec<u8> {
    let mut rng = Rng(seed | 1);
    let mut s = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600" viewBox="0 0 800 600">"#,
    );
    let colours = [
        "#1f77b4", "#ff7f0e", "#2ca02c", "#d62728", "#9467bd", "#8c564b",
    ];
    let mut i = 0usize;
    while s.len() < kib * 1024 {
        let mut d = format!("M{} {}", rng.below(800), rng.below(600));
        for _ in 0..(points / 2 + rng.below(points)) {
            d.push_str(&format!(" L{} {}", rng.below(800), rng.below(600)));
        }
        d.push('Z');
        s.push_str(&format!(
            r##"<path d="{d}" fill="{}" stroke="#333333" stroke-width="1"/>"##,
            colours[i % colours.len()]
        ));
        i += 1;
    }
    s.push_str("</svg>");
    s.into_bytes()
}

/// A PNG of `w`×`h` (a real one: an edit reads its header).
pub fn png(w: u32, h: u32) -> Vec<u8> {
    let rgba = vec![200u8; (w * h * 4) as usize];
    crate::render::png(w, h, &rgba).unwrap()
}

/// A line plot as matplotlib writes one: `lines` random walks of `points`
/// points each across the axes, stroked, unfilled.
pub fn line_plot(lines: usize, points: usize, seed: u64) -> Vec<u8> {
    let mut rng = Rng(seed | 1);
    let mut s = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="460.8pt" height="345.6pt" viewBox="0 0 460.8 345.6"><g id="axes_1"><path d="M 57.6 307.584 L 414.72 307.584 L 414.72 41.472 L 57.6 41.472 z" style="fill: #ffffff"/>"#,
    );
    let colours = [
        "#1f77b4", "#ff7f0e", "#2ca02c", "#d62728", "#9467bd", "#8c564b",
    ];
    for l in 0..lines {
        let mut y = 100.0 + l as f64 * 15.0;
        let mut d = String::with_capacity(points * 16);
        for k in 0..points {
            let x = 57.6 + 357.12 * k as f64 / points as f64;
            y = (y + (rng.below(200) as f64 - 100.0) / 50.0).clamp(41.5, 307.5);
            d.push_str(&format!(
                "{} {x:.3} {y:.3} ",
                if k == 0 { "M" } else { "L" }
            ));
        }
        s.push_str(&format!(
            r#"<path d="{d}" clip-path="url(#p1)" style="fill: none; stroke: {}; stroke-width: 1.5; stroke-linecap: square"/>"#,
            colours[l % colours.len()]
        ));
    }
    s.push_str(r#"</g><defs><clipPath id="p1"><rect x="57.6" y="41.472" width="357.12" height="266.112"/></clipPath></defs></svg>"#);
    s.into_bytes()
}
