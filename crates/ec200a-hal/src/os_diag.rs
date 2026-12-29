//! Read-only BETA0905 ThreadX and shared heap samples from a running SVC task.
//!
//! No allocator, lock, OS call, retry or interrupt masking. All measurements
//! include the observer and can become stale immediately. Run at ordinary
//! application task priority, outside drivers, interrupt handlers and HISRs.
//! No other thread's stack, name, or creation links are followed.

use ec200a_sys::addr::{OSLO_STACK_RAM, os_diag as abi};

#[cfg(test)]
use crate::raw;

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Error {
    FirmwareMismatch,
    /// Not an IRQ-enabled application task in SVC mode.
    WrongContext,
    /// The current TCB or its stack bounds / live SP failed validation.
    InvalidTask,
    /// Missing, unexpected or inconsistent shared pool counters.
    InvalidHeap,
}

/// The calling ThreadX task. All fields are scalar samples. An Embassy
/// executor can run many futures on one such task.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct TaskInfo {
    /// Current kernel priority (including OSA's offset).
    pub priority: u32,
    /// Raw ThreadX state. The running task must be ready (0).
    pub state: u32,
    /// Wrapping dispatch counter, not CPU time.
    pub run_count: u32,
    /// Raw entry value, including any Thumb bit. A wrapper is possible.
    pub entry: u32,
    /// Usable bytes recorded in the TCB, excluding the top reserve.
    pub stack_size: u32,
    /// Live SP distance from the exclusive high bound, in bytes.
    pub current_used: u32,
    /// System-wide created thread count, sampled separately. Includes
    /// suspended tasks and is not an enumeration or an atomic snapshot.
    pub created_count: u32,
}

/// Stack use in bytes. Fill-based figures describe writes seen in the
/// unused prefix, not worst-case stack requirements or an overflow test.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct StackStats {
    pub stack_size: u32,
    pub current_used: u32,
    /// Estimated peak from the first changed fill byte, when observable.
    pub peak_used: Option<u32>,
    /// Unbroken 0xEF prefix below SP. Unknown if no prefix or change was seen.
    pub free_bytes: Option<u32>,
}

impl StackStats {
    /// Whether this sample has a usable fill watermark.
    pub const fn measured(&self) -> bool {
        self.peak_used.is_some()
    }
}

/// OSLO's shared dynamic pool. Includes allocator overhead and all clients.
/// Neither the Rust APP heap nor the largest allocatable block is measured.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct HeapStats {
    pub total_bytes: u32,
    pub used_bytes: u32,
    pub free_bytes: u32,
    /// Allocator's high-water counter since pool initialization.
    pub peak_used: u32,
    /// Total minus peak, assuming the verified fixed pool capacity.
    pub min_free_bytes: u32,
}

fn firmware(probes: &[(usize, u32)]) -> Result<(), Error> {
    if probes.iter().any(|&(a, expected)| raw::word(a) != expected) {
        return Err(Error::FirmwareMismatch);
    }
    Ok(())
}

fn mapped(base: usize, len: usize) -> bool {
    base.is_multiple_of(4)
        && OSLO_STACK_RAM
            .iter()
            .any(|&(start, end)| base >= start && base < end && len <= end - base)
}

// A live task owns its TCB while executing. A preempted task can continue
// here only if the kernel resumed it. Do not retain an external task handle.
fn current() -> Result<usize, Error> {
    if raw::cpsr() & 0x9f != 0x13 {
        return Err(Error::WrongContext);
    }
    firmware(abi::TASK_PROBES)?;
    if raw::word(abi::SYSTEM_STATE) != 0 {
        return Err(Error::WrongContext);
    }
    let tcb = raw::word(abi::CURRENT) as usize;
    if tcb == 0 {
        return Err(Error::WrongContext);
    }
    if !mapped(tcb, 0xbc) || raw::word(tcb) != abi::THREAD_ID {
        return Err(Error::InvalidTask);
    }
    if !(3..=255).contains(&raw::word(tcb + 0x2c)) || raw::word(tcb + 0x30) != 0 {
        return Err(Error::WrongContext);
    }
    Ok(tcb)
}

struct Stack {
    start: usize,
    size: u32,
    sp: usize,
}

impl Stack {
    fn current(tcb: usize) -> Result<Self, Error> {
        let start = raw::word(tcb + 0x0c) as usize;
        let last = raw::word(tcb + 0x10) as usize;
        let size = raw::word(tcb + 0x14);
        if size < 196 || !size.is_multiple_of(4) || !mapped(start, size as usize) {
            return Err(Error::InvalidTask);
        }
        let end = start + size as usize;
        // Both additions are within the validated ranges. Never use the
        // previous context switch's saved SP (+8) for a running task.
        let sp = raw::sp();
        if last != end - 1
            || (start < tcb + 0xbc && tcb < end)
            || !sp.is_multiple_of(4)
            || !(start..end).contains(&sp)
        {
            return Err(Error::InvalidTask);
        }
        Ok(Self { start, size, sp })
    }

