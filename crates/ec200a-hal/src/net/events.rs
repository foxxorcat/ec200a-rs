//! BETA0905 process-wide, single-consumer modem notifications.
//! PDP can enter with OSLO locks held. Never call back into the modem here.
//! NW has a 1 KiB callback stack. Copy only initialized fields before return.

#[cfg(feature = "embassy")]
use crate::waker::WakerSlot;
use core::cell::Cell;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, Ordering};
use ec200a_sys::ffi;
use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Storage {
    Ordinary { kind: u8, storage: u8 },
    Volte([u8; 4]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Event {
    Pdp {
        cid: u32,
        status: i32,
    },
    /// Event 1 voice, 2 packet registration. Keep raw registration and RAT codes.
    Network {
        event: u32,
        state: u8,
        lac: u32,
        cid: u32,
        rat: u8,
    },
    /// 1 inserted, 2 removed. Does not indicate SIM readiness.
    Sim {
        flag: u32,
    },
    /// Both index conventions are preserved. Never derive a delete request from this.
    Sms {
        event: u32,
        storage: Storage,
        index: u16,
    },
}

impl Storage {
    /// Arrival storage label. This does not select or change CPMS.
    pub fn name(self) -> Option<&'static str> {
        match self {
            Self::Ordinary { storage: 1, .. } | Self::Volte([b'M', b'E', ..]) => Some("ME"),
            Self::Ordinary { storage: 2, .. } | Self::Volte([b'M', b'T', ..]) => Some("MT"),
            Self::Ordinary { storage: 3, .. } | Self::Volte([b'S', b'M', ..]) => Some("SM"),
            _ => None,
        }
    }
}

/// Owned callback metadata. The index is copied verbatim, including the
/// distinct 0x1003 and 0x1005 conventions. No message is fetched or deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmsArrival {
    pub event: u32,
    pub storage: Storage,
    pub index: u16,
}

impl SmsArrival {
    /// Candidate zero-based index only for the ordinary ME notification
    /// observed on BETA0905. Check that the CPMS read store is still ME
    /// before an explicit read. Never use an arrival to authorize a deletion.
    pub fn me_index(self) -> Option<u16> {
        match (self.event, self.storage) {
            (
                0x1003,
                Storage::Ordinary {
                    kind: 0,
                    storage: 1,
                },
            ) if self.index != u16::MAX => Some(self.index),
            _ => None,
        }
    }
}

