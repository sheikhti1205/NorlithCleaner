//! Makes sure one copy of the program is open, and lets a later launch bring that copy to
//! the front instead of starting a second one.
//!
//! Two copies cleaning at the same time would run the same native calls against the same
//! memory and report two different before-and-after figures, so the second launch is not a
//! second window: it signals the first one and leaves. The name is session-local: a second
//! user signed in on the same PC runs their own copy.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle, ThreadId};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, SetEvent, WaitForMultipleObjects,
};

use crate::memory::{describe_win32, wide};

/// The name this program uses.
pub const DEFAULT_NAME: &str = "NorlithCleaner.instance";

/// Owns the single-instance mutex and the activation event.
pub struct SingleInstanceGuard {
    mutex: HANDLE,
    activation: HANDLE,
    stop: HANDLE,
    is_first_instance: bool,
    disposed: Arc<AtomicBool>,
    listener: Option<(ThreadId, JoinHandle<()>)>,
}

impl SingleInstanceGuard {
    /// Takes the instance name, or finds it already taken.
    pub fn new(name: &str) -> Result<Self, String> {
        if name.trim().is_empty() {
            return Err("A single-instance name is required.".to_string());
        }

        let mutex_name = wide(&format!("Local\\{name}"));
        let mutex = unsafe { CreateMutexW(None, false, PCWSTR::from_raw(mutex_name.as_ptr())) }
            .map_err(|_| {
                let error = unsafe { GetLastError().0 };
                format!(
                    "The single-instance mutex could not be created: {}",
                    describe_win32(error)
                )
            })?;

        let created_new = unsafe { GetLastError().0 } != ERROR_ALREADY_EXISTS.0;

        let event_name = wide(&format!("Local\\{name}.activate"));
        let activation =
            unsafe { CreateEventW(None, false, false, PCWSTR::from_raw(event_name.as_ptr())) }
                .map_err(|_| {
                    let error = unsafe { GetLastError().0 };
                    let _ = unsafe { CloseHandle(mutex) };
                    format!(
                        "The activation event could not be created: {}",
                        describe_win32(error)
                    )
                })?;

        let stop = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.map_err(|_| {
            let error = unsafe { GetLastError().0 };
            let _ = unsafe { CloseHandle(activation) };
            let _ = unsafe { CloseHandle(mutex) };
            format!(
                "The listener stop event could not be created: {}",
                describe_win32(error)
            )
        })?;

        Ok(Self {
            mutex,
            activation,
            stop,
            is_first_instance: created_new,
            disposed: Arc::new(AtomicBool::new(false)),
            listener: None,
        })
    }

    /// Whether this process is the one that owns the name.
    pub fn is_first_instance(&self) -> bool {
        self.is_first_instance
    }

    /// Asks the copy that owns the name to come forward. Called by the second launch.
    pub fn signal_owner(&self) {
        if self.disposed.load(Ordering::SeqCst) {
            return;
        }

        let _ = unsafe { SetEvent(self.activation) };
    }

    /// Starts listening for later launches. The handler runs on a worker thread, so it
    /// must hand any request on instead of touching a window from there.
    pub fn listen(&mut self, handler: impl Fn() + Send + Sync + 'static) -> Result<(), String> {
        if self.disposed.load(Ordering::SeqCst) {
            return Err("The single-instance guard has been disposed.".to_string());
        }

        if !self.is_first_instance {
            return Err("Only the copy that owns the name can listen.".to_string());
        }

        if self.listener.is_some() {
            return Ok(());
        }

        let activation = self.activation.0 as isize;
        let stop = self.stop.0 as isize;
        let disposed = Arc::clone(&self.disposed);
        let handler: Arc<dyn Fn() + Send + Sync> = Arc::new(handler);

        let join = thread::Builder::new()
            .name("Norlith Cleaner activation listener".to_string())
            .spawn(move || {
                let activation = HANDLE(activation as *mut std::ffi::c_void);
                let stop = HANDLE(stop as *mut std::ffi::c_void);
                loop {
                    let handles = [activation, stop];
                    let signalled = unsafe { WaitForMultipleObjects(&handles, false, 1000) };

                    if disposed.load(Ordering::SeqCst) {
                        return;
                    }

                    if signalled.0 == WAIT_OBJECT_0.0 {
                        handler();
                    } else if signalled.0 == WAIT_OBJECT_0.0 + 1 {
                        return;
                    }
                    // WAIT_TIMEOUT is not a request: the loop only checks disposal.
                }
            })
            .map_err(|error| format!("The activation listener could not be started: {error}"))?;

        self.listener = Some((join.thread().id(), join));
        Ok(())
    }

