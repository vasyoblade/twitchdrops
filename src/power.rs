//! macOS idle-sleep assertion scoped to a running Drops session on external power.
use std::{
    ffi::{c_char, c_void},
    ptr,
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Off,
    Active,
    Battery,
    Error,
}

#[derive(Default)]
pub struct Power {
    enabled: bool,
    status: Arc<Mutex<Status>>,
    worker: Option<(mpsc::Sender<()>, JoinHandle<()>)>,
}

impl Power {
    pub fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if !enabled {
            if let Some((stop, worker)) = self.worker.take() {
                drop(stop);
                // The assertion has been released by the time Stop returns.
                let _ = worker.join();
            }
            *self.status.lock().unwrap() = Status::Off;
            return;
        }

        // The UI may be minimized and the network worker may wait several
        // minutes between inventory requests. Neither should delay unplugging.
        let (stop, rx) = mpsc::channel();
        let status = self.status.clone();
        let worker = thread::Builder::new()
            .name("drops-power".into())
            .spawn(move || {
                let mut assertion = None;
                loop {
                    // SAFETY: IOKit takes no arguments and returns a CFTimeInterval.
                    let remaining = unsafe { IOPSGetTimeRemainingEstimate() };
                    let next = reconcile(&mut assertion, remaining, Assertion::acquire);
                    *status.lock().unwrap() = next;
                    if !matches!(
                        rx.recv_timeout(Duration::from_secs(2)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            });
        match worker {
            Ok(worker) => self.worker = Some((stop, worker)),
            Err(_) => *self.status.lock().unwrap() = Status::Error,
        }
    }
}

impl Drop for Power {
    fn drop(&mut self) {
        self.set_enabled(false);
    }
}

// kIOPSTimeRemainingUnlimited from IOPowerSources.h. Both an unknown estimate
// (-1) and a finite battery/UPS estimate must allow the Mac to sleep.
const UNLIMITED: f64 = -2.0;

fn reconcile<T>(
    held: &mut Option<T>,
    remaining: f64,
    acquire: impl FnOnce() -> Option<T>,
) -> Status {
    if remaining != UNLIMITED {
        *held = None;
        return Status::Battery;
    }
    if held.is_none() {
        *held = acquire();
    }
    if held.is_some() {
        Status::Active
    } else {
        Status::Error
    }
}

type CFRef = *const c_void;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSGetTimeRemainingEstimate() -> f64;
    fn IOPMAssertionCreateWithName(kind: CFRef, level: u32, name: CFRef, id: *mut u32) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(allocator: CFRef, text: *const c_char, encoding: u32) -> CFRef;
    fn CFRelease(value: CFRef);
}

struct Assertion(u32);

impl Assertion {
    fn acquire() -> Option<Self> {
        // Only inhibit idle system sleep. Display sleep, closing the lid and
        // choosing Sleep in the Apple menu remain under macOS control.
        const UTF8: u32 = 0x0800_0100;
        const LEVEL_ON: u32 = 255;
        // SAFETY: C literals are NUL-terminated. The two owned CF strings
        // stay alive through the call, then each non-null result is released.
        // IOKit writes to a valid local ID, which we adopt only on success.
        unsafe {
            let kind = CFStringCreateWithCString(
                ptr::null(),
                c"PreventUserIdleSystemSleep".as_ptr(),
                UTF8,
            );
            let name = CFStringCreateWithCString(ptr::null(), c"Drops session".as_ptr(), UTF8);
            let mut id = 0;
            let ok = !kind.is_null()
                && !name.is_null()
                && IOPMAssertionCreateWithName(kind, LEVEL_ON, name, &mut id) == 0;
            for value in [kind, name] {
                if !value.is_null() {
                    CFRelease(value);
                }
            }
            if ok { Some(Self(id)) } else { None }
        }
    }
}

impl Drop for Assertion {
    fn drop(&mut self) {
        // SAFETY: This guard owns one successful create and isn't clonable.
        unsafe { IOPMAssertionRelease(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_power_acquires_once_and_unplugging_releases() {
        let mut held = None;
        assert_eq!(reconcile(&mut held, UNLIMITED, || Some(1)), Status::Active);
        assert_eq!(
            reconcile(&mut held, UNLIMITED, || unreachable!()),
            Status::Active
        );
        assert_eq!(
            reconcile(&mut held, -1., || unreachable!()),
            Status::Battery
        );
        assert!(held.is_none());
        assert_eq!(
            reconcile(&mut held, 7200., || unreachable!()),
            Status::Battery
        );
        assert_eq!(reconcile(&mut held, UNLIMITED, || None), Status::Error);
        assert_eq!(reconcile(&mut held, UNLIMITED, || Some(2)), Status::Active);
        assert_eq!(held, Some(2));
    }
}