impl Event {
    /// Extract both ordinary and VoLTE arrivals without issuing a modem call.
    pub fn sms_arrival(self) -> Option<SmsArrival> {
        match self {
            Self::Sms {
                event,
                storage,
                index,
            } => Some(SmsArrival {
                event,
                storage,
                index,
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    pub pdp: u32,
    pub network: u32,
    pub sim: u32,
    pub sms: u32,
    pub dropped: u32,
}

const CAP: usize = 32;
struct Ring {
    slots: [Cell<Event>; CAP],
    retained: Cell<usize>,
    end: Cell<usize>,
    pending: Cell<usize>,
    counts: [Cell<u32>; 4],
    dropped: Cell<u32>,
}
static RING: Mutex<CriticalSectionRawMutex, Ring> = Mutex::new(Ring {
    // Keep the entire ring in BSS. A nonzero Option::None discriminant would
    // introduce initialized .data, which the BETA0905 startup ABI forbids.
    slots: [const { Cell::new(Event::Pdp { cid: 0, status: 0 }) }; CAP],
    retained: Cell::new(0),
    end: Cell::new(0),
    pending: Cell::new(0),
    counts: [const { Cell::new(0) }; 4],
    dropped: Cell::new(0),
});
#[cfg(feature = "embassy")]
static WAITER: WakerSlot = WakerSlot::new();

#[inline(never)]
fn enqueue(event: Event) {
    RING.lock(|ring| {
        let index = match event {
            Event::Pdp { .. } => 0,
            Event::Network { .. } => 1,
            Event::Sim { .. } => 2,
            Event::Sms { .. } => 3,
        };
        let counter = &ring.counts[index];
        counter.set(counter.get().wrapping_add(1));
        let pending = ring.pending.get();
        if pending == CAP {
            ring.dropped.set(ring.dropped.get().wrapping_add(1));
        } else {
            ring.pending.set(pending + 1);
        }
        let end = ring.end.get();
        ring.slots[end % CAP].set(event);
        ring.end.set((end + 1) % CAP);
        ring.retained.set((ring.retained.get() + 1).min(CAP));
    });
    #[cfg(feature = "embassy")]
    WAITER.wake();
}

// Stable symbols for the IRQ / callback reachability checks in check_image.py.
#[unsafe(no_mangle)]
unsafe extern "C" fn ec200a_pdp_event(cid: u32, status: i32) {
    enqueue(Event::Pdp { cid, status });
}
#[unsafe(no_mangle)]
unsafe extern "C" fn ec200a_sim_event(flag: u32, _: *mut u8) {
    enqueue(Event::Sim { flag });
}
#[unsafe(no_mangle)]
unsafe extern "C" fn ec200a_nw_event(event: u32, data: *const u8, len: u32, _: *mut u8) {
    if matches!(event, 1 | 2) && len == 24 && !data.is_null() {
        // SAFETY: #190 lends a 24-byte registration record only for this call.
        unsafe {
            enqueue(Event::Network {
                event,
                state: data.read(),
                lac: data.add(4).cast::<u32>().read_unaligned(),
                cid: data.add(8).cast::<u32>().read_unaligned(),
                rat: data.add(12).read(),
            });
        }
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn ec200a_sms_event(event: u32, data: *const u8, len: u32, _: *mut u8) {
    if data.is_null() {
        return;
    }
    // SAFETY: #226 gives us these two distinct packed layouts until return.
    let (storage, index) = unsafe {
        match (event, len) {
            (0x1003, 4) => (
                Storage::Ordinary {
                    kind: data.read(),
                    storage: data.add(1).read(),
                },
                data.add(2).cast::<u16>().read_unaligned(),
            ),
            (0x1005, 6) => (
                Storage::Volte(data.cast::<[u8; 4]>().read()),
                data.add(4).cast::<u16>().read_unaligned(),
            ),
            _ => return,
        }
    };
    enqueue(Event::Sms {
        event,
        storage,
        index,
    });
}

/// The four OSLO slots have no synchronized unregister. Take once per boot.
/// Dropping the handle never invalidates callback state.
pub struct Events {
    results: [i32; 4],
}
impl Events {
    /// Install observers only. Does not call the dialer or set asynchronous PDP mode.
    pub fn register() -> Option<Self> {
        static TAKEN: AtomicBool = AtomicBool::new(false);
        if TAKEN.swap(true, Ordering::AcqRel) {
            return None;
        }
        // SAFETY: all four callbacks and the ring are static. No borrowed context.
        let results = unsafe {
            [
                ffi::ql_wan_start(ec200a_pdp_event),
                ffi::ql_nw_add_event_handler(ec200a_nw_event, null_mut()),
                ffi::ql_sim_add_event_handler(ec200a_sim_event, null_mut()),
                ffi::ql_sms_add_event_handler(ec200a_sms_event, null_mut()),
            ]
        };
        Some(Self { results })
    }
    /// Registration return codes in PDP, NW, SIM, SMS order. Zero means success.
    pub fn registration(&self) -> [i32; 4] {
        self.results
    }
    pub fn counts() -> Counts {
        RING.lock(|ring| Counts {
            pdp: ring.counts[0].get(),
            network: ring.counts[1].get(),
            sim: ring.counts[2].get(),
            sms: ring.counts[3].get(),
            dropped: ring.dropped.get(),
        })
    }
    /// Non-consuming live history (0 = newest), also available after draining.
    pub fn recent(age: usize) -> Option<Event> {
        RING.lock(|ring| {
            (age < ring.retained.get())
                .then(|| ring.slots[(ring.end.get() + CAP - 1 - age) % CAP].get())
        })
    }
    /// FIFO. Overflow evicts the oldest entry and increments Counts::dropped.
    pub fn try_recv_event(&mut self) -> Option<Event> {
        RING.lock(|ring| {
            let n = ring.pending.get();
            if n == 0 {
                return None;
            }
            ring.pending.set(n - 1);
            Some(ring.slots[(ring.end.get() + CAP - n) % CAP].get())
        })
    }
    /// Use a task waker that schedules deferred execution (e.g. Embassy).
    #[cfg(feature = "embassy")]
    pub async fn next_event(&mut self) -> Event {
        use core::task::Poll;
        struct Clear;
        impl Drop for Clear {
            fn drop(&mut self) {
                WAITER.clear();
            }
        }
        let _guard = Clear;
        core::future::poll_fn(|cx| {
            if let Some(event) = self.try_recv_event() {
                return Poll::Ready(event);
            }
            WAITER.register(cx.waker());
            self.try_recv_event().map_or(Poll::Pending, Poll::Ready)
        })
        .await
    }
}
