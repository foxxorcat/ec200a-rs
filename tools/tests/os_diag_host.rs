//! Run the real scanner and counter validation over synthetic ThreadX memory.
#![forbid(unsafe_code)]
extern crate self as ec200a_sys;
#[path = "../../crates/ec200a-sys/src/addr.rs"]
pub mod addr;
#[path = "../../crates/ec200a-hal/src/os_diag.rs"]
pub mod os_diag;

use addr::os_diag as abi;
use os_diag::{
    Error, HeapStats, TaskInfo, current_task_info, current_task_stack_stats, heap_stats,
};
use std::{cell::RefCell, collections::HashMap};

const TCB: usize = abi::POOL + 0x1000;
const BOTTOM: usize = abi::POOL + 0x2000;
const TOTAL: u32 = (abi::POOL_END - abi::POOL) as u32;

struct Mock {
    words: HashMap<usize, u32>,
    cpsr: u32,
    sp: usize,
    touched: usize,
    reads: usize,
    race: bool,
}

impl Mock {
    fn new() -> Self {
        let mut words: HashMap<_, _> = abi::TASK_PROBES
            .iter()
            .chain(abi::HEAP_PROBES)
            .copied()
            .collect();
        // No name, saved SP, ring pointers or other TCB are mapped.
        words.extend([
            (abi::CURRENT, TCB as u32),
            (abi::CREATED_COUNT, 187),
            (abi::SYSTEM_STATE, 0),
            (TCB, abi::THREAD_ID),
            (TCB + 4, 17),
            (TCB + 0x0c, BOTTOM as u32),
            (TCB + 0x10, BOTTOM as u32 + 4095),
            (TCB + 0x14, 4096),
            (TCB + 0x2c, 103),
            (TCB + 0x30, 0),
            (TCB + 0x44, 0x0733_0061),
            (abi::ACTIVE_POOL, abi::POOL as u32),
            (abi::POOL_HANDLE, abi::POOL as u32),
            (abi::POOL, abi::POOL_ID),
            (abi::POOL + 0x72c, TOTAL),
            (abi::POOL + 0x730, 1_777_500),
            (abi::POOL + 0x734, 1_969_692),
        ]);
        Self {
            words,
            cpsr: 0x53,
            sp: BOTTOM + 3904,
            touched: 3201,
            reads: 0,
            race: false,
        }
    }
}
thread_local! { static STATE: RefCell<Mock> = RefCell::new(Mock::new()); }

mod raw {
    use super::*;
    pub fn cpsr() -> u32 {
        STATE.with_borrow(|m| m.cpsr)
    }
    pub fn sp() -> usize {
        STATE.with_borrow(|m| m.sp)
    }
    pub fn word(a: usize) -> u32 {
        assert!(a.is_multiple_of(4));
        STATE.with_borrow_mut(|m| {
            let value = m.words[&a];
            if a == abi::POOL + 0x730 && m.race {
                m.words.insert(a, value + 1);
            }
            value
        })
    }
    pub fn stack_word(a: usize) -> u32 {
        STATE.with_borrow_mut(|m| {
            assert_eq!(a, BOTTOM + 4 * m.reads);
            assert!(a + 4 <= m.sp);
            m.reads += 1;
            let mut word = [0xef; 4];
            if (a..a + 4).contains(&(BOTTOM + m.touched)) {
                word[m.touched % 4] = 0x6f; // first difference at bit 7
            }
            u32::from_le_bytes(word)
        })
    }
}

fn change(a: usize, value: u32) {
    STATE.with_borrow_mut(|m| {
        *m = Mock::new();
        m.words.insert(a, value);
    });
}

#[test]
fn scalar_sample_uses_live_sp_without_scanning_or_following_links() {
    assert_eq!(
        current_task_info(),
        Ok(TaskInfo {
            priority: 103,
            state: 0,
            run_count: 17,
            entry: 0x0733_0061,
            stack_size: 4096,
            current_used: 192,
            created_count: 187
        })
    );
    assert_eq!(STATE.with_borrow(|m| m.reads), 0);
}

#[test]
fn exact_prefix_in_each_lane_ignores_later_fill() {
    for touched in [1, 2, 3, 4, 311, 3201, 3903] {
        STATE.with_borrow_mut(|m| {
            m.touched = touched;
            m.reads = 0;
        });
        let s = current_task_stack_stats().unwrap();
        assert!(s.measured());
        assert_eq!((s.stack_size, s.current_used), (4096, 192));
        assert_eq!(s.free_bytes, Some(touched as u32));
        assert_eq!(s.peak_used, Some(4096 - touched as u32));
        assert_eq!(STATE.with_borrow(|m| m.reads), touched / 4 + 1);
    }
}

