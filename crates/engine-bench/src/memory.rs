//! Counts what the current thread allocates.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static USAGE: Cell<Usage> = const {
        Cell::new(Usage {
            count: 0,
            total: 0,
            live: 0,
            peak: 0,
        })
    };
}

struct Counting;

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn allocated(bytes: usize) {
    let mut u = USAGE.get();
    u.count += 1;
    u.total += bytes;
    u.live += bytes as isize;
    u.peak = u.peak.max(u.live);
    USAGE.set(u);
}

fn freed(bytes: usize) {
    let mut u = USAGE.get();
    u.live -= bytes as isize;
    USAGE.set(u);
}

// SAFETY: every call is passed on to `System` unchanged. A `realloc` counts as
// a new allocation, because it may copy.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        allocated(layout.size());
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        freed(layout.size());
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        freed(layout.size());
        allocated(size);
        System.realloc(ptr, layout, size)
    }
}

#[derive(Clone, Copy)]
pub struct Usage {
    /// Allocations so far.
    pub count: usize,
    /// Bytes allocated so far, including freed ones.
    pub total: usize,
    /// Bytes in use now. Memory from another thread that this one freed can make
    /// it negative.
    pub live: isize,
    /// The most bytes in use at once since `reset_peak`.
    pub peak: isize,
}

pub fn usage() -> Usage {
    USAGE.get()
}

pub fn reset_peak() {
    let mut u = USAGE.get();
    u.peak = u.live;
    USAGE.set(u);
}
