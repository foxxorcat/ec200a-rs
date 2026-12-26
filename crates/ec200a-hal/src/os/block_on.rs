//! Zero-allocation `block_on`: drive any `Future` from a ThreadX thread.

use core::future::Future;
use core::pin::pin;
use core::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

use super::Semaphore;

/// Run `future` to completion on the calling ThreadX thread, blocking that
/// thread while the future is pending — **no heap allocation**.
///
/// Implementation: a stack-local [`Semaphore`] (initial count 0) is wrapped in
/// a hand-written [`RawWaker`]; `wake`/`wake_by_ref` release the semaphore;
/// the loop polls the future and then blocks in `Semaphore::wait_forever()`
/// until the waker fires.
///
/// Works with `embassy_time::Timer` when `ec200a-rt`'s `embassy` feature is
/// linked in the application: `Timer::poll` registers the waker with the time
/// driver. The executor's `next_deadline` takes each expired waker out of
/// the queue, restores IRQ state, then calls `wake` → semaphore release →
/// this thread re-polls and completes.
///
/// # Threading
/// * Callable from any ThreadX thread (including a background thread started
///   with [`super::Task::spawn`]).
/// * Other ThreadX threads and an embassy executor running on another thread
///   keep running while this thread blocks.
/// * Requires a waker source that fires before `block_on` returns (e.g. the
///   time driver / a ThreadX task).  A future that is pending with no waker
///   source blocks this thread forever.
///
/// # Waker lifetime contract
/// The `RawWaker` points at the stack-local semaphore; its `clone`/`wake`/
/// `wake_by_ref` are valid only until this call returns (`drop` is a no-op and
/// clones share the same pointer).  Supported futures (e.g. `embassy_time::
/// Timer`) must therefore not keep or wake a cloned waker after they have
/// completed.  Do not leak the waker or move the future to another executor.
///
/// # Panics
/// Panics if the local semaphore cannot be created (OS out of memory / called
/// from an invalid context).
pub fn block_on<F: Future>(future: F) -> F::Output {
    let sem = match Semaphore::new(0) {
        Ok(s) => s,
        Err(_) => panic!("ec200a_hal::os: block_on semaphore create failed"),
    };
    // SAFETY: the supported futures observe the lifetime contract above.
    unsafe { drive(&sem, future) }
}

/// Drive one future on a persistent worker. Use a dedicated, initially empty
/// semaphore with exactly one waiter. A timer or the network reactor can
/// retain a cloned waker after cancellation. A late release is safe and
/// merely causes a spurious poll on the next invocation.
pub fn block_on_static<F: Future>(sem: &'static Semaphore, future: F) -> F::Output {
    // SAFETY: the semaphore outlives every possible waker clone.
    unsafe { drive(sem, future) }
}

// SAFETY: sem must outlive all clones of the waker handed to the future.
unsafe fn drive<F: Future>(sem: &Semaphore, future: F) -> F::Output {
    let waker =
        unsafe { Waker::from_raw(RawWaker::new(sem as *const Semaphore as *const (), &VTABLE)) };
    let mut cx = Context::from_waker(&waker);
    let mut future = pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(out) => return out,
            Poll::Pending => {
                // Block until the waker releases the semaphore.  `wait_forever`
                // is called outside any critical section; it may sleep in the
                // OS (other threads keep running).
                let _ = sem.wait_forever();
            }
        }
    }
}

static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, wake, wake_by_ref, drop_waker);

unsafe fn clone(ptr: *const ()) -> RawWaker {
    RawWaker::new(ptr, &VTABLE)
}

unsafe fn wake(ptr: *const ()) {
    let sem = unsafe { &*(ptr as *const Semaphore) };
    let _ = sem.release();
}

unsafe fn wake_by_ref(ptr: *const ()) {
    let sem = unsafe { &*(ptr as *const Semaphore) };
    let _ = sem.release();
}

unsafe fn drop_waker(_ptr: *const ()) {}
