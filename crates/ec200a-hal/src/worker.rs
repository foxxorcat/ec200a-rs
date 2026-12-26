//! Single ThreadX offload worker shared by asynchronous SPI and I2C drivers.
//!
//! The worker has no polling loop: after each job it blocks in
//! `Semaphore::wait_forever()`.  A job owns only static storage, never a pointer
//! into the caller's stack.  This is important for `with_timeout` and other
//! cancellation paths: dropping a future cannot leave the worker writing a
//! dead future's buffers.  The completion future copies the static RX buffer
//! back to the caller only while that future is still alive.
//!
//! Job ownership is generation-checked.  A `DONE` result is retired only by
//! the future that owns that generation (or by the worker when that future
//! was cancelled).  A new submitter can never recycle another job's DONE
//! slot, so timeout cancellation cannot overwrite a live static transfer.

use core::cell::UnsafeCell;
use core::future::Future;
use core::mem::MaybeUninit;
use core::pin::Pin;
use core::ptr::{null, null_mut};
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use core::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

use ec200a_sys::ffi;
use embassy_sync::waitqueue::AtomicWaker;

use crate::os::{Semaphore, Task};
use crate::periph::Error;

const BUF: usize = 256;
const STACK: u32 = 0x3000;
const PRIO: u32 = 101; // below rust_main (100)

const IDLE: u8 = 0;
const PENDING: u8 = 1;
const BUSY: u8 = 2;
const DONE: u8 = 3;
const STARTING: u8 = 4;
const ABANDONED: u8 = 5;

const SPI_READ: u8 = 1;
const SPI_WRITE: u8 = 2;
const SPI_XFER: u8 = 3;
const I2C_WRITE: u8 = 4;
const I2C_READ: u8 = 5;
const I2C_WRITE_READ: u8 = 6;

struct Job {
    kind: u8,
    port: u32,
    addr: u32,
    cmd_len: u32,
    len: u32,
    result: i32,
    tx: [u8; BUF],
    rx: [u8; BUF],
}

impl Job {
    const fn new() -> Self {
        Self {
            kind: 0,
            port: 0,
            addr: 0,
            cmd_len: 0,
            len: 0,
            result: 0,
            tx: [0; BUF],
            rx: [0; BUF],
        }
    }
}

struct JobCell(UnsafeCell<Job>);
// SAFETY: the producer writes JOB before PENDING; the worker reads it only
// after acquiring PENDING and writes result before DONE.  The completion
// future reads result/RX only after DONE.  No other mutable access is made.
unsafe impl Sync for JobCell {}
static JOB: JobCell = JobCell(UnsafeCell::new(Job::new()));
static STATE: AtomicU8 = AtomicU8::new(IDLE);
static GENERATION: AtomicU32 = AtomicU32::new(0);
static ACTIVE_GENERATION: AtomicU32 = AtomicU32::new(0);
static DONE_WAKER: AtomicWaker = AtomicWaker::new();
static BUSY_WAKER: AtomicWaker = AtomicWaker::new();

unsafe fn noop_clone(_: *const ()) -> RawWaker {
    RawWaker::new(null(), &NOOP_VTABLE)
}
unsafe fn noop(_: *const ()) {}
static NOOP_VTABLE: RawWakerVTable = RawWakerVTable::new(noop_clone, noop, noop, noop);
fn noop_waker() -> Waker {
    // SAFETY: static no-op vtable; used to retire wakers on cancellation.
    unsafe { Waker::from_raw(RawWaker::new(null(), &NOOP_VTABLE)) }
}

struct SemCell(UnsafeCell<MaybeUninit<Semaphore>>);
// SAFETY: initialized by the claim winner before READY; read-only afterwards.
unsafe impl Sync for SemCell {}
static SEM: SemCell = SemCell(UnsafeCell::new(MaybeUninit::uninit()));
static READY: AtomicBool = AtomicBool::new(false);
static CLAIM: AtomicBool = AtomicBool::new(false);

