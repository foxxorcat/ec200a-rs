//! Single-use, statically typed hand-off to a ThreadX task.
use super::{Error, Task};
use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpawnError {
    /// A caller already claimed this expansion site, even if its task exited.
    AlreadyStarted,
    /// Empty name, embedded NUL, priority above 252 or stack below 204 bytes.
    InvalidConfig,
    /// OSLO rejected creation. The slot stays sealed against late callbacks.
    Os(Error),
}

const EMPTY: u8 = 0;
const WRITING: u8 = 1;
const READY: u8 = 2;
const TAKEN: u8 = 3;

// Public only for macro expansion in downstream crates.
#[doc(hidden)]
pub struct TaskSlot<T> {
    state: AtomicU8,
    value: UnsafeCell<MaybeUninit<T>>,
}

// SAFETY: the unique writer publishes T once. Only the winner of READY -> TAKEN
// can move it out, and no references into the slot escape to either thread.
unsafe impl<T: Send> Sync for TaskSlot<T> {}

impl<T: Send + 'static> TaskSlot<T> {
    pub const fn empty() -> Self {
        Self {
            state: AtomicU8::new(EMPTY),
            value: UnsafeCell::new(MaybeUninit::uninit()),
        }
    }

    pub fn start(
        &'static self,
        name: &'static [u8],
        priority: u32,
        stack: u32,
        value: T,
        entry: extern "C" fn(usize),
    ) -> Result<Task, SpawnError> {
        // Allow for OSA rounding the stack base up by as many as three bytes.
        if priority > 252
            || stack < 204
            || !matches!(name, [s @ .., 0] if !s.is_empty() && !s.contains(&0))
        {
            return Err(SpawnError::InvalidConfig);
        }
        self.state
            .compare_exchange(EMPTY, WRITING, Ordering::Relaxed, Ordering::Relaxed)
            .map_err(|_| SpawnError::AlreadyStarted)?;
        // SAFETY: we alone own WRITING. No consumer can read until READY.
        unsafe { (*self.value.get()).write(value) };
        // A newly created thread can run before Task::spawn returns. Never
        // hold a critical section over the OS call, or republish after it.
        self.state.store(READY, Ordering::Release);
        Task::spawn(entry, 0, stack, priority, name).map_err(|error| {
            // Compete with any callback for the same single ownership transfer.
            drop(self.take());
            SpawnError::Os(error)
        })
    }

    pub fn take(&'static self) -> Option<T> {
        self.state
            .compare_exchange(READY, TAKEN, Ordering::Acquire, Ordering::Relaxed)
            .ok()?;
        // SAFETY: our acquire observed a fully initialized value. TAKEN is final.
        Some(unsafe { (*self.value.get()).assume_init_read() })
    }
}

/// Start a ThreadX task once per macro call site. Returns
/// `Result<Task, SpawnError>`. Keep the handle alive: dropping it requests
/// asynchronous deletion. Call from task context with IRQ enabled.
///
/// ```ignore
/// let worker = spawn_task!(name = "worker", priority = 101, stack = 4096,
///     context = 250, |period: u32| { loop { let _ = Task::sleep_ms(period); } })?;
/// ```
///
/// Use `|| { ... }` without `context` for a stateless body. The body is a
/// function, not a capturing closure. Move owned `Send + 'static` data via
/// `context`. OSLO supplies the thread stack in bytes. Budget it for the
/// context and body. No Rust heap or interrupt masking is needed. Once a
/// create is attempted the slot is never reused, even after failure or Drop.
#[macro_export]
macro_rules! spawn_task {
    (name = $name:literal, priority = $priority:expr, stack = $stack:expr,
        || $body:block $(,)?) => {
        $crate::spawn_task!(name = $name, priority = $priority, stack = $stack,
            context = (), |_unit: ()| $body)
    };
    (name = $name:literal, priority = $priority:expr, stack = $stack:expr,
        context = $value:expr, |$arg:ident: $ty:ty| $body:block $(,)?) => {{
        static __EC200A_SLOT: $crate::os::TaskSlot<$ty> = $crate::os::TaskSlot::empty();
        extern "C" fn __ec200a_trampoline(_: usize) {
            fn __ec200a_body($arg: $ty) $body
            if let ::core::option::Option::Some(value) = __EC200A_SLOT.take() {
                __ec200a_body(value);
            }
        }
        __EC200A_SLOT.start(
            ::core::concat!($name, "\0").as_bytes(), $priority, $stack, $value, __ec200a_trampoline,
        )
    }};
}
