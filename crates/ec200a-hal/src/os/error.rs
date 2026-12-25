//! Error type shared by all `ec200a_hal::os` wrappers.

/// Negative OS return code from a `ql_rtos_*` export (see `docs/boot_abi.md` §6).
///
/// `0` = success.  Known codes: `-6711` timeout / nothing available
/// ([`Error::TIMEOUT`] — semaphore & queue waits, and mutex busy/timeout);
/// `-1` invalid argument, semaphore/mutex at-max (`unlock` when already
/// unlocked) ([`Error::INVALID`]); `-6722` no memory; `-6726` ISR create/delete;
/// `-6737` blocking call from ISR; `-6743` invalid message size (queue
/// `msg_size > 256`); `-6728` queue OOM; `-6740` stack too small (`< 0xC8`).
/// `ql_rtos_task_sleep_ms` returns **+19** (not negative) outside a task; this
/// wrapper still reports it as `Error(19)` via [`Error::code`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Error(pub i32);

impl Error {
    /// Timeout / no token / nothing available / invalid handle (`-6711`):
    /// semaphore waits, queue waits and `Mutex::try_lock`/`lock_timeout`.
    pub const TIMEOUT: Error = Error(-6711);
    /// Invalid message size (`-6743`), e.g. queue `msg_size > 256`.
    pub const SIZE: Error = Error(-6743);
    /// Invalid argument or semaphore already at its maximum count (`-1`).
    pub const INVALID: Error = Error(-1);
    /// OS out of memory (`-6722`).
    pub const NO_MEMORY: Error = Error(-6722);
    /// Called from an ISR where the OS forbids it (`-6737`, or `-6726` for
    /// create/delete).
    pub const ISR: Error = Error(-6737);
    /// `ql_rtos_task_sleep_ms` outside a task context (`+19`).
    pub const NOT_TASK: Error = Error(19);

    /// Raw OS return code.
    #[inline(always)]
    pub const fn code(self) -> i32 {
        self.0
    }

    /// True for the timeout / would-block code (`-6711`); `try_wait`,
    /// `try_recv`, `send_timeout`, `recv_timeout`, `lock_timeout` and
    /// `try_lock` report this both on timeout and on "nothing available".
    #[inline(always)]
    pub const fn is_timeout(self) -> bool {
        self.0 == -6711
    }

    #[inline(always)]
    pub(crate) fn from_rc(rc: i32) -> Result<(), Error> {
        if rc == 0 {
            Ok(())
        } else {
            Err(Error(rc))
        }
    }
}