    fn used(&self) -> u32 {
        self.size - (self.sp - self.start) as u32
    }

    fn prefix(&self) -> Option<u32> {
        if self.size > 64 * 1024 {
            return None;
        }
        // Little-endian, aligned and bounded by the validated SP. Stop at
        // the first changed byte, never look for interior fill runs.
        let mut cursor = self.start;
        while cursor < self.sp {
            let changed = raw::stack_word(cursor) ^ 0xefef_efef;
            if changed != 0 {
                let bytes = (cursor - self.start) as u32 + changed.trailing_zeros() / 8;
                return (bytes != 0).then_some(bytes);
            }
            cursor += 4;
        }
        None
    }
}

/// Copy the calling task's scalar fields without scanning any stack.
pub fn current_task_info() -> Result<TaskInfo, Error> {
    let tcb = current()?;
    let stack = Stack::current(tcb)?;
    Ok(TaskInfo {
        priority: raw::word(tcb + 0x2c),
        state: raw::word(tcb + 0x30),
        run_count: raw::word(tcb + 4),
        entry: raw::word(tcb + 0x44),
        stack_size: stack.size,
        current_used: stack.used(),
        created_count: raw::word(abi::CREATED_COUNT),
    })
}

/// Estimate the current task's watermark without disabling IRQs. Scans at
/// most 16,384 words. Stacks larger than 64 KiB, a zero prefix (possible
/// exhaustion), or fill up to SP yield no peak or free estimate. Reserving
/// stack without writing it, writing 0xEF, or preemption may skew the result.
pub fn current_task_stack_stats() -> Result<StackStats, Error> {
    let stack = Stack::current(current()?)?;
    let free_bytes = stack.prefix();
    Ok(StackStats {
        stack_size: stack.size,
        current_used: stack.used(),
        peak_used: free_bytes.map(|n| stack.size - n),
        free_bytes,
    })
}

/// Sample the counters behind OSLO #23 and the adjacent usage peak.
/// Reject unexpected pools, changes to the used count during sampling and
/// impossible relationships. This is not a reservation or atomic snapshot.
pub fn heap_stats() -> Result<HeapStats, Error> {
    current()?;
    firmware(abi::HEAP_PROBES)?;
    // Never follow a dynamic heap pointer. Check both aliases against the
    // exact range used to initialize InternalMemoryDynamicPool on BETA0905.
    let pool = abi::POOL;
    if raw::word(abi::ACTIVE_POOL) as usize != pool
        || raw::word(abi::POOL_HANDLE) as usize != pool
        || raw::word(pool) != abi::POOL_ID
    {
        return Err(Error::InvalidHeap);
    }
    let total_bytes = raw::word(pool + 0x72c);
    let used_bytes = raw::word(pool + 0x730);
    let peak_used = raw::word(pool + 0x734);
    if total_bytes as usize != abi::POOL_END - pool
        || used_bytes > peak_used
        || peak_used > total_bytes
        || raw::word(pool + 0x730) != used_bytes
    {
        return Err(Error::InvalidHeap);
    }
    Ok(HeapStats {
        total_bytes,
        used_bytes,
        free_bytes: total_bytes - used_bytes,
        peak_used,
        min_free_bytes: total_bytes - peak_used,
    })
}

#[cfg(not(test))]
mod raw {
    use core::arch::asm;

    #[inline(always)]
    pub(super) fn cpsr() -> u32 {
        let flags;
        // SAFETY: observe the status register only.
        unsafe { asm!("mrs {}, cpsr", out(reg) flags, options(nostack, preserves_flags)) };
        flags
    }

    #[inline(always)]
    pub(super) fn sp() -> usize {
        let sp;
        // SAFETY: read the live banked SP in the checked SVC context.
        unsafe { asm!("mov {}, sp", out(reg) sp, options(nostack, preserves_flags)) };
        sp
    }

    #[inline(always)]
    pub(super) fn word(address: usize) -> u32 {
        // SAFETY: only aligned, fixed BETA0905 addresses or validated fields
        // in the running thread's TCB. No references to OS-owned storage.
        unsafe { core::ptr::read_volatile(address as *const u32) }
    }

    #[inline(always)]
    pub(super) fn stack_word(address: usize) -> u32 {
        // SAFETY: the aligned address is within this executing task's
        // verified, 0xEF-prefilled stack. A call or spill may have lowered
        // SP since sampling it. Never read a live frame, even then. Keep
        // the SP check and physical load together, without constructing a
        // Rust reference or slice over the thread's stack. A skipped read
        // counts as fill, so reaching SP gives an unknown watermark.
        let mut data = 0xefef_efefu32;
        unsafe {
            asm!(
                "cmp {addr}, sp",
                "bhs 2f",
                "ldr {data}, [{addr}]",
                "2:",
                addr = in(reg) address,
                data = inout(reg) data,
                options(nostack),
            );
        }
        data
    }
}