#[test]
fn exhausted_unchanged_or_oversized_yields_no_watermark() {
    for (size, sp_offset, touched, reads) in [
        (4096, 3904, 0, 1),
        (4096, 3904, 3904, 976),
        (4096, 0, 0, 0),
        (65536, 65532, 65531, 16383),
        (65540, 65536, 4096, 0),
    ] {
        STATE.with_borrow_mut(|m| {
            m.words.insert(TCB + 0x10, BOTTOM as u32 + size - 1);
            m.words.insert(TCB + 0x14, size);
            m.sp = BOTTOM + sp_offset;
            m.touched = touched;
            m.reads = 0;
        });
        let s = current_task_stack_stats().unwrap();
        assert_eq!(
            (s.stack_size, s.current_used),
            (size, size - sp_offset as u32)
        );
        assert_eq!(STATE.with_borrow(|m| m.reads), reads);
        if size == 65536 {
            assert_eq!(s.peak_used, Some(5));
        } else {
            assert!(!s.measured());
            assert_eq!((s.peak_used, s.free_bytes), (None, None));
        }
    }
}

#[test]
fn firmware_and_context_fail_closed() {
    for &(a, v) in abi::TASK_PROBES {
        change(a, v ^ 1);
        assert_eq!(current_task_info(), Err(Error::FirmwareMismatch));
        assert_eq!(current_task_stack_stats(), Err(Error::FirmwareMismatch));
        assert_eq!(heap_stats(), Err(Error::FirmwareMismatch));
    }
    for &(a, v) in abi::HEAP_PROBES {
        change(a, v ^ 1);
        assert_eq!(heap_stats(), Err(Error::FirmwareMismatch));
    }
    for (a, value) in [
        (abi::SYSTEM_STATE, 1),
        (abi::CURRENT, 0),
        (TCB + 0x2c, 2),
        (TCB + 0x2c, 256),
        (TCB + 0x30, 3),
    ] {
        change(a, value);
        assert_eq!(current_task_stack_stats(), Err(Error::WrongContext));
        assert_eq!(heap_stats(), Err(Error::WrongContext));
    }
    for cpsr in [0x93, 0x12, 0x10, 0x1f] {
        STATE.with_borrow_mut(|m| {
            m.cpsr = cpsr;
            m.words.clear();
        });
        assert_eq!(current_task_info(), Err(Error::WrongContext));
        assert_eq!(heap_stats(), Err(Error::WrongContext));
    }
}

#[test]
fn invalid_tcb_stack_and_sp_rejected_before_first_scan() {
    for (a, v) in [
        (abi::CURRENT, TCB as u32 + 1),
        (abi::CURRENT, u32::MAX - 3),
        (abi::CURRENT, addr::LOAD_BASE as u32 - 4),
        (TCB, 0),
        (TCB + 0x0c, 0),
        (TCB + 0x0c, u32::MAX - 3),
        (TCB + 0x0c, BOTTOM as u32 + 2),
        (TCB + 0x10, BOTTOM as u32 + 4096),
        (TCB + 0x14, 0),
        (TCB + 0x14, 195),
        (TCB + 0x14, u32::MAX - 3),
    ] {
        change(a, v);
        assert_eq!(current_task_stack_stats(), Err(Error::InvalidTask));
    }
    change(TCB + 0x0c, TCB as u32);
    STATE.with_borrow_mut(|m| {
        m.words.insert(TCB + 0x10, TCB as u32 + 4095);
        m.sp = TCB + 4000;
    });
    assert_eq!(current_task_info(), Err(Error::InvalidTask));
    for sp in [BOTTOM - 4, BOTTOM + 2, BOTTOM + 4096, usize::MAX] {
        STATE.with_borrow_mut(|m| {
            *m = Mock::new();
            m.sp = sp;
        });
        assert_eq!(current_task_stack_stats(), Err(Error::InvalidTask));
        assert_eq!(STATE.with_borrow(|m| m.reads), 0);
    }
}

#[test]
fn shared_heap_checks_pool_identity_and_sample_consistency() {
    assert_eq!(
        heap_stats(),
        Ok(HeapStats {
            total_bytes: 3_518_460,
            used_bytes: 1_777_500,
            free_bytes: 1_740_960,
            peak_used: 1_969_692,
            min_free_bytes: 1_548_768
        })
    );
    for (a, v) in [
        (abi::POOL_HANDLE, 0),
        (abi::ACTIVE_POOL, u32::MAX),
        (abi::POOL, 0),
        (abi::POOL + 0x72c, TOTAL - 4),
        (abi::POOL + 0x730, 2_000_000),
        (abi::POOL + 0x734, TOTAL + 1),
    ] {
        change(a, v);
        assert_eq!(heap_stats(), Err(Error::InvalidHeap));
    }
    change(abi::POOL + 0x734, TOTAL);
    STATE.with_borrow_mut(|m| {
        m.words.insert(abi::POOL + 0x730, TOTAL);
    });
    assert_eq!(heap_stats().unwrap().free_bytes, 0);
    STATE.with_borrow_mut(|m| {
        *m = Mock::new();
        m.race = true;
    });
    assert_eq!(heap_stats(), Err(Error::InvalidHeap));
}
