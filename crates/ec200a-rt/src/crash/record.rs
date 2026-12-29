// Shared byte layout and validation for the ARM black box and host tests.
const MAGIC: u32 = 0x4853_5243; // "CRSH" little-endian
const TEXT_CAP: usize = 256;
const WORDS: usize = 19;
const STACK_WORDS: usize = 16;

/// R0..R14, PC, SPSR, DFSR, DFAR. For a software ASSERT, PC identifies the
/// hook and R12 (patch scratch), SPSR, DFSR and DFAR are unavailable (zero).
#[repr(C)]
pub struct CrashRecord {
    pub magic: u32,
    pub length: u32,
    pub checksum: u32,
    pub generation: u32,
    pub frame: [u32; WORDS],
    pub text_len: u32,
    pub text: [u8; TEXT_CAP],
    pub stack: [u32; STACK_WORDS],
    pub stack_valid: u32,
}

const _: () = assert!(size_of::<CrashRecord>() == 420);

/// Copy a validated record before printing. No retained RAM reference
/// survives a UART write. Read one word at a time to avoid lowering a
/// 420-byte volatile aggregate to hundreds of simultaneously live values.
#[inline(never)]
pub fn record() -> Option<CrashRecord> {
    // SAFETY: all fields are integers/byte arrays, with no padding.
    let mut snapshot: CrashRecord = unsafe { core::mem::zeroed() };
    critical_section::with(|_| {
        let _access = panic_record::access()?;
        let dst = (&raw mut snapshot).cast::<u32>();
        for i in 0..size_of::<CrashRecord>() / 4 {
            // SAFETY: the capture lease protects the aligned retained record.
            // Both objects contain exactly 105 initialized words.
            unsafe { dst.add(i).write(read_volatile(RECORD.cast::<u32>().add(i))) };
        }
        Some(())
    })?;
    valid(&snapshot).then_some(snapshot)
}

fn checksum(record: &CrashRecord) -> u32 {
    let mut c = 0u32;
    let words = size_of::<CrashRecord>() / 4;
    for i in 0..words {
        if i == 2 {
            continue; // checksum field itself
        }
        let word = unsafe { read_volatile((record as *const CrashRecord as *const u32).add(i)) };
        c = c.rotate_left(1) ^ word;
    }
    c
}

fn finish_record(record: &mut CrashRecord) {
    record.length = size_of::<CrashRecord>() as u32;
    // Magic is part of the checksum.  Set it before calculating the digest,
    // otherwise a first capture can never pass record() validation.
    unsafe { write_volatile(&mut record.magic, MAGIC) };
    let digest = checksum(record);
    unsafe { write_volatile(&mut record.checksum, digest) };
    flush_record();
}

fn valid(r: &CrashRecord) -> bool {
    r.magic == MAGIC
        && r.length as usize == size_of::<CrashRecord>()
        && r.text_len as usize <= TEXT_CAP
        && r.checksum == checksum(r)
}

/// Call only with exclusive access to the retained record. Validate the
/// previous generation before zeroing any part of it, including the stack.
unsafe fn begin_record() -> &'static mut CrashRecord {
    unsafe {
        let old = &*RECORD;
        let next = if valid(old) {
            old.generation.wrapping_add(1)
        } else {
            1
        };
        core::ptr::write_bytes(RECORD, 0, 1);
        (*RECORD).generation = next;
        &mut *RECORD
    }
}

impl CrashRecord {
    fn push(&mut self, byte: u8) {
        if let Some(dst) = self.text.get_mut(self.text_len as usize) {
            *dst = byte;
            self.text_len += 1;
        }
    }

    fn append(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.push(b);
        }
    }

    fn decimal(&mut self, mut value: u32) {
        let mut digits = [0; 10];
        let mut i = digits.len();
        loop {
            i -= 1;
            digits[i] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        self.append(&digits[i..]);
    }
}
