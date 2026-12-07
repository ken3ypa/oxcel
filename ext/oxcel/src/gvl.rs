use std::ffi::c_void;
use std::panic::{self, AssertUnwindSafe};

use magnus::{rb_sys::AsRawValue, Error, Ruby};

/// Checks for pending Ruby thread interrupts while holding the GVL.
pub fn check_ints(ruby: &Ruby) -> Result<(), Error> {
    magnus::rb_sys::protect(|| {
        // SAFETY: Called on a Ruby thread while holding the GVL; `protect` catches any
        // Ruby exception raised by pending interrupts without unwinding across Rust frames.
        unsafe { rb_sys::rb_thread_check_ints() };
        ruby.qnil().as_raw()
    })?;
    Ok(())
}

/// Runs a pure-Rust closure without holding Ruby's GVL (Global VM Lock).
///
/// Uses `rb_thread_call_without_gvl2` so Ruby never `longjmp`s across Rust stack frames
/// when a pending interrupt is present. If an interrupt prevented entering the GVL-free
/// region, the closure falls back to running inline so ownership and `Drop` remain sound.
///
/// Callers must guarantee that `f` does not touch any Ruby `Value` or invoke Ruby C APIs.
pub fn without_gvl<F, R>(f: F) -> R
where
    F: FnOnce() -> R + Send,
    R: Send,
{
    struct Payload<F, R> {
        func: Option<F>,
        result: Option<std::thread::Result<R>>,
    }

    unsafe extern "C" fn trampoline<F, R>(data: *mut c_void) -> *mut c_void
    where
        F: FnOnce() -> R + Send,
        R: Send,
    {
        // SAFETY: `data` was created from `&mut payload` in `without_gvl` and remains
        // exclusively borrowed on the caller's stack until `rb_thread_call_without_gvl2` returns.
        let payload = unsafe { &mut *(data.cast::<Payload<F, R>>()) };
        if let Some(func) = payload.func.take() {
            payload.result = Some(panic::catch_unwind(AssertUnwindSafe(func)));
        }
        std::ptr::null_mut()
    }

    let mut payload = Payload {
        func: Some(f),
        result: None,
    };

    // SAFETY: `trampoline` catches Rust panics before returning to C, `payload` lives
    // on this stack frame for the duration of the call, and callers guarantee `f`
    // does not touch Ruby values or Ruby C APIs while the GVL is released.
    unsafe {
        rb_sys::rb_thread_call_without_gvl2(
            Some(trampoline::<F, R>),
            (&mut payload as *mut Payload<F, R>).cast::<c_void>(),
            None,
            std::ptr::null_mut(),
        );
    }

    match payload.result {
        Some(Ok(val)) => val,
        Some(Err(err)) => panic::resume_unwind(err),
        None => {
            #[expect(
                clippy::expect_used,
                reason = "trampoline sets payload.result whenever it consumes payload.func"
            )]
            let func = payload
                .func
                .take()
                .expect("without_gvl closure missing after early return");
            func()
        }
    }
}

/// Checks for pending Ruby interrupts, then runs `f` without holding Ruby's GVL.
pub fn without_gvl_checked<F, R>(ruby: &Ruby, f: F) -> Result<R, Error>
where
    F: FnOnce() -> R + Send,
    R: Send,
{
    check_ints(ruby)?;
    Ok(without_gvl(f))
}