fn sem() -> &'static Semaphore {
    // SAFETY: READY is set after the semaphore has been written.
    unsafe { (*SEM.0.get()).assume_init_ref() }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn offload_worker_entry(_arg: usize) {
    // The worker owns JOB while BUSY; all raw FFI calls are confined to this
    // explicitly unsafe ThreadX entry shim.
    unsafe {
        loop {
            // This is the only idle wait: no timer, no busy polling.
            if sem().wait_forever().is_err() {
                // An OS error should not turn into a hot loop either.
                let _ = Task::sleep_ms(5);
                continue;
            }
            if STATE.load(Ordering::Acquire) != PENDING {
                continue;
            }
            STATE.store(BUSY, Ordering::Release);
            let job = &mut *JOB.0.get();
            let kind = job.kind;
            let port = job.port;
            let addr = job.addr;
            let cmd_len = job.cmd_len;
            let len = job.len;
            let tx = job.tx.as_ptr();
            let rx = job.rx.as_mut_ptr();
            let rc = match kind {
                SPI_READ => ffi::ql_spi_read(port, rx, len),
                SPI_WRITE => ffi::ql_spi_write(port, tx, len),
                SPI_XFER => ffi::ql_spi_write_read(port, rx, tx, len),
                I2C_WRITE => ffi::ql_i2c_write_ext(port, addr, null(), 0, tx, len),
                I2C_READ => ffi::ql_i2c_read_ext_delay(port, addr, null(), 0, rx, len, 0),
                I2C_WRITE_READ => ffi::ql_i2c_read_ext_delay(port, addr, tx, cmd_len, rx, len, 0),
                _ => -22,
            };
            job.result = rc;
            // The result is visible before the state transition.  Only the
            // completion future (or an explicit ABANDONED transition below)
            // may reclaim this slot; the worker never steals a live future's
            // DONE result.
            if STATE.load(Ordering::Acquire) == BUSY {
                STATE.store(DONE, Ordering::Release);
            } else {
                // A cancellation raced with the FFI call.  The job has now
                // actually completed, so only the worker may reclaim it.
                STATE.store(IDLE, Ordering::Release);
                BUSY_WAKER.wake();
            }
            DONE_WAKER.wake();
        }
    }
}

fn ensure_worker() -> Result<(), Error> {
    if READY.load(Ordering::Acquire) {
        return Ok(());
    }
    if CLAIM
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        let s = match Semaphore::new(0) {
            Ok(s) => s,
            Err(e) => {
                CLAIM.store(false, Ordering::Release);
                return Err(Error(e.code()));
            }
        };
        unsafe { (*SEM.0.get()).write(s) };
        // Do not publish READY until the worker has actually been created.
        match Task::spawn(offload_worker_entry, 0, STACK, PRIO, b"periph_async\0") {
            Ok(t) => {
                core::mem::forget(t);
                READY.store(true, Ordering::Release);
                Ok(())
            }
            Err(e) => {
                CLAIM.store(false, Ordering::Release);
                Err(Error(e.code()))
            }
        }
    } else {
        // A claim loser cannot wait for a worker that failed to initialize.
        if !READY.load(Ordering::Acquire) {
            return Err(Error(-16));
        }
        Ok(())
    }
}

/// Completion future.  Its raw output pointer is used only during `poll`, never
/// by the worker, so cancellation is memory-safe.
pub(crate) struct WorkerFuture {
    out: *mut u8,
    len: usize,
    copy_rx: bool,
    generation: u32,
    completed: bool,
}

