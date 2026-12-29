//! Task-owned USB console with an explicit, consuming soft download request.
use crate::{
    periph::Error,
    peripherals::Peri,
    port3::{Port3, enable_tx, open},
};
use core::{
    arch::asm,
    ptr::read_volatile,
    sync::atomic::{AtomicBool, Ordering},
};
use ec200a_sys::diag;

// Dropping the RX token never closes OSLO's global TX service.
static OPEN: AtomicBool = AtomicBool::new(false);

/// Task-side output for heartbeat and shell tasks sharing the open console.
/// At most 64 writes. Returns the last enqueue count or a negative status,
/// not a delivery guarantee. Concurrent writers can interleave short writes.
#[inline(always)]
pub fn write_all(bytes: &[u8]) -> i32 {
    if !OPEN.load(Ordering::Acquire) {
        return -9;
    }
    if let Err(e) = Console::check_context() {
        return e.code();
    }
    // SAFETY: Port3 was opened successfully, in IRQ-enabled task context.
    unsafe { crate::port3::write_all(bytes) }
}

/// Owned Port3 console created by [`Port3::open`] after the BETA0905 hand-off.
/// Unlike a token for an existing port, this handle can request soft download.
pub struct Console<'d>(Port3<'d>);

impl<'d> Port3<'d> {
    /// Enable TX and open the REPL before installing any RX callback. Call once
    /// at startup with the exclusive Port3 token. Accept OSLO's already-open
    /// status. No download is requested and no persistent settings are changed.
    /// Record the old TX gate and open status in the retained diagnostic block.
    #[inline(always)]
    pub fn open(token: Peri<'d, crate::peripherals::Port3>) -> Result<Console<'d>, Error> {
        Console::check_context()?;
        // SAFETY: the runtime guards the hand-off. We hold the only RX token
        // and checked both the firmware slot and IRQ-enabled task context.
        let rc = unsafe {
            let gate = enable_tx();
            let rc = open();
            diag::write(diag::OFF_GATE_BEFORE, gate.into());
            diag::write(diag::OFF_OPEN_RC, rc as u32);
            rc
        };
        match rc {
            0 | -2 => {
                OPEN.store(true, Ordering::Release);
                Ok(Console(Self::new(token)))
            }
            _ => Err(Error(rc)),
        }
    }
}

impl Console<'_> {
    fn check_context() -> Result<(), Error> {
        use ec200a_sys::addr::{RESOLVER_EXPECT, RESOLVER_SLOT_ADDR};
        let cpsr: u32;
        // SAFETY: read the CPU status and the same mapped resolver word
        // checked by entry8. Do not enter OSLO with interrupts disabled.
        unsafe {
            asm!("mrs {0}, cpsr", out(reg) cpsr, options(nostack, preserves_flags));
            if read_volatile(RESOLVER_SLOT_ADDR as *const u32) != RESOLVER_EXPECT {
                return Err(Error::UNSUPPORTED);
            }
        }
        if !matches!(cpsr & 0x9f, 0x13 | 0x1f) || crate::os::Task::current().is_null() {
            return Err(Error::INVALID_ARG);
        }
        Ok(())
    }

    /// Sample the RX ring without consuming data. Task context only.
    #[inline(always)]
    pub fn available(&self) -> Result<usize, Error> {
        Self::check_context()?;
        // SAFETY: the open token keeps the configured RX endpoint exclusive.
        let rc = unsafe { crate::port3::rx_len() };
        if rc < 0 {
            Err(Error(rc))
        } else {
            Ok(rc as usize)
        }
    }

    /// One non-blocking task-side poll. An empty ring returns Ok(0).
    /// Reject lengths outside the slice handed to OSLO.
    #[inline(always)]
    pub fn try_read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        let want = self.available()?.min(buf.len());
        if want == 0 {
            return Ok(0);
        }
        // SAFETY: only this owner reads the ring. OSLO receives a bounded slice.
        let n = unsafe { crate::port3::read(&mut buf[..want]) };
        if n < 0 {
            Err(Error(n))
        } else if n as usize > want {
            Err(Error::INVALID_ARG)
        } else {
            Ok(n as usize)
        }
    }

    /// Reset the whole module into download mode. Only request this after
    /// explicit authorization, with all storage operations finished and new
    /// work blocked. No automatic flush or shutdown of application services.
    /// Panics if called outside the supported firmware and task context.
    #[inline(always)]
    pub fn enter_download(self) -> ! {
        Self::check_context().expect("download requires an IRQ-enabled OSLO task");
        // SAFETY: only open() creates this handle. It consumes the token,
        // which excludes another safe reader or an outstanding Port3 borrow.
        unsafe { crate::download::enter_download() }
    }
}

impl<'d> core::ops::Deref for Console<'d> {
    type Target = Port3<'d>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl core::ops::DerefMut for Console<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
