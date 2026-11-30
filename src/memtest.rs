//! Tests only: a counting global allocator, so a test can hold one tool
//! call's peak heap to a ceiling. Counting is per thread (tests run in
//! parallel) and only while a thread measures; each allocation carries a tag
//! saying whether it was counted, so memory a test host keeps for itself
//! (`host_side`) is never counted even when the plugin's code frees it,
//! and memory the plugin's code allocated is uncounted wherever it is freed.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct Counting;

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static PAUSED: Cell<u32> = const { Cell::new(0) };
    static NOW: Cell<isize> = const { Cell::new(0) };
    static PEAK: Cell<isize> = const { Cell::new(0) };
}

/// The tag sits just before the pointer the caller gets.
const TAG: usize = 16;

fn pad(align: usize) -> usize {
    align.max(TAG)
}

fn counting() -> bool {
    ON.try_with(|o| o.get()).unwrap_or(false) && PAUSED.try_with(|p| p.get() == 0).unwrap_or(false)
}

fn add(n: isize) {
    let _ = NOW.try_with(|c| {
        let v = c.get() + n;
        c.set(v);
        let _ = PEAK.try_with(|p| {
            if v > p.get() {
                p.set(v)
            }
        });
    });
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = pad(layout.align());
        let Ok(l) = Layout::from_size_align(layout.size() + p, p) else {
            return std::ptr::null_mut();
        };
        let raw = unsafe { System.alloc(l) };
        if raw.is_null() {
            return raw;
        }
        let user = unsafe { raw.add(p) };
        let counted = if counting() { layout.size() } else { 0 };
        unsafe { (user.sub(8) as *mut usize).write_unaligned(counted) };
        if counted > 0 {
            add(counted as isize);
        }
        user
    }

    unsafe fn dealloc(&self, user: *mut u8, layout: Layout) {
        let p = pad(layout.align());
        let counted = unsafe { (user.sub(8) as *const usize).read_unaligned() };
        if counted > 0 {
            add(-(counted as isize));
        }
        let l = unsafe { Layout::from_size_align_unchecked(layout.size() + p, p) };
        unsafe { System.dealloc(user.sub(p), l) };
    }
}

#[global_allocator]
static A: Counting = Counting;

/// `f`'s peak heap over what this thread held when it started, in bytes,
/// counting only what `f` allocates outside `host_side`.
pub fn peak<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let was = ON.with(|o| o.replace(true));
    let base = NOW.with(Cell::get);
    let before = PEAK.with(|p| p.replace(base));
    let r = f();
    let top = PEAK.with(Cell::get);
    PEAK.with(|p| p.set(before.max(top)));
    ON.with(|o| o.set(was));
    (r, (top - base).max(0) as usize)
}

/// What `f`'s result holds when it returns (bytes this thread gained).
pub fn held<R>(f: impl FnOnce() -> R) -> (R, isize) {
    let was = ON.with(|o| o.replace(true));
    let base = NOW.with(Cell::get);
    let r = f();
    let now = NOW.with(Cell::get);
    ON.with(|o| o.set(was));
    (r, now - base)
}

/// Work a test host does for itself (its own copy of the deck, a write):
/// not the plugin's memory.
pub fn host_side<R>(f: impl FnOnce() -> R) -> R {
    PAUSED.with(|p| p.set(p.get() + 1));
    let r = f();
    PAUSED.with(|p| p.set(p.get() - 1));
    r
}

pub fn mib(n: usize) -> String {
    format!("{:.2} MiB", n as f64 / f64::from(1u32 << 20))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_counter_sees_what_a_call_holds_at_its_peak() {
        let (_, p) = peak(|| {
            let a = vec![0u8; 1 << 20];
            let b = vec![0u8; 2 << 20];
            drop(a);
            drop(b);
            let _c = vec![0u8; 1 << 20];
        });
        assert!((3 << 20..(3 << 20) + 4096).contains(&p), "{p}");
        // What the host keeps is not counted, even freed by the call.
        let kept = host_side(|| vec![0u8; 4 << 20]);
        let (_, p) = peak(move || drop(kept));
        assert!(p < 4096, "{p}");
    }
}