impl WorkerFuture {
    fn cancel(&mut self) {
        // A DONE result can be reclaimed only by its owner.  For a running
        // job, mark ABANDONED; the worker will finish the blocking FFI and
        // then reclaim the slot.  No submitter can touch it before then.
        let state = STATE.load(Ordering::Acquire);
        match state {
            DONE => {
                STATE.store(IDLE, Ordering::Release);
                BUSY_WAKER.wake();
            }
            PENDING | BUSY => {
                STATE.store(ABANDONED, Ordering::Release);
            }
            STARTING => {
                // Submission is synchronous: this state can only be observed
                // by this future on the same executor thread.  A cancelled
                // STARTING job has not been published to the worker yet, so
                // reclaim it directly.
                STATE.store(IDLE, Ordering::Release);
                BUSY_WAKER.wake();
            }
            _ => {}
        }
    }
}

impl Future for WorkerFuture {
    type Output = Result<(), Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if STATE.load(Ordering::Acquire) != DONE {
            DONE_WAKER.register(cx.waker());
            if STATE.load(Ordering::Acquire) != DONE {
                return Poll::Pending;
            }
        }
        if ACTIVE_GENERATION.load(Ordering::Acquire) != this.generation {
            return Poll::Ready(Err(Error(-110)));
        }
        let job = unsafe { &*JOB.0.get() };
        if this.copy_rx && this.len != 0 {
            // The job length is always the chunk length submitted with this
            // future.  Do not read beyond either static buffer or the caller's
            // slice.
            let n = this.len.min(BUF).min(job.len as usize);
            unsafe { core::ptr::copy_nonoverlapping(job.rx.as_ptr(), this.out, n) };
        }
        let rc = job.result;
        this.completed = true;
        STATE.store(IDLE, Ordering::Release);
        BUSY_WAKER.wake();
        Poll::Ready(Error::check(rc))
    }
}

impl Drop for WorkerFuture {
    fn drop(&mut self) {
        // AtomicWaker retains registrations.  Do not let a cancelled timeout
        // leave a waker pointing at a completed block_on stack frame.
        DONE_WAKER.register(&noop_waker());
        if !self.completed {
            self.cancel();
        }
    }
}

struct BusyFuture;

