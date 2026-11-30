//! Memory on hostile geometry: the component the converter runs in has
//! 64 MiB, so work is refused before it is done, not after. A counting
//! allocator measures the most this test binary holds at once; the tests
//! run one at a time so each sees only its own conversion.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use deck_svgshape::{convert, Frame, Options};

struct Counting;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            let now = NOW.fetch_add(l.size(), Ordering::Relaxed) + l.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l);
        NOW.fetch_sub(l.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let q = System.realloc(p, l, size);
        if !q.is_null() {
            if size > l.size() {
                let now = NOW.fetch_add(size - l.size(), Ordering::Relaxed) + size - l.size();
                PEAK.fetch_max(now, Ordering::Relaxed);
            } else {
                NOW.fetch_sub(l.size() - size, Ordering::Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static A: Counting = Counting;

static ONE: Mutex<()> = Mutex::new(());

/// The most memory held while converting `svg`, above what was held before.
fn peak_of(svg: &str) -> (usize, deck_svgshape::Converted) {
    let base = NOW.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let c = convert(
        svg,
        &Options::new(
            Frame {
                x: 0,
                y: 0,
                w: 4_572_000,
                h: 4_572_000,
            },
            2,
        ),
    );
    (PEAK.load(Ordering::Relaxed) - base, c)
}

fn svg(body: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">{body}</svg>"#)
}

/// `n` cubics that bulge enough to be cut into many points each.
fn curves(n: usize) -> String {
    let mut d = String::with_capacity(16 * n + 8);
    d.push_str("M0 0");
    for _ in 0..n {
        d.push_str("C0 99 99 99 99 0");
    }
    d
}

const MIB: usize = 1 << 20;

#[test]
fn a_path_of_many_curves_is_refused_before_it_is_flattened() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // Under 1 MB of source; flattened whole it is millions of points.
    let d = curves(50_000);
    assert!(d.len() < 1_000_000);
    let (peak, c) = peak_of(&svg(&format!(
        r#"<path d="{d}" fill="red" stroke="black" transform="scale(1 0.5)"/>"#
    )));
    assert!(
        c.report
            .warn
            .contains_key("path with too many points dropped"),
        "{:?}",
        c.report
    );
    assert!(peak < 48 * MIB, "{} MiB", peak / MIB);
}

#[test]
fn a_clipped_path_is_not_flattened_past_the_points_it_may_cut() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // Fewer segments than a freeform may have, but each curve is many points.
    let d = curves(30_000);
    let (peak, c) = peak_of(&svg(&format!(
        r#"<clipPath id="c"><circle cx="50" cy="50" r="30"/></clipPath><path clip-path="url(#c)" d="{d}" fill="red"/>"#
    )));
    assert!(
        c.report
            .warn
            .contains_key("clip-path dropped (object too large to cut)"),
        "{:?}",
        c.report
    );
    assert!(peak < 48 * MIB, "{} MiB", peak / MIB);
    // A clip path made of such a path is refused the same way.
    let (peak, c) = peak_of(&svg(&format!(
        r#"<clipPath id="c"><path d="{d}"/></clipPath><rect clip-path="url(#c)" width="50" height="50" fill="red"/>"#
    )));
    assert!(
        c.report
            .warn
            .contains_key("clip-path dropped (object too large to cut)"),
        "{:?}",
        c.report
    );
    assert!(peak < 48 * MIB, "{} MiB", peak / MIB);
}

#[test]
fn a_stroke_outline_of_too_many_dashes_is_not_made() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // A million dashes along one line, under an uneven scale (so the stroke
    // would be drawn as its outline).
    let (peak, c) = peak_of(&svg(
        r#"<path d="M0 50 L100 50" stroke="black" stroke-dasharray="0.00005 0.00005" transform="scale(1 0.5)"/>"#,
    ));
    assert!(
        c.report
            .warn
            .contains_key("clip-path dropped (object too large to cut)"),
        "{:?}",
        c.report
    );
    assert!(peak < 48 * MIB, "{} MiB", peak / MIB);
}

/// A path of `n` straight segments between scattered points: nearly every
/// pair of its segments crosses.
fn zigzag(n: usize) -> String {
    let mut x = 12_345u64;
    let mut next = |m: u64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x % m
    };
    let mut d = String::from("M10 10");
    for _ in 0..n {
        d.push_str(&format!(" L{} {}", next(100), next(100)));
    }
    d.push('Z');
    d
}

#[test]
fn a_path_that_crosses_itself_everywhere_is_not_cut() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // 9 KB of source: its fill rule, and its stroke drawn as an outline,
    // each took over 60 MiB before crossings were counted (the stroke 130).
    let d = zigzag(1_200);
    assert!(d.len() < 12_000);
    for body in [
        format!(r#"<path d="{d}" fill="red"/>"#),
        format!(r#"<path d="{d}" fill="none" stroke="black" transform="scale(1 0.5)"/>"#),
        format!(
            r#"<clipPath id="c"><circle cx="50" cy="50" r="30"/></clipPath><path clip-path="url(#c)" d="{d}" fill="red" stroke="black"/>"#
        ),
    ] {
        let (peak, c) = peak_of(&svg(&body));
        let said: Vec<&String> = c.report.approx.keys().chain(c.report.warn.keys()).collect();
        assert!(said.iter().any(|k| k.contains("too large")), "{said:?}");
        assert!(peak < 8 * MIB, "{} MiB", peak / MIB);
    }
}
