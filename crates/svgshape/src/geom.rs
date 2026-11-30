//! Geometry in slide EMU, as f64: affine maps, path segments, flattening,
//! and regions (polygon sets) with the booleans a clip path or a fill rule
//! needs. Every region operation charges a point budget so hostile input
//! costs a bounded amount of work.

use i_overlay::core::fill_rule::FillRule as IFill;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::simplify::SimplifyShape;
use i_overlay::float::single::SingleFloatOverlay;
use usvg::tiny_skia_path as tsp;

pub type Pt = [f64; 2];
pub type Ring = Vec<Pt>;

/// `[a b c d e f]`: x' = a·x + c·y + e, y' = b·x + d·y + f.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat(pub [f64; 6]);

impl Mat {
    pub fn from(t: usvg::Transform) -> Mat {
        Mat([
            f64::from(t.sx),
            f64::from(t.ky),
            f64::from(t.kx),
            f64::from(t.sy),
            f64::from(t.tx),
            f64::from(t.ty),
        ])
    }

    pub fn translate(x: f64, y: f64) -> Mat {
        Mat([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub fn scale(x: f64, y: f64) -> Mat {
        Mat([x, 0.0, 0.0, y, 0.0, 0.0])
    }

    /// `self` after `n`: (self · n)(p) = self(n(p)).
    pub fn mul(&self, n: &Mat) -> Mat {
        let (m, n) = (&self.0, &n.0);
        Mat([
            m[0] * n[0] + m[2] * n[1],
            m[1] * n[0] + m[3] * n[1],
            m[0] * n[2] + m[2] * n[3],
            m[1] * n[2] + m[3] * n[3],
            m[0] * n[4] + m[2] * n[5] + m[4],
            m[1] * n[4] + m[3] * n[5] + m[5],
        ])
    }

    pub fn apply(&self, x: f64, y: f64) -> Pt {
        let m = &self.0;
        [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
    }

    pub fn det(&self) -> f64 {
        self.0[0] * self.0[3] - self.0[1] * self.0[2]
    }

    /// The length scale of an area-preserving view of the map.
    pub fn scale_factor(&self) -> f64 {
        self.det().abs().sqrt()
    }

    pub fn inv(&self) -> Option<Mat> {
        let d = self.det();
        if !d.is_finite() || d.abs() < 1e-30 {
            return None;
        }
        let m = &self.0;
        Some(Mat([
            m[3] / d,
            -m[1] / d,
            -m[2] / d,
            m[0] / d,
            (m[2] * m[5] - m[3] * m[4]) / d,
            (m[1] * m[4] - m[0] * m[5]) / d,
        ]))
    }

    pub fn finite(&self) -> bool {
        self.0.iter().all(|v| v.is_finite())
    }

    /// Scale in x and y, rotation (radians), whether it is free of shear,
    /// and whether it mirrors.
    pub fn decompose(&self) -> (f64, f64, f64, bool, bool) {
        let m = &self.0;
        let sx = m[0].hypot(m[1]);
        let sy = m[2].hypot(m[3]);
        let rot = m[1].atan2(m[0]);
        let dot = m[0] * m[2] + m[1] * m[3];
        let shear_ok = dot.abs() <= 1e-6 * (sx * sy).max(1e-30);
        (sx, sy, rot, shear_ok, self.det() < 0.0)
    }

    /// Whether x and y are scaled alike (a line keeps one width).
    pub fn uniform(&self) -> bool {
        let (sx, sy, _, shear_ok, _) = self.decompose();
        shear_ok && (sx - sy).abs() <= 0.02 * sx.max(sy)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Seg {
    Move(Pt),
    Line(Pt),
    Cubic(Pt, Pt, Pt),
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BBox {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl BBox {
    pub const EMPTY: BBox = BBox {
        x0: f64::INFINITY,
        y0: f64::INFINITY,
        x1: f64::NEG_INFINITY,
        y1: f64::NEG_INFINITY,
    };

    pub fn of(x0: f64, y0: f64, x1: f64, y1: f64) -> BBox {
        BBox { x0, y0, x1, y1 }
    }

    pub fn is_empty(&self) -> bool {
        !(self.x1 >= self.x0 && self.y1 >= self.y0)
    }

    pub fn add(&mut self, p: Pt) {
        self.x0 = self.x0.min(p[0]);
        self.y0 = self.y0.min(p[1]);
        self.x1 = self.x1.max(p[0]);
        self.y1 = self.y1.max(p[1]);
    }

    pub fn union(&self, o: &BBox) -> BBox {
        if o.is_empty() {
            return *self;
        }
        if self.is_empty() {
            return *o;
        }
        BBox::of(
            self.x0.min(o.x0),
            self.y0.min(o.y0),
            self.x1.max(o.x1),
            self.y1.max(o.y1),
        )
    }

    pub fn grow(&self, d: f64) -> BBox {
        BBox::of(self.x0 - d, self.y0 - d, self.x1 + d, self.y1 + d)
    }

    pub fn w(&self) -> f64 {
        self.x1 - self.x0
    }

    pub fn h(&self) -> f64 {
        self.y1 - self.y0
    }

    pub fn inside(&self, o: &BBox) -> bool {
        self.x0 >= o.x0 && self.y0 >= o.y0 && self.x1 <= o.x1 && self.y1 <= o.y1
    }

    pub fn overlaps(&self, o: &BBox) -> bool {
        self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }

    pub fn finite(&self) -> bool {
        self.x0.is_finite() && self.y0.is_finite() && self.x1.is_finite() && self.y1.is_finite()
    }
}

/// A path's segments mapped by `m`. None when a coordinate is not finite.
pub fn segs_of(path: &tsp::Path, m: &Mat) -> Option<Vec<Seg>> {
    let mut out = Vec::with_capacity(path.len());
    let mut last = [0.0, 0.0];
    let mut ok = true;
    let mut pt = |p: tsp::Point| {
        let q = m.apply(f64::from(p.x), f64::from(p.y));
        if !(q[0].is_finite() && q[1].is_finite()) {
            ok = false;
        }
        q
    };
    for s in path.segments() {
        match s {
            tsp::PathSegment::MoveTo(p) => {
                last = pt(p);
                out.push(Seg::Move(last));
            }
            tsp::PathSegment::LineTo(p) => {
                last = pt(p);
                out.push(Seg::Line(last));
            }
            tsp::PathSegment::QuadTo(q, p) => {
                let (q, p) = (pt(q), pt(p));
                let c1 = [
                    last[0] + 2.0 / 3.0 * (q[0] - last[0]),
                    last[1] + 2.0 / 3.0 * (q[1] - last[1]),
                ];
                let c2 = [
                    p[0] + 2.0 / 3.0 * (q[0] - p[0]),
                    p[1] + 2.0 / 3.0 * (q[1] - p[1]),
                ];
                out.push(Seg::Cubic(c1, c2, p));
                last = p;
            }
            tsp::PathSegment::CubicTo(a, b, p) => {
                let (a, b, p) = (pt(a), pt(b), pt(p));
                out.push(Seg::Cubic(a, b, p));
                last = p;
            }
            tsp::PathSegment::Close => out.push(Seg::Close),
        }
    }
    ok.then_some(out)
}

fn cubic_at(p0: Pt, p1: Pt, p2: Pt, p3: Pt, t: f64) -> Pt {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    [
        a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0],
        a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1],
    ]
}

/// The tight box of the drawn curve (control points lie outside it).
pub fn segs_bbox(segs: &[Seg]) -> BBox {
    let mut b = BBox::EMPTY;
    let mut last = [0.0, 0.0];
    for s in segs {
        match *s {
            Seg::Move(p) | Seg::Line(p) => {
                b.add(p);
                last = p;
            }
            Seg::Cubic(c1, c2, p) => {
                b.add(p);
                for axis in 0..2 {
                    let (p0, p1, p2, p3) = (last[axis], c1[axis], c2[axis], p[axis]);
                    // B'(t) = 0: a t² + b t + c
                    let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
                    let bb = 2.0 * (p0 - 2.0 * p1 + p2);
                    let c = p1 - p0;
                    let mut roots = [f64::NAN; 2];
                    if a.abs() < 1e-12 {
                        if bb.abs() > 1e-12 {
                            roots[0] = -c / bb;
                        }
                    } else {
                        let disc = bb * bb - 4.0 * a * c;
                        if disc >= 0.0 {
                            let r = disc.sqrt();
                            roots[0] = (-bb + r) / (2.0 * a);
                            roots[1] = (-bb - r) / (2.0 * a);
                        }
                    }
                    for t in roots {
                        if t > 0.0 && t < 1.0 {
                            b.add(cubic_at(last, c1, c2, p, t));
                        }
                    }
                }
                last = p;
            }
            Seg::Close => {}
        }
    }
    b
}

/// One subpath as a polyline, and whether it was closed.
pub struct Poly {
    pub pts: Ring,
    pub closed: bool,
}

/// Curves cut into line pieces no further than `tol` from the curve; None
/// once the points (or, before any work, the segments) pass `budget`. A
/// cubic may become 200 points, so the budget is checked as they are made,
/// not after.
pub fn flatten(segs: &[Seg], tol: f64, budget: usize) -> Option<Vec<Poly>> {
    if segs.len() > budget {
        return None;
    }
    let mut out: Vec<Poly> = Vec::new();
    let mut cur: Option<Poly> = None;
    let mut last = [0.0, 0.0];
    let mut start = [0.0, 0.0];
    let tol = tol.max(1e-9);
    let mut made = 0usize;
    for s in segs {
        if made > budget {
            return None;
        }
        match *s {
            Seg::Move(p) => {
                if let Some(c) = cur.take() {
                    out.push(c);
                }
                cur = Some(Poly {
                    pts: vec![p],
                    closed: false,
                });
                made += 1;
                last = p;
                start = p;
            }
            Seg::Line(p) => {
                let c = cur.get_or_insert_with(|| Poly {
                    pts: vec![last],
                    closed: false,
                });
                c.pts.push(p);
                made += 1;
                last = p;
            }
            Seg::Cubic(c1, c2, p) => {
                let c = cur.get_or_insert_with(|| Poly {
                    pts: vec![last],
                    closed: false,
                });
                // The distance of a cubic from its chord is at most 3/4 of the
                // larger control-point deviation; n pieces divide it by n².
                let d1 = (c1[0] - (2.0 * last[0] + p[0]) / 3.0)
                    .hypot(c1[1] - (2.0 * last[1] + p[1]) / 3.0);
                let d2 = (c2[0] - (last[0] + 2.0 * p[0]) / 3.0)
                    .hypot(c2[1] - (last[1] + 2.0 * p[1]) / 3.0);
                let dev = 0.75 * d1.max(d2);
                let n = if dev.is_finite() {
                    ((dev / tol).sqrt().ceil() as usize).clamp(1, 200)
                } else {
                    1
                };
                made += n;
                if made > budget {
                    return None;
                }
                for k in 1..=n {
                    c.pts.push(cubic_at(last, c1, c2, p, k as f64 / n as f64));
                }
                last = p;
            }
            Seg::Close => {
                if let Some(mut c) = cur.take() {
                    c.closed = true;
                    out.push(c);
                }
                last = start;
            }
        }
    }
    if let Some(c) = cur {
        out.push(c);
    }
    (made <= budget).then_some(out)
}

/// How many dashes a dash pattern cuts `path` into, from above: the length
/// of each control polygon bounds its curve's.
pub fn dash_count(path: &tsp::Path, dash: &[f32]) -> f64 {
    let period: f64 = dash.iter().map(|d| f64::from(*d).abs()).sum();
    let mut len = 0.0f64;
    let mut last = tsp::Point::zero();
    let mut start = last;
    let d = |a: tsp::Point, b: tsp::Point| f64::from(a.x - b.x).hypot(f64::from(a.y - b.y));
    for s in path.segments() {
        match s {
            tsp::PathSegment::MoveTo(p) => {
                last = p;
                start = p;
            }
            tsp::PathSegment::LineTo(p) => {
                len += d(last, p);
                last = p;
            }
            tsp::PathSegment::QuadTo(q, p) => {
                len += d(last, q) + d(q, p);
                last = p;
            }
            tsp::PathSegment::CubicTo(a, b, p) => {
                len += d(last, a) + d(a, b) + d(b, p);
                last = p;
            }
            tsp::PathSegment::Close => {
                len += d(last, start);
                last = start;
            }
        }
    }
    let n = len / period * (dash.len().div_ceil(2)) as f64;
    if n.is_finite() {
        n
    } else {
        f64::INFINITY
    }
}

fn ring_area(r: &Ring) -> f64 {
    let n = r.len();
    let mut a = 0.0;
    for i in 0..n {
        let (p, q) = (r[i], r[(i + 1) % n]);
        a += p[0] * q[1] - q[0] * p[1];
    }
    0.5 * a
}

/// A set of polygons: each shape is an outer ring followed by its holes,
/// none crossing, so it fills alike under either fill rule.
#[derive(Debug, Clone, Default)]
pub struct Region {
    pub shapes: Vec<Vec<Ring>>,
    pub bbox: BBox,
    /// The rectangle this region is, when it is exactly one.
    pub rect: Option<BBox>,
}

impl Default for BBox {
    fn default() -> BBox {
        BBox::EMPTY
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    NonZero,
    EvenOdd,
}

impl Region {
    fn done(shapes: Vec<Vec<Ring>>) -> Region {
        let mut bbox = BBox::EMPTY;
        for s in &shapes {
            for r in s {
                for p in r {
                    bbox.add(*p);
                }
            }
        }
        let rect = match shapes.as_slice() {
            [one] if one.len() == 1 && one[0].len() == 4 => {
                let r = &one[0];
                let axis = (0..4).all(|i| {
                    let (p, q) = (r[i], r[(i + 1) % 4]);
                    (p[0] - q[0]).abs() < 1e-6 || (p[1] - q[1]).abs() < 1e-6
                });
                axis.then_some(bbox)
            }
            _ => None,
        };
        Region { shapes, bbox, rect }
    }

    pub fn rect(b: BBox) -> Region {
        Region {
            shapes: vec![vec![vec![
                [b.x0, b.y0],
                [b.x1, b.y0],
                [b.x1, b.y1],
                [b.x0, b.y1],
            ]]],
            bbox: b,
            rect: Some(b),
        }
    }

    pub fn empty() -> Region {
        Region::default()
    }

    /// What the rings fill under `rule`.
    pub fn of(rings: &[Ring], rule: Rule) -> Region {
        let usable: Vec<Ring> = rings.iter().filter(|r| r.len() >= 3).cloned().collect();
        if usable.is_empty() {
            return Region::empty();
        }
        let rule = match rule {
            Rule::NonZero => IFill::NonZero,
            Rule::EvenOdd => IFill::EvenOdd,
        };
        Region::done(usable.simplify_shape(rule))
    }

    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    pub fn points(&self) -> usize {
        self.shapes.iter().flatten().map(Vec::len).sum()
    }

    pub fn area(&self) -> f64 {
        self.shapes
            .iter()
            .map(|s| {
                let mut a = 0.0;
                for (i, r) in s.iter().enumerate() {
                    let x = ring_area(r).abs();
                    a += if i == 0 { x } else { -x };
                }
                a
            })
            .sum()
    }

    fn op(&self, o: &Region, rule: OverlayRule) -> Region {
        Region::done(self.shapes.overlay(&o.shapes, rule, IFill::EvenOdd))
    }

    pub fn and(&self, o: &Region) -> Region {
        if self.is_empty() || o.is_empty() || !self.bbox.overlaps(&o.bbox) {
            return Region::empty();
        }
        if let Some(r) = o.rect {
            if self.bbox.inside(&r) {
                return self.clone();
            }
        }
        if let Some(r) = self.rect {
            if o.bbox.inside(&r) {
                return o.clone();
            }
        }
        self.op(o, OverlayRule::Intersect)
    }

    pub fn or(&self, o: &Region) -> Region {
        if self.is_empty() {
            return o.clone();
        }
        if o.is_empty() {
            return self.clone();
        }
        self.op(o, OverlayRule::Union)
    }

    pub fn minus(&self, o: &Region) -> Region {
        if self.is_empty() || o.is_empty() || !self.bbox.overlaps(&o.bbox) {
            return self.clone();
        }
        self.op(o, OverlayRule::Difference)
    }

    /// The rings as closed line paths.
    pub fn segs(&self) -> Vec<Seg> {
        let mut out = Vec::with_capacity(self.points() + 2 * self.shapes.len());
        for s in &self.shapes {
            for r in s {
                let mut it = r.iter();
                if let Some(p) = it.next() {
                    out.push(Seg::Move(*p));
                    for q in it {
                        out.push(Seg::Line(*q));
                    }
                    out.push(Seg::Close);
                }
            }
        }
        out
    }
}

/// Crossings between a figure's edges a boolean of them may meet: each is a
/// vertex of its result (and some hundred bytes while it is made).
pub const CROSSINGS_MAX: usize = 20_000;
/// Pairs of edges tested to count them, at most: past this the rings are
/// taken to cross too often.
const PAIR_TESTS_MAX: usize = 30_000_000;
/// Places in the grid the edges are sorted into, at most.
const GRID_ENTRIES_MAX: usize = 4_000_000;

/// The rings' edges (each ring closed) cross each other more than
/// `CROSSINGS_MAX` times, or too many pairs would be tested to know. Edges
/// that meet at a ring's vertex do not count; each pair counts once.
pub fn crosses_too_often(rings: &[Ring]) -> bool {
    let mut edges: Vec<(Pt, Pt, u32, u32, u32)> = Vec::new();
    let mut bbox = BBox::of(
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for (r, ring) in rings.iter().enumerate() {
        let k = ring.len();
        if k < 2 {
            continue;
        }
        // Two points are one edge: closing it would go back along it.
        let m = if k == 2 { 1 } else { k };
        for i in 0..m {
            let (a, b) = (ring[i], ring[(i + 1) % k]);
            bbox.add(a);
            bbox.add(b);
            edges.push((a, b, r as u32, i as u32, k as u32));
        }
    }
    let n = edges.len();
    if n < 4 || bbox.is_empty() {
        return false;
    }
    let side = ((n as f64).sqrt() / 2.0).clamp(1.0, 128.0) as usize;
    let (w, h) = (bbox.w().max(1e-9), bbox.h().max(1e-9));
    let cell = |p: f64, lo: f64, span: f64| -> usize {
        (((p - lo) / span * side as f64) as usize).min(side - 1)
    };
    let mut grid: Vec<Vec<u32>> = vec![Vec::new(); side * side];
    // Each edge's first cell: a pair is tested only in the cell where the
    // overlap of their cell ranges begins, so it counts once.
    let mut first: Vec<(usize, usize)> = Vec::with_capacity(n);
    let mut entries = 0usize;
    for (e, (a, b, ..)) in edges.iter().enumerate() {
        let (cx0, cx1) = {
            let (u, v) = (cell(a[0], bbox.x0, w), cell(b[0], bbox.x0, w));
            (u.min(v), u.max(v))
        };
        let (cy0, cy1) = {
            let (u, v) = (cell(a[1], bbox.y0, h), cell(b[1], bbox.y0, h));
            (u.min(v), u.max(v))
        };
        first.push((cx0, cy0));
        entries += (cx1 - cx0 + 1) * (cy1 - cy0 + 1);
        if entries > GRID_ENTRIES_MAX {
            return true;
        }
        for y in cy0..=cy1 {
            for x in cx0..=cx1 {
                grid[y * side + x].push(e as u32);
            }
        }
    }
    let orient =
        |p: Pt, q: Pt, r: Pt| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let meet = |e: &(Pt, Pt, u32, u32, u32), f: &(Pt, Pt, u32, u32, u32)| -> bool {
        // Neighbours on one ring share a vertex.
        if e.2 == f.2 {
            let (i, j, k) = (e.3, f.3, e.4);
            if (i + 1) % k == j || (j + 1) % k == i {
                return false;
            }
        }
        let (d1, d2) = (orient(e.0, e.1, f.0), orient(e.0, e.1, f.1));
        let (d3, d4) = (orient(f.0, f.1, e.0), orient(f.0, f.1, e.1));
        d1 * d2 < 0.0 && d3 * d4 < 0.0
    };
    let (mut crossings, mut tests) = (0usize, 0usize);
    for (ci, c) in grid.iter().enumerate() {
        let here = (ci % side, ci / side);
        for (x, &a) in c.iter().enumerate() {
            for &b in &c[x + 1..] {
                tests += 1;
                if tests > PAIR_TESTS_MAX {
                    return true;
                }
                let (fa, fb) = (first[a as usize], first[b as usize]);
                if (fa.0.max(fb.0), fa.1.max(fb.1)) != here {
                    continue;
                }
                if meet(&edges[a as usize], &edges[b as usize]) {
                    crossings += 1;
                    if crossings > CROSSINGS_MAX {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Whether two areas are the same to the precision geometry is cut with.
pub fn same_area(a: f64, b: f64, bbox: &BBox, tol: f64) -> bool {
    // A sliver one tolerance wide along the box's perimeter is no difference.
    let slack = tol * 2.0 * (bbox.w().abs() + bbox.h().abs()) + 1e-6 * a.abs().max(b.abs());
    (a - b).abs() <= slack.max(1.0)
}

/// The outline of a stroke in the path's own units, as a path to fill
/// (nonzero). `dash` first when the stroke has one.
pub fn stroke_outline(
    path: &tsp::Path,
    stroke: &usvg::Stroke,
    res_scale: f32,
) -> Option<tsp::Path> {
    let ts = stroke.to_tiny_skia();
    let mut src = path.clone();
    if let Some(d) = &ts.dash {
        src = src.dash(d, res_scale)?;
    }
    let mut plain = ts.clone();
    plain.dash = None;
    src.stroke(&plain, res_scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ring that zigzags across itself is too much to cut; a ring of as
    /// many points that does not cross itself is not.
    #[test]
    fn a_path_crossing_itself_everywhere_is_too_much_to_cut() {
        let mut x = 7u64;
        let mut next = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n) as f64
        };
        let zigzag: Ring = (0..1_200).map(|_| [next(800), next(600)]).collect();
        assert!(crosses_too_often(&[zigzag]));
        let circle: Ring = (0..40_000)
            .map(|i| {
                let a = i as f64 / 40_000.0 * std::f64::consts::TAU;
                [400.0 + 300.0 * a.cos(), 300.0 + 200.0 * a.sin()]
            })
            .collect();
        assert!(!crosses_too_often(&[circle]));
        let few: Ring = (0..60).map(|_| [next(800), next(600)]).collect();
        assert!(!crosses_too_often(&[few]));
        // 300 long chords of a circle, as separate rings: some 15,000 pairs
        // cross, each counted once (counted in every cell two chords share,
        // they read as far more than 20,000).
        let chords: Vec<Ring> = (0..300)
            .map(|_| {
                let (a, b) = (next(3600) / 10.0, next(3600) / 10.0);
                let at = |d: f64| {
                    let r = d.to_radians();
                    [400.0 + 300.0 * r.cos(), 300.0 + 300.0 * r.sin()]
                };
                vec![at(a), at(b)]
            })
            .collect();
        let real = {
            let o =
                |p: Pt, q: Pt, r: Pt| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
            let mut n = 0;
            for i in 0..chords.len() {
                for j in i + 1..chords.len() {
                    let (a, b) = (&chords[i], &chords[j]);
                    if o(a[0], a[1], b[0]) * o(a[0], a[1], b[1]) < 0.0
                        && o(b[0], b[1], a[0]) * o(b[0], b[1], a[1]) < 0.0
                    {
                        n += 1;
                    }
                }
            }
            n
        };
        assert!((5_000..CROSSINGS_MAX).contains(&real), "{real}");
        assert!(!crosses_too_often(&chords));
    }

    #[test]
    fn matrices_compose_and_invert() {
        let m = Mat::translate(10.0, 5.0).mul(&Mat::scale(2.0, 3.0));
        assert_eq!(m.apply(1.0, 1.0), [12.0, 8.0]);
        let i = m.inv().unwrap();
        let p = i.apply(12.0, 8.0);
        assert!((p[0] - 1.0).abs() < 1e-12 && (p[1] - 1.0).abs() < 1e-12);
        assert!(Mat::scale(0.0, 1.0).inv().is_none());
    }

    #[test]
    fn a_ring_wound_twice_differs_by_rule() {
        // Two squares in the same direction, one inside the other: nonzero
        // fills the inner one, even-odd leaves a hole.
        let outer = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let inner = vec![[2.0, 2.0], [8.0, 2.0], [8.0, 8.0], [2.0, 8.0]];
        let nz = Region::of(&[outer.clone(), inner.clone()], Rule::NonZero);
        let eo = Region::of(&[outer, inner], Rule::EvenOdd);
        assert!((nz.area() - 100.0).abs() < 1e-6);
        assert!((eo.area() - 64.0).abs() < 1e-6);
    }

    #[test]
    fn a_clip_cuts_and_a_rect_is_known() {
        let sq = Region::of(
            &[vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]],
            Rule::NonZero,
        );
        assert!(sq.rect.is_some());
        let half = Region::rect(BBox::of(5.0, -1.0, 20.0, 11.0));
        let cut = sq.and(&half);
        assert!((cut.area() - 50.0).abs() < 1e-6);
        assert!(
            sq.and(&Region::rect(BBox::of(-1.0, -1.0, 11.0, 11.0)))
                .area()
                == sq.area()
        );
        assert!(sq
            .and(&Region::rect(BBox::of(20.0, 20.0, 30.0, 30.0)))
            .is_empty());
        assert!((sq.minus(&half).area() - 50.0).abs() < 1e-6);
    }

    #[test]
    fn flattening_stops_at_its_budget() {
        let mut segs = vec![Seg::Move([0.0, 0.0])];
        for _ in 0..1_000 {
            segs.push(Seg::Cubic([0.0, 1e6], [1e6, 1e6], [1e6, 0.0]));
        }
        // Each cubic is 200 points at this tolerance: 200,001 in all.
        assert!(flatten(&segs, 1.0, 20_000).is_none());
        assert!(flatten(&segs, 1.0, 10).is_none());
        let all = flatten(&segs, 1.0, 200_001).expect("within the budget");
        assert_eq!(all[0].pts.len(), 200_001);
        let lines = [Seg::Move([0.0, 0.0]), Seg::Line([1.0, 0.0]), Seg::Close];
        assert_eq!(flatten(&lines, 1.0, 3).expect("two points")[0].pts.len(), 2);
        assert!(flatten(&lines, 1.0, 1).is_none());
    }

    #[test]
    fn dashes_are_counted_from_above() {
        let mut pb = tsp::PathBuilder::new();
        pb.move_to(0.0, 0.0);
        pb.line_to(100.0, 0.0);
        let line = pb.finish().unwrap();
        assert!((dash_count(&line, &[1.0, 1.0]) - 50.0).abs() < 1e-6);
        assert!((dash_count(&line, &[1.0, 1.0, 2.0, 2.0]) - 33.333).abs() < 0.01);
        assert!(dash_count(&line, &[0.0, 0.0]).is_infinite());
    }

    #[test]
    fn a_cubic_box_is_the_curve_not_its_handles() {
        let segs = [
            Seg::Move([0.0, 0.0]),
            Seg::Cubic([0.0, 10.0], [10.0, 10.0], [10.0, 0.0]),
        ];
        let b = segs_bbox(&segs);
        assert!((b.y1 - 7.5).abs() < 1e-9, "{b:?}");
    }
}