impl Future for BusyFuture {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let state = STATE.load(Ordering::Acquire);
        if state == IDLE {
            return Poll::Ready(());
        }
        BUSY_WAKER.register(cx.waker());
        let state = STATE.load(Ordering::Acquire);
        if state == IDLE {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

impl Drop for BusyFuture {
    fn drop(&mut self) {
        BUSY_WAKER.register(&noop_waker());
    }
}

#[allow(clippy::too_many_arguments)]
fn try_start(
    kind: u8,
    port: u32,
    addr: u32,
    cmd: &[u8],
    data: &[u8],
    out: *mut u8,
    out_len: usize,
    copy_rx: bool,
) -> Result<Option<WorkerFuture>, Error> {
    ensure_worker()?;
    if data.len() > BUF || cmd.len() > BUF || out_len > BUF {
        return Err(Error(-22));
    }
    // Only an actually reclaimed IDLE job may be replaced.  In particular,
    // DONE still belongs to its completion future until that future is
    // consumed or dropped; this prevents stale-result and buffer races.
    if STATE.load(Ordering::Acquire) != IDLE {
        return Ok(None);
    }
    if STATE
        .compare_exchange(IDLE, STARTING, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(None);
    }
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    ACTIVE_GENERATION.store(generation, Ordering::Release);
    let job = unsafe { &mut *JOB.0.get() };
    job.kind = kind;
    job.port = port;
    job.addr = addr;
    job.cmd_len = cmd.len() as u32;
    job.len = if copy_rx {
        out_len as u32
    } else {
        data.len() as u32
    };
    job.result = 0;
    if !cmd.is_empty() {
        job.tx[..cmd.len()].copy_from_slice(cmd);
    }
    if !data.is_empty() {
        job.tx[..data.len()].copy_from_slice(data);
    }
    STATE.store(PENDING, Ordering::Release);
    if let Err(e) = sem().release() {
        STATE.store(IDLE, Ordering::Release);
        BUSY_WAKER.wake();
        return Err(Error(e.code()));
    }
    Ok(Some(WorkerFuture {
        out,
        len: out_len,
        copy_rx,
        generation,
        completed: false,
    }))
}

#[allow(clippy::too_many_arguments)]
async fn start(
    kind: u8,
    port: u32,
    addr: u32,
    cmd: &[u8],
    data: &[u8],
    out: *mut u8,
    out_len: usize,
    copy_rx: bool,
) -> Result<WorkerFuture, Error> {
    loop {
        if let Some(f) = try_start(kind, port, addr, cmd, data, out, out_len, copy_rx)? {
            return Ok(f);
        }
        BusyFuture.await;
    }
}

pub(crate) async fn spi_read(port: u32, out: &mut [u8]) -> Result<(), Error> {
    for chunk in out.chunks_mut(BUF) {
        let n = chunk.len();
        start(SPI_READ, port, 0, &[], &[], chunk.as_mut_ptr(), n, true)
            .await?
            .await?;
    }
    Ok(())
}

pub(crate) async fn spi_write(port: u32, data: &[u8]) -> Result<(), Error> {
    for chunk in data.chunks(BUF) {
        start(SPI_WRITE, port, 0, &[], chunk, null_mut(), 0, false)
            .await?
            .await?;
    }
    Ok(())
}

pub(crate) async fn spi_transfer(port: u32, read: &mut [u8], write: &[u8]) -> Result<(), Error> {
    let common = read.len().min(write.len());
    for (r, w) in read[..common]
        .chunks_mut(BUF)
        .zip(write[..common].chunks(BUF))
    {
        let n = r.len();
        start(SPI_XFER, port, 0, &[], w, r.as_mut_ptr(), n, true)
            .await?
            .await?;
    }
    if read.len() > common {
        spi_read(port, &mut read[common..]).await?;
    } else if write.len() > common {
        spi_write(port, &write[common..]).await?;
    }
    Ok(())
}

pub(crate) async fn spi_transfer_in_place(port: u32, words: &mut [u8]) -> Result<(), Error> {
    for chunk in words.chunks_mut(BUF) {
        let n = chunk.len();
        let mut tx = [0u8; BUF];
        tx[..n].copy_from_slice(chunk);
        start(
            SPI_XFER,
            port,
            0,
            &[],
            &tx[..n],
            chunk.as_mut_ptr(),
            n,
            true,
        )
        .await?
        .await?;
    }
    Ok(())
}

pub(crate) async fn i2c_write(port: u32, addr: u8, data: &[u8]) -> Result<(), Error> {
    if data.len() > BUF {
        return Err(Error(-22));
    }
    // OSLO's write_ext computes total_len - 1 before accessing data.  A
    // zero-length write must not reach that path.
    if data.is_empty() {
        return Err(Error(-22));
    }
    start(
        I2C_WRITE,
        port,
        addr as u32,
        &[],
        data,
        null_mut(),
        0,
        false,
    )
    .await?
    .await
}

pub(crate) async fn i2c_read(port: u32, addr: u8, out: &mut [u8]) -> Result<(), Error> {
    if out.len() > BUF {
        return Err(Error(-22));
    }
    let n = out.len();
    start(
        I2C_READ,
        port,
        addr as u32,
        &[],
        &[],
        out.as_mut_ptr(),
        n,
        true,
    )
    .await?
    .await
}

pub(crate) async fn i2c_write_read(
    port: u32,
    addr: u8,
    write: &[u8],
    read: &mut [u8],
) -> Result<(), Error> {
    if write.len() > BUF || read.len() > BUF {
        return Err(Error(-22));
    }
    let n = read.len();
    start(
        I2C_WRITE_READ,
        port,
        addr as u32,
        write,
        &[],
        read.as_mut_ptr(),
        n,
        true,
    )
    .await?
    .await
}
