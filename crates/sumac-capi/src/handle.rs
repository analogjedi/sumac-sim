/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What every handle has: a message, a guard against two uses at once, and
//! protection of the caller against panics.

use sumac::{Error, ErrorKind};
use std::any::Any;
use std::cell::UnsafeCell;
use std::ffi::{c_char, c_int, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};

pub const SUMAC_OK: c_int = 0;
pub const SUMAC_ERR_ARGUMENT: c_int = 1;
pub const SUMAC_ERR_NETLIST: c_int = 2;
pub const SUMAC_ERR_BUILD: c_int = 3;
pub const SUMAC_ERR_SOLVE: c_int = 4;
pub const SUMAC_ERR_IO: c_int = 5;
pub const SUMAC_ERR_STATE: c_int = 6;
pub const SUMAC_ERR_UNSUPPORTED: c_int = 7;
pub const SUMAC_ERR_INTERNAL: c_int = 8;
pub const SUMAC_ERR_CANCELLED: c_int = 9;

pub const SUMAC_API_VERSION_MAJOR: u32 = 0;
pub const SUMAC_API_VERSION_MINOR: u32 = 4;

/// `major * 1000 + minor` of the library in use.
#[no_mangle]
pub extern "C" fn sumac_api_version() -> u32 {
    SUMAC_API_VERSION_MAJOR * 1000 + SUMAC_API_VERSION_MINOR
}

pub(crate) fn status(kind: ErrorKind) -> c_int {
    match kind {
        ErrorKind::Argument => SUMAC_ERR_ARGUMENT,
        ErrorKind::Netlist => SUMAC_ERR_NETLIST,
        ErrorKind::Build => SUMAC_ERR_BUILD,
        ErrorKind::Solve => SUMAC_ERR_SOLVE,
        ErrorKind::Io => SUMAC_ERR_IO,
        ErrorKind::State => SUMAC_ERR_STATE,
        ErrorKind::Unsupported => SUMAC_ERR_UNSUPPORTED,
        ErrorKind::Cancelled => SUMAC_ERR_CANCELLED,
    }
}

/// What a handle of the C interface points to.
///
/// A callback, a signal handler or another thread may come with a handle that
/// is in use. So nothing but `busy` is touched before it is known to be free,
/// and there is never a unique reference to the whole.
pub struct Handle<T> {
    busy: AtomicBool,
    /// It is part of another object and goes with that one, so that freeing it does nothing.
    part: bool,
    status: UnsafeCell<Status>,
    body: UnsafeCell<T>,
}

#[derive(Default)]
struct Status {
    message: CString,
    /// A panic left the object in an unknown state.
    broken: bool,
}

impl<T> Handle<T> {
    fn new(body: T, part: bool) -> Handle<T> {
        Handle { busy: AtomicBool::new(false), part, status: UnsafeCell::default(), body: UnsafeCell::new(body) }
    }
    /// A new handle, to be freed with [`free`].
    pub(crate) fn make(body: T) -> *mut Handle<T> {
        Box::into_raw(Box::new(Handle::new(body, false)))
    }
    /// A handle that another object keeps.
    pub(crate) fn part(body: T) -> Handle<T> {
        Handle::new(body, true)
    }

    /// The right to use status and body, unless somebody has it.
    fn take(&self) -> Option<InUse<'_>> {
        // Made only by whoever has the right: dropping it gives the right back.
        if self.busy.swap(true, Ordering::Acquire) { None } else { Some(InUse(&self.busy)) }
    }
}

struct InUse<'a>(&'a AtomicBool);

impl Drop for InUse<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub(crate) fn text(s: impl Into<Vec<u8>>) -> CString {
    let mut bytes = s.into();
    bytes.retain(|&b| b != 0);
    CString::new(bytes).expect("zeros were removed")
}

pub(crate) fn panic_message(p: Box<dyn Any + Send>) -> String {
    let what = p
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown cause".into());
    format!("internal error: {what}")
}

/// Run `body` on the object behind `handle`, keeping the message of a failure.
pub(crate) unsafe fn call<T>(handle: *mut Handle<T>, body: impl FnOnce(&mut T) -> Result<(), Error>) -> c_int {
    let Some(h) = handle.as_ref() else { return SUMAC_ERR_ARGUMENT };
    // The message belongs to the call that is under way: see `message`.
    let Some(_in_use) = h.take() else { return SUMAC_ERR_STATE };
    let status = &mut *h.status.get();
    if status.broken {
        return SUMAC_ERR_STATE;
    }
    match catch_unwind(AssertUnwindSafe(|| body(&mut *h.body.get()))) {
        Ok(Ok(())) => SUMAC_OK,
        Ok(Err(e)) => {
            status.message = text(e.to_string());
            self::status(e.kind)
        }
        Err(p) => {
            status.message = text(panic_message(p));
            status.broken = true;
            SUMAC_ERR_INTERNAL
        }
    }
}

pub(crate) unsafe fn message<T>(handle: *const Handle<T>) -> *const c_char {
    let Some(h) = handle.as_ref() else {
        // Without a handle this may be the only thing that has gone wrong so far.
        return sumac_num::processor::check().err().unwrap_or(c"null handle").as_ptr();
    };
    match h.take() {
        Some(_in_use) => (*h.status.get()).message.as_ptr(),
        None => c"this object cannot be used while a call on it is running".as_ptr(),
    }
}

/// Free a handle. One that is in use stays: the call under way still needs it. So does one that
/// belongs to another object.
pub(crate) unsafe fn free<T>(handle: *mut Handle<T>) {
    if let Some(in_use) = handle.as_ref().filter(|h| !h.part).and_then(Handle::take) {
        std::mem::forget(in_use);
        // A panic while dropping must not reach C either.
        let _ = catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(handle))));
    }
}

pub(crate) fn argument(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Argument, message)
}

pub(crate) unsafe fn string<'a>(p: *const c_char, what: &str) -> Result<&'a str, Error> {
    if p.is_null() {
        return Err(argument(format!("{what} is a null pointer")));
    }
    CStr::from_ptr(p).to_str().map_err(|_| argument(format!("{what} is not valid UTF-8")))
}

pub(crate) unsafe fn out<'a, T>(p: *mut T, what: &str) -> Result<&'a mut T, Error> {
    p.as_mut().ok_or_else(|| argument(format!("{what} is a null pointer")))
}

/// A C array of `n` items; `n` may be zero with a null pointer.
pub(crate) unsafe fn array<'a, T>(p: *const T, n: usize, what: &str) -> Result<&'a [T], Error> {
    match (p.is_null(), n) {
        (_, 0) => Ok(&[]),
        (true, _) => Err(argument(format!("{what} is a null pointer"))),
        // Typically a negative number converted to size_t.
        (false, _) if n > isize::MAX as usize / size_of::<T>().max(1) => {
            Err(argument(format!("{what}: {n} is not a possible length")))
        }
        (false, _) => Ok(std::slice::from_raw_parts(p, n)),
    }
}
