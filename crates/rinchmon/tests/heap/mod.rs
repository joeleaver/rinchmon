//! A global allocator that counts the bytes live on the heap, for the test
//! binaries that measure memory, such as the heap budget.
//!
//! The count is process-wide, so each binary that uses it holds a single
//! test: nothing else allocates while it measures.
//!
//! Live heap bytes are what the window asked for and has not given back.
//! They are exact, unlike the resident set, which follows how much of the
//! binary the kernel keeps paged in and what the compositor shares: a
//! measure a loaded CI runner cannot disturb.
//!
//! It counts what Rust allocates. C libraries that call `malloc` themselves
//! (fontconfig; NVML on a machine with an NVIDIA GPU) are outside the count.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The system allocator, keeping a count of the bytes it has live.
pub(crate) struct Counting;

/// The bytes live now.
static LIVE: AtomicUsize = AtomicUsize::new(0);

/// The most bytes live at once since the last [`reset_peak`].
static PEAK: AtomicUsize = AtomicUsize::new(0);

#[expect(
    unsafe_code,
    reason = "a global allocator is an unsafe trait; this one only forwards to System"
)]
// SAFETY: every method forwards its arguments unchanged to `System`, which
// upholds `GlobalAlloc`'s contract; counting touches only an atomic.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's guarantees for `alloc` are passed on as they are.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            grow(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's guarantees for `alloc_zeroed` are passed on as
        // they are.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            grow(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System` through this allocator, with
        // `layout`.
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: `ptr` came from `System` through this allocator, and the
        // caller's guarantees for `realloc` are passed on as they are.
        let moved = unsafe { System.realloc(ptr, layout, new_size) };
        if !moved.is_null() {
            // One step either way, so no reader sees both sizes live at once.
            if new_size >= layout.size() {
                grow(new_size - layout.size());
            } else {
                LIVE.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
            }
        }
        moved
    }
}

/// Counts `bytes` more live, raising the high-water mark if it is passed.
fn grow(bytes: usize) {
    let live = LIVE.fetch_add(bytes, Ordering::Relaxed) + bytes;
    PEAK.fetch_max(live, Ordering::Relaxed);
}

/// The bytes live on the heap now.
pub(crate) fn live() -> usize {
    LIVE.load(Ordering::Relaxed)
}

/// The most bytes live at once since [`reset_peak`] (or since the start):
/// a high-water mark that catches memory allocated and freed between two
/// readings of [`live`], inside a frame or a sample.
pub(crate) fn peak() -> usize {
    PEAK.load(Ordering::Relaxed)
}

/// Starts the high-water mark again from what is live now.
///
/// An allocation on another thread at the very moment of the reset can be
/// left out of the mark; any growth after the reset raises it again.
pub(crate) fn reset_peak() {
    PEAK.store(live(), Ordering::Relaxed);
}

/// `bytes` in MiB, for messages.
#[expect(
    clippy::cast_precision_loss,
    reason = "a heap size is far below f64's 2^53 exact range"
)]
pub(crate) fn mib(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}
