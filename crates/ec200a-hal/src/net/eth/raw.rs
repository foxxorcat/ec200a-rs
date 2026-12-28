//! Private BETA0905 bindings. Call only after the parent module's guards.

use super::{Error, Ipv4Addr, StaticIpv4, abi, dotted};
use core::mem::transmute;
use ec200a_sys::ffi;

pub(super) fn task_context() -> bool {
    #[cfg(target_arch = "arm")]
    {
        let cpsr: u32;
        // SAFETY: sample only. Require SVC/System and IRQ enabled.
        unsafe { core::arch::asm!("mrs {0}, cpsr",out(reg) cpsr,options(nostack,preserves_flags)) };
        matches!(cpsr & 0x9f, 0x13 | 0x1f)
    }
    #[cfg(not(target_arch = "arm"))]
    false
}

#[inline(always)]
pub(super) fn critical<T>(f: impl FnOnce() -> T) -> T {
    #[cfg(target_arch = "arm")]
    let cpsr: u32;
    // SAFETY: a single bounded MDIO read with no callbacks or OS calls.
    #[cfg(target_arch = "arm")]
    unsafe {
        core::arch::asm!("mrs {0}, cpsr", "cpsid i",out(reg) cpsr,options(nostack,preserves_flags))
    };
    let result = f();
    #[cfg(target_arch = "arm")]
    unsafe {
        core::arch::asm!("msr cpsr_c, {0}",in(reg) cpsr,options(nostack,preserves_flags))
    };
    result
}

#[inline(always)]
pub(super) fn word(a: usize) -> u32 {
    // SAFETY: fixed aligned firmware words, checked OSLO DDR objects or
    // guarded MMIO. No references into OSLO memory are constructed.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}

pub(super) fn start_read(reg: u32) {
    // SAFETY: controller ready, PHYAD 0, bit 10 selects read. Never touch
    // the data register with a store or issue the vendor write opcode.
    unsafe { core::ptr::write_volatile(abi::COMMAND as *mut u32, 0x8400 | ((reg & 31) << 5)) }
}

type Text = *const u8;

pub(super) fn set_address(mac: Option<&[u8; 6]>, addr: StaticIpv4) -> i32 {
    let [ip, mask, gw] = [addr.ip, addr.mask, addr.gateway].map(dotted);
    // SAFETY: #430 copies exactly six MAC bytes. Both routines parse all
    // three non-null terminated strings synchronously. No pointer escapes.
    unsafe {
        if let Some(mac) = mac {
            let register: extern "C" fn(*const u8, Text, Text, Text) -> i32 =
                transmute(abi::REGISTER);
            register(mac.as_ptr(), ip.as_ptr(), mask.as_ptr(), gw.as_ptr())
        } else {
            let set: extern "C" fn(Text, Text, Text) -> i32 = transmute(abi::SET_ADDR);
            set(ip.as_ptr(), mask.as_ptr(), gw.as_ptr())
        }
    }
}

pub(super) fn dns(dns: [Ipv4Addr; 2]) -> i32 {
    let [a, b] = dns.map(dotted);
    // SAFETY: #432 parses two terminated strings synchronously.
    let set: extern "C" fn(Text, Text) -> i32 = unsafe { transmute(abi::SET_DNS) };
    set(a.as_ptr(), b.as_ptr())
}

pub(super) fn admin(up: bool) -> i32 {
    // SAFETY: #433/434 no arguments, sign-extended err_t in r0.
    let set: extern "C" fn() -> i32 = unsafe { transmute(if up { abi::UP } else { abi::DOWN }) };
    set()
}

pub(super) fn dhcp() -> i32 {
    // SAFETY: #435 no arguments, -1/0 in r0. Exclusive caller.
    let start: extern "C" fn() -> i32 = unsafe { transmute(abi::DHCP) };
    start()
}

pub(super) fn set_default(ip: Ipv4Addr) -> i32 {
    // SAFETY: #437 expects a valid IPv4 string and ignores parse failures.
    let set: extern "C" fn(Text) -> i32 = unsafe { transmute(abi::SET_DEFAULT) };
    set(dotted(ip).as_ptr())
}

pub(super) fn status() -> [u32; 3] {
    let mut out = [0; 3];
    // SAFETY: #439 writes up to 3 aligned words, no status in r0.
    let get: extern "C" fn(*mut u32) = unsafe { transmute(abi::STATUS) };
    get(out.as_mut_ptr());
    out
}

pub(super) fn read_config(backup: bool) -> Result<Option<[u8; 22]>, Error> {
    let name = if backup {
        c"backup_quec_f_p_r_quec_sgmii_config_params.bin"
    } else {
        c"quec_f_p_r_quec_sgmii_config_params.bin"
    };
    let path = name.as_ptr().cast();
    let mut stat = [0u32; 3];
    // SAFETY: fixed terminated paths <128 bytes, 12-byte stat output,
    // one read of exactly 22 bytes and a close on both result paths.
    unsafe {
        match ffi::ql_stat(path, stat.as_mut_ptr()) {
            -7 => return Ok(None),
            0 if stat[1] == 22 && stat[0] & 0x10 == 0 => (),
            0 => return Err(Error::InvalidConfig),
            e => return Err(Error::Os(e)),
        }
        let fd = ffi::ql_fopen(path, c"rb".as_ptr().cast());
        if fd <= 0 {
            return Err(Error::Os(fd));
        }
        let mut data = [0u8; 22];
        let n = ffi::ql_fread(data.as_mut_ptr(), 1, 22, fd as u16);
        let close = ffi::ql_fclose(fd as u16);
        if n != 22 || close != 0 {
            return Err(Error::InvalidConfig);
        }
        Ok(Some(data))
    }
}

pub(super) fn write_config(payload: &[u8; 6]) -> i32 {
    // SAFETY: 0x06A518F2 passes the exact six-byte payload to the vendor
    // dual writer synchronously. No direct filesystem writes or live changes.
    let write: extern "C" fn(*const u8) -> i32 = unsafe { transmute(abi::WRITE_CONFIG) };
    #[repr(align(4))]
    struct Aligned([u8; 6]);
    write(Aligned(*payload).0.as_ptr())
}
