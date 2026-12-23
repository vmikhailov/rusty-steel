use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread;
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
    INFINITE,
};

const MUTEX_NAME: windows::core::PCWSTR = w!("Local\\RustySteelSingleInstance");
const SHOW_EVENT_NAME: windows::core::PCWSTR = w!("Local\\RustySteelShowEvent");

pub struct SingleInstanceGuard {
    mutex: HANDLE,
    show_event: HANDLE,
}

impl SingleInstanceGuard {
    /// Tries to acquire the single-instance mutex.
    /// Returns `Some(guard)` if this is the primary instance, or `None` after signaling
    /// the existing instance to show its window.
    pub fn acquire() -> Option<Self> {
        unsafe {
            let mutex = CreateMutexW(None, false, MUTEX_NAME).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(mutex);
                if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, SHOW_EVENT_NAME) {
                    let _ = SetEvent(ev);
                    let _ = CloseHandle(ev);
                }
                return None;
            }

            let show_event = CreateEventW(None, false, false, SHOW_EVENT_NAME).ok()?;
            Some(Self { mutex, show_event })
        }
    }

    pub fn spawn_show_listener(&self, show_flag: Arc<AtomicBool>) {
        let raw_handle = self.show_event.0 as usize;
        thread::spawn(move || {
            let ev = HANDLE(raw_handle as *mut std::ffi::c_void);
            loop {
                let res = unsafe { WaitForSingleObject(ev, INFINITE) };
                if res.0 != 0 {
                    break;
                }
                show_flag.store(true, Ordering::Relaxed);
            }
        });
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.show_event);
            let _ = CloseHandle(self.mutex);
        }
    }
}