    fn dispose(&mut self) -> Option<(ThreadId, JoinHandle<()>)> {
        if self.disposed.swap(true, Ordering::SeqCst) {
            return None;
        }

        let _ = unsafe { SetEvent(self.stop) };
        let _ = unsafe { SetEvent(self.activation) };
        self.listener.take()
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        let Some((thread_id, join)) = self.dispose() else {
            return;
        };

        if thread_id != thread::current().id() {
            let _ = join.join();
        }

        let _ = unsafe { CloseHandle(self.activation) };
        let _ = unsafe { CloseHandle(self.stop) };
        let _ = unsafe { CloseHandle(self.mutex) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    fn new_name() -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("norlith-test-{nanos}")
    }

    #[test]
    fn the_first_copy_owns_the_name_and_a_second_one_does_not() {
        let name = new_name();
        let first = SingleInstanceGuard::new(&name).unwrap();
        let second = SingleInstanceGuard::new(&name).unwrap();

        assert!(first.is_first_instance());
        assert!(!second.is_first_instance());
    }

    #[test]
    fn a_later_launch_is_heard_by_the_copy_that_owns_the_name() {
        let name = new_name();
        let mut first = SingleInstanceGuard::new(&name).unwrap();
        let second = SingleInstanceGuard::new(&name).unwrap();

        let (sender, receiver) = mpsc::channel();
        first
            .listen(move || {
                let _ = sender.send(());
            })
            .unwrap();

        second.signal_owner();

        receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("the owner receives the signal");
    }

    #[test]
    fn a_wait_that_times_out_is_not_a_request() {
        let name = new_name();
        let mut first = SingleInstanceGuard::new(&name).unwrap();
        let raised = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&raised);

        first
            .listen(move || {
                flag.store(true, Ordering::SeqCst);
            })
            .unwrap();

        thread::sleep(Duration::from_millis(2500));
        assert!(!raised.load(Ordering::SeqCst));
    }

    #[test]
    fn the_name_is_free_again_once_the_owner_is_disposed() {
        let name = new_name();
        let first = SingleInstanceGuard::new(&name).unwrap();
        assert!(first.is_first_instance());
        drop(first);

        let replacement = SingleInstanceGuard::new(&name).unwrap();
        assert!(replacement.is_first_instance());
    }

    #[test]
    fn a_copy_that_does_not_own_the_name_cannot_listen() {
        let name = new_name();
        let _first = SingleInstanceGuard::new(&name).unwrap();
        let mut second = SingleInstanceGuard::new(&name).unwrap();

        assert!(second.listen(|| {}).is_err());
    }

    #[test]
    fn disposing_right_after_listening_is_safe() {
        for _ in 0..100 {
            let mut guard = SingleInstanceGuard::new(&new_name()).unwrap();
            guard.listen(|| {}).unwrap();
            drop(guard);
        }
    }

    #[test]
    fn a_disposed_guard_cannot_start_listening() {
        let mut guard = SingleInstanceGuard::new(&new_name()).unwrap();
        // Simulate disposal just before listening by swapping the flag directly: Drop
        // would close the handles, so use a second guard's state path.
        guard.disposed.store(true, Ordering::SeqCst);
        assert!(guard.listen(|| {}).is_err());
        guard.disposed.store(false, Ordering::SeqCst);
    }

    #[test]
    fn an_empty_name_is_refused() {
        assert!(SingleInstanceGuard::new("  ").is_err());
    }
}
