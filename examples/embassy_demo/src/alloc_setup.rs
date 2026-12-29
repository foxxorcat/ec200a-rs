//! This demo alone owns the entire linker-provided heap.
use core::sync::atomic::{AtomicBool, Ordering};
use embedded_alloc::LlffHeap;

#[global_allocator]
pub(super) static HEAP: LlffHeap = LlffHeap::empty();

pub(super) fn init() {
    static CLAIMED: AtomicBool = AtomicBool::new(false);
    assert!(!CLAIMED.swap(true, Ordering::Relaxed));
    let (start, size) = ec200a_rt::heap_region();
    // SAFETY: sole owner, called before any allocation or worker starts. The
    // linker reserves this aligned range beyond BSS for the image's lifetime.
    #[expect(
        unsafe_code,
        reason = "LlffHeap requires ownership of the raw linker range"
    )]
    unsafe {
        HEAP.init(start as usize, size)
    };
}
