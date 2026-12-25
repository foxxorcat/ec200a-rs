//! Dynamic OSLO export lookup (the `ql_sym_lookup` resolver).
//!
//! On BETA0905 the OSLO → APP hand-off struct at `0x06B51BBC` is passed to
//! `[app+0]` in `r0`; `[r0 + 4]` points to the second OSLO table
//! (`0x06BF2F80`), whose `+4` word is the resolver entry (`0x06ACB071`,
//! Thumb).  Calling it with a NUL-terminated export name:
//!
//! ```c
//! u32 ql_sym_lookup(const char *name);   // 0 if not found; else Thumb fn addr
//! ```
//!
//! * `NULL` → `0`.
//! * hashes the name: `h = h * 0x1597 + 7*c; h ^= (u16(h))^2` per byte;
//! * binary-searches the `{u32 hash, u32 fn}` table at `0x06BF4898`
//!   (count = `u16[0x06BF41B4] + 474`: the image stores 474 static entries and
//!   the boot init `0x06ACB180` writes `1` to that u16 -> **475 entries at
//!   runtime**, the 475th preset at `0x06BF5768` = `{hash 0x60BCEA5A,
//!   fn 0x06ADADF5}`; the boot init also quicksorts the table);
//! * returns the `fn` word (Thumb pointer, bit0 = 1) or `0`;
//! * takes no locks and calls nothing in the OS: safe from task or ISR context
//!   once initialised.
//!
//! The full export list (name, address, Thumb bit, category) is
//! `docs/oslo_exports.csv`.  The resolver runs entirely on OSLO data, takes no
//! locks and is safe to call from the application task once the hand-off has
//! happened (`[app+8]` and later).

use core::ptr::read_volatile;

use crate::addr;

/// Longest export name accepted by [`lookup`] (the longest known export is
/// well below this; the stack buffer is `MAX_NAME_LEN + 1` bytes including NUL).
pub const MAX_NAME_LEN: usize = 63;

/// Resolve the resolver function pointer from the hand-off `r0` captured by
/// `[app+0]`.  Returns `None` unless both the hand-off pointer and the resolver
/// slot carry the expected BETA0905 values.
#[inline]
fn resolver_fn(handoff_r0: u32) -> Option<usize> {
    if handoff_r0 != addr::HANDOFF_R0_EXPECT {
        return None;
    }
    unsafe {
        // [r0 + 4] -> second OSLO table (0x06BF2F80 on BETA0905)
        let table2 = read_volatile((handoff_r0 as usize + 4) as *const usize);
        if table2 == 0 {
            return None;
        }
        // [table2 + 4] -> ql_sym_lookup (Thumb pointer 0x06ACB071 on BETA0905)
        let f = read_volatile((table2 + 4) as *const usize);
        if f != addr::RESOLVER_EXPECT as usize {
            return None;
        }
        Some(f)
    }
}

/// Resolve an OSLO export name to its function address (Thumb pointer, bit0 = 1).
///
/// `handoff_r0` is the value saved by `[app+0]` (see `ec200a_rt::handoff_r0()`).
/// Returns `None` when the base guard fails, the name is empty/too long, or the
/// resolver reports the export as unknown (`0`).  The resolver itself is
/// lock-free and does not call into the OS.
///
/// # Safety
/// Only call after the hand-off (i.e. from `[app+8]` / application task); the
/// name must be a valid UTF-8 export name (`ql_*`, ...).
pub unsafe fn lookup(handoff_r0: u32, name: &str) -> Option<usize> {
    let f = resolver_fn(handoff_r0)?;
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_NAME_LEN {
        return None;
    }
    let mut buf = [0u8; MAX_NAME_LEN + 1];
    buf[..bytes.len()].copy_from_slice(bytes);
    // buf[bytes.len()] is already 0 (NUL terminator)
    let resolver: unsafe extern "C" fn(*const u8) -> usize = unsafe { core::mem::transmute(f) };
    let addr = unsafe { resolver(buf.as_ptr()) };
    if addr == 0 {
        None
    } else {
        Some(addr)
    }
}

/// Resolve an OSLO export and transmute its address to a function-pointer type.
///
/// ```ignore
/// let write: unsafe extern "C" fn(u32, *const u8, u32) -> i32 =
///     unsafe { ec200a_sys::resolver::lookup_fn(r0, "ql_uart_write") }.unwrap();
/// ```
///
/// # Safety
/// Same as [`lookup`]; the caller must pick the correct `T` for the export.
pub unsafe fn lookup_fn<T: Copy>(handoff_r0: u32, name: &str) -> Option<T> {
    debug_assert!(core::mem::size_of::<T>() == core::mem::size_of::<usize>());
    let a = unsafe { lookup(handoff_r0, name) }?;
    Some(unsafe { core::mem::transmute_copy::<usize, T>(&a) })
}
