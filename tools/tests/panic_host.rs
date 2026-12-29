//! Same CRSH layout, codec and two-phase transition as the firmware. Substitute
//! ordinary host memory for retained RAM and a no-op for ARM cache maintenance.
use crate::{
    fs::{
        Fs,
        nv::{Error, NvWorkspace},
    },
    nv_host::DISK,
};
use core::{
    panic::Location,
    ptr::{read_volatile, write_volatile},
};
use std::sync::Mutex;
include!("../../crates/ec200a-rt/src/crash/record.rs");
#[path = "../../crates/ec200a-rt/src/crash/panic_record.rs"]
mod panic_record;
use panic_record::{PersistError, capture, persist_pending};
static TEST: Mutex<()> = Mutex::new(());
static mut RAM: CrashRecord = unsafe { core::mem::zeroed() };
const RECORD: *mut CrashRecord = &raw mut RAM;
static mut ACTIVE: bool = false;
fn flush_record() {}
mod critical_section {
    use std::cell::Cell;
    thread_local! {pub static MASKED:Cell<bool>=const{Cell::new(false)};}
    pub fn with<R>(f: impl FnOnce(()) -> R) -> R {
        let old = MASKED.replace(true);
        let value = f(());
        MASKED.set(old);
        value
    }
}
fn reset() -> std::sync::MutexGuard<'static, ()> {
    let guard = TEST.lock().unwrap();
    unsafe { core::ptr::write_bytes(RECORD, 0, 1) };
    guard
}
fn saved() -> CrashRecord {
    unsafe { read_volatile(RECORD) }
}
#[test]
fn transfer_once_preserves_layout_and_generation() {
    let _test = reset();
    assert_eq!(core::mem::offset_of!(CrashRecord, text), 96);
    assert_eq!(core::mem::offset_of!(CrashRecord, stack), 352);
    let mut fs = Fs(&mut ());
    let mut work = NvWorkspace::new();
    let mut journal = fs.panic_journal();
    capture(Some(Location::caller()));
    {
        let _busy=panic_record::access().unwrap();
        assert!(record().is_none());
    }
    let first = record().unwrap();
    assert_eq!(first.text, saved().text);
    assert_eq!(panic_record::has_pending(), Some(true));
    assert!(valid(&first));
    assert_eq!(first.frame, [0; 19]);
    assert_eq!(first.stack_valid, 0);
    assert!(first.text.starts_with(b"PANIC panic_host.rs:"));
    assert_eq!(&first.text[228..234], b"PAN1\x01\0");
    assert!(panic_record::writer().is_none());
    capture(None);
    assert_eq!(saved().text, first.text);
    assert_eq!(
        persist_pending(|bytes| {
            assert!(!critical_section::MASKED.get());
            assert_eq!(record().unwrap().text,first.text);
            assert_eq!(
                persist_pending::<()>(|_| unreachable!()),
                Err(PersistError::Busy)
            );
            journal.save_if_changed(&mut work, bytes).map(|r| r.data)
        }),
        Ok(Some(1))
    );
    assert_eq!(journal.load(&mut work).unwrap().unwrap().data, first.text);
    assert!(valid(&saved()));
    assert_eq!(saved().text[248], 1);
    assert_eq!(panic_record::has_pending(), Some(false));
    assert_eq!(persist_pending::<()>(|_| unreachable!()), Ok(None));
    capture(None);
    assert_eq!(saved().generation, 2);
    assert_eq!(
        persist_pending(|b| journal.save_if_changed(&mut work, b).map(|r| r.data)),
        Ok(Some(2))
    );
    DISK.with_borrow(|d| {
        assert_eq!(d.writes, 2);
        assert!(d.files.contains_key("rflt_panic_b"));
    });
}
#[test]
fn failed_commit_or_lost_ack_retains_first_fault() {
    let _test = reset();
    let mut fs = Fs(&mut ());
    let mut journal = fs.panic_journal();
    let mut work = NvWorkspace::new();
    capture(None);
    let first = saved();
    DISK.with_borrow_mut(|d| d.write_error = true);
    assert_eq!(
        persist_pending(|b| journal.save_if_changed(&mut work, b).map(|r| r.data)),
        Err(PersistError::Storage(Error::Oslo(6)))
    );
    assert_eq!(saved().text, first.text);
    DISK.with_borrow_mut(|d| d.write_error = false);
    assert_eq!(
        persist_pending::<()>(|_| Ok(b"wrong")),
        Err(PersistError::Verify)
    );
    assert_eq!(saved().text, first.text);
    // Reset after NV readback but before RAM acknowledgment.
    journal.save_if_changed(&mut work, &first.text).unwrap();
    DISK.with_borrow_mut(|d| d.write_error = true);
    assert_eq!(
        persist_pending(|b| journal.save_if_changed(&mut work, b).map(|r| r.data)),
        Ok(Some(1))
    );
    DISK.with_borrow(|d| assert_eq!(d.writes, 2));
}
#[test]
fn reentry_crc_and_retained_generation_exhaustion() {
    let _test = reset();
    {
        let _busy = panic_record::access().unwrap();
        assert_eq!(panic_record::has_pending(), None);
        capture(None);
        assert_eq!(saved().magic, 0);
    }
    capture(None);
    unsafe {
        (*RECORD).text[252] ^= 1;
        finish_record(&mut *RECORD);
    }
    assert!(valid(&saved()));
    assert_eq!(panic_record::has_pending(), Some(false));
    assert_eq!(persist_pending::<()>(|_| unreachable!()), Ok(None));
    unsafe {
        (*RECORD).generation = u32::MAX;
        finish_record(&mut *RECORD);
    }
    capture(None);
    assert_eq!(saved().generation, u32::MAX);
}

#[test]
fn a_changed_slot_is_never_acknowledged() {
    let _test = reset();
    let mut fs = Fs(&mut ());
    let mut journal = fs.panic_journal();
    let mut work = NvWorkspace::new();
    capture(None);
    let result = persist_pending(|bytes| {
        let saved = journal.save(&mut work, bytes)?;
        // Model a reset/foreign update between the two RAM critical sections.
        unsafe {
            let new = begin_record();
            new.append(b"EXC");
            finish_record(new);
        }
        Ok::<_, Error>(saved.data)
    });
    assert_eq!(result, Err(PersistError::Changed));
    let r = saved();
    assert!(valid(&r));
    assert_eq!(&r.text[..3], b"EXC");
    assert_eq!(r.text[248], 0);
    assert_eq!(persist_pending::<()>(|_| unreachable!()), Ok(None));
}
