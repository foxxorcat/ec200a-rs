//! Run the real Task and spawn_task! over a simulated ThreadX create/delete.
#![allow(dead_code)]
extern crate self as ec200a_sys;

#[path = "../../crates/ec200a-hal/src/os"]
mod os {
    mod error;
    mod spawn;
    mod task;
    pub use error::Error;
    pub use spawn::{SpawnError, TaskSlot};
    pub use task::Task;
}
use os::{Error, SpawnError, Task};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

mod ffi {
    use std::{cell::Cell, ffi::CStr};
    type Entry = unsafe extern "C" fn(usize);
    thread_local! {
        pub static CALLBACK: Cell<Option<Entry>> = const { Cell::new(None) };
        pub static DELETES: Cell<usize> = const { Cell::new(0) };
    }

    pub unsafe fn ql_rtos_task_create(
        handle: *mut *mut u8,
        stack: u32,
        priority: u32,
        name: *const u8,
        entry: Option<Entry>,
        arg: *mut u8,
    ) -> i32 {
        assert_eq!((stack, priority), (4096, 101));
        assert!(arg.is_null());
        let entry = entry.unwrap();
        CALLBACK.set(Some(entry));
        match unsafe { CStr::from_ptr(name.cast()) }.to_bytes() {
            b"fail" => return -6722,
            b"early" => unsafe { entry(0) },
            b"defer" => (),
            name => panic!("unexpected name {name:?}"),
        }
        unsafe { *handle = std::ptr::dangling_mut() };
        0
    }
    pub unsafe fn ql_rtos_task_delete(h: *mut u8) -> i32 {
        assert_eq!(h, std::ptr::dangling_mut());
        DELETES.set(DELETES.get() + 1);
        0
    }
    pub unsafe fn ql_rtos_task_get_current_ref(out: *mut *mut u8) -> i32 {
        unsafe { *out = std::ptr::null_mut() };
        0
    }
    pub unsafe fn ql_rtos_task_sleep_ms(_: u32) -> i32 {
        0
    }
}

struct Owned(&'static AtomicUsize);
impl Drop for Owned {
    fn drop(&mut self) {
        self.0.fetch_add(1, SeqCst);
    }
}

#[test]
fn preempt_before_return_and_replay_after_delete() {
    static RUNS: AtomicUsize = AtomicUsize::new(0);
    static DROPS: AtomicUsize = AtomicUsize::new(0);
    fn launch() -> Result<Task, SpawnError> {
        spawn_task!(
            name = "early",
            priority = 101,
            stack = 4096,
            context = Owned(&DROPS),
            |item: Owned| {
                RUNS.fetch_add(1, SeqCst);
                drop(item);
            }
        )
    }
    let handle = launch().unwrap();
    assert_eq!((RUNS.load(SeqCst), DROPS.load(SeqCst)), (1, 1));
    let old = ffi::DELETES.get();
    drop(handle);
    assert_eq!(ffi::DELETES.get(), old + 1);
    assert_eq!(launch().err(), Some(SpawnError::AlreadyStarted));
    unsafe { ffi::CALLBACK.get().unwrap()(0) };
    assert_eq!((RUNS.load(SeqCst), DROPS.load(SeqCst)), (1, 2));
}

#[test]
fn rejected_create_drops_once_and_seals_against_late_callback() {
    static DROPS: AtomicUsize = AtomicUsize::new(0);
    static RUNS: AtomicUsize = AtomicUsize::new(0);
    fn launch() -> Result<Task, SpawnError> {
        spawn_task!(
            name = "fail",
            priority = 101,
            stack = 4096,
            context = Owned(&DROPS),
            |_item: Owned| {
                RUNS.fetch_add(1, SeqCst);
            }
        )
    }
    assert_eq!(launch().err(), Some(SpawnError::Os(Error::NO_MEMORY)));
    unsafe { ffi::CALLBACK.get().unwrap()(0) };
    assert_eq!((RUNS.load(SeqCst), DROPS.load(SeqCst)), (0, 1));
    assert_eq!(launch().err(), Some(SpawnError::AlreadyStarted));
    assert_eq!(DROPS.load(SeqCst), 2);
}

#[test]
fn concurrent_create_and_deferred_entry_have_one_winner_each() {
    static VALUE: AtomicUsize = AtomicUsize::new(0);
    fn launch(i: usize) -> Result<Task, SpawnError> {
        spawn_task!(
            name = "defer",
            priority = 101,
            stack = 4096,
            context = i,
            |id: usize| {
                VALUE.fetch_add(id, SeqCst);
            }
        )
    }
    let gate = std::sync::Barrier::new(8);
    let (id, _handle, entry) = std::thread::scope(|scope| {
        let threads: Vec<_> = (1..=8)
            .map(|id| {
                let gate = &gate;
                scope.spawn(move || {
                    gate.wait();
                    match launch(id) {
                        Ok(t) => Some((id, t, ffi::CALLBACK.get().unwrap())),
                        Err(SpawnError::AlreadyStarted) => None,
                        Err(e) => panic!("{e:?}"),
                    }
                })
            })
            .collect();
        let mut winners = threads.into_iter().filter_map(|t| t.join().unwrap());
        let winner = winners.next().unwrap();
        assert!(winners.next().is_none());
        winner
    });
    assert_eq!(VALUE.load(SeqCst), 0);
    assert_eq!(launch(99).err(), Some(SpawnError::AlreadyStarted));
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                gate.wait();
                unsafe { entry(0) };
            });
        }
    });
    assert_eq!(VALUE.load(SeqCst), id);
}

#[test]
fn validate_before_claim_and_independent_stateless_sites() {
    fn launch(p: u32, n: u32) -> Result<Task, SpawnError> {
        spawn_task!(name = "early", priority = p, stack = n, || {})
    }
    assert_eq!(launch(253, 4096).err(), Some(SpawnError::InvalidConfig));
    assert_eq!(launch(101, 200).err(), Some(SpawnError::InvalidConfig));
    let bad = spawn_task!(name = "x\0y", priority = 101, stack = 4096, || {});
    assert_eq!(bad.err(), Some(SpawnError::InvalidConfig));
    let _a = launch(101, 4096).unwrap();
    let _b = spawn_task!(name = "early", priority = 101, stack = 4096, || {}).unwrap();
}
