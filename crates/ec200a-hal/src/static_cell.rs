use core::{
    cell::UnsafeCell,
    mem::MaybeUninit,
    sync::atomic::{AtomicBool, Ordering},
};

/// One permanent owner of statically allocated storage. No heap, OS or IRQ masking.
/// The winning caller gets the only reference. Publish it to other tasks using
/// normal Rust ownership or synchronization. The slot is never reset or dropped.
pub struct StaticCell<T> {
    claimed: AtomicBool,
    value: UnsafeCell<MaybeUninit<T>>,
}

// SAFETY: the atomic claim is irreversible. No other caller can access the
// contents, including during initialization or after a panic.
unsafe impl<T: Send> Sync for StaticCell<T> {}

impl<T> Default for StaticCell<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> StaticCell<T> {
    pub const fn new() -> Self {
        Self {
            claimed: AtomicBool::new(false),
            value: UnsafeCell::new(MaybeUninit::uninit()),
        }
    }

    /// Return None on a second or racing call, dropping the rejected value.
    #[inline]
    pub fn try_init(&'static self, value: T) -> Option<&'static mut T> {
        self.try_init_with(|| value)
    }

    /// Panics if already claimed. Use [Self::try_init] for fallible startup.
    #[inline]
    pub fn init(&'static self, value: T) -> &'static mut T {
        self.try_init(value).expect("static cell already claimed")
    }

    /// Only the winner runs the constructor. Inlining lets the optimizer build
    /// large values at their destination. Check the actual release stack frame.
    #[inline(always)]
    #[expect(
        clippy::mut_from_ref,
        reason = "the irreversible claim excludes every other accessor"
    )]
    pub fn try_init_with(&'static self, make: impl FnOnce() -> T) -> Option<&'static mut T> {
        // No reader uses this flag to observe T. We only need mutual exclusion.
        self.claimed
            .compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
            .ok()?;
        // SAFETY: unique permanent claim on static storage. No reference is
        // returned until the constructor has finished and the value is written.
        Some(unsafe { (*self.value.get()).write(make()) })
    }
}
