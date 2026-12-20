//! One running copy per database: launching Stick-itt again signals the copy that is already
//! running (which opens its dock) and exits, instead of starting a second set of notes,
//! hotkeys and tray icons.

use std::path::Path;

/// Held by the running copy for its lifetime. Handles are numbers, so threads can take them.
pub struct Instance {
    #[cfg(windows)]
    event: isize,
    /// Signalled by `stickit mcp` when it has queued an edit.
    #[cfg(windows)]
    agent: isize,
    #[cfg(unix)]
    listener: Option<std::os::unix::net::UnixListener>,
}

/// FNV-1a: stable across builds, so a preview build and a release build agree on the name.
fn key_hash(key: &Path) -> u64 {
    let text = key.to_string_lossy().to_lowercase();
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(windows)]
mod imp {
    use super::Instance;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub fn acquire(hash: u64) -> Option<Instance> {
        let base = format!("Local\\Stick-itt-{hash:016x}");
        // Both copies open the same auto-reset event first, so the signal can never be lost to
        // a copy that has taken the mutex but not yet made the event.
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, wide(&format!("{base}-show")).as_ptr()) };
        let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, wide(&base).as_ptr()) };
        let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if mutex.is_null() || !exists {
            // The mutex handle is kept open (leaked) until the process ends.
            let agent = unsafe { CreateEventW(std::ptr::null(), 0, 0, wide(&format!("{base}-agent")).as_ptr()) };
            return Some(Instance { event: event as isize, agent: agent as isize });
        }
        if !event.is_null() {
            unsafe {
                // We were just launched by the user, so we may hand them the foreground.
                AllowSetForegroundWindow(ASFW_ANY);
                SetEvent(event);
            }
        }
        None
    }

    /// Wakes the copy running under `hash` to apply queued agent edits; false if none runs.
    pub fn poke(hash: u64) -> bool {
        let name = wide(&format!("Local\\Stick-itt-{hash:016x}-agent"));
        let event = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
        if event.is_null() {
            return false;
        }
        unsafe {
            SetEvent(event);
            CloseHandle(event);
        }
        true
    }

    pub fn listen(instance: Instance, on_signal: impl Fn() + Send + 'static, on_agent: impl Fn() + Send + 'static) {
        let wait = |event: isize, name: &str, f: Box<dyn Fn() + Send>| {
            if event == 0 {
                return;
            }
            std::thread::Builder::new()
                .name(name.into())
                .spawn(move || loop {
                    if unsafe { WaitForSingleObject(event as HANDLE, INFINITE) } != WAIT_OBJECT_0 {
                        return;
                    }
                    f();
                })
                .ok();
        };
        wait(instance.event, "stickit-instance", Box::new(on_signal));
        wait(instance.agent, "stickit-agent", Box::new(on_agent));
    }
}

/// macOS and other Unixes: the running copy listens on a per-user socket; a second launch
/// connects to it, which is the signal. `stickit mcp` connects and sends "a" (agent edits).
#[cfg(unix)]
mod imp {
    use super::Instance;
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;

    fn socket(hash: u64) -> PathBuf {
        // $TMPDIR is per user on macOS.
        std::env::temp_dir().join(format!("stickit-{hash:016x}.sock"))
    }

    pub fn acquire(hash: u64) -> Option<Instance> {
        let path = socket(hash);
        if UnixStream::connect(&path).is_ok() {
            return None;
        }
        // Nobody answered: a stale socket from a copy that crashed.
        let _ = std::fs::remove_file(&path);
        Some(Instance { listener: UnixListener::bind(&path).ok() })
    }

    /// Wakes the copy running under `hash` to apply queued agent edits; false if none runs.
    pub fn poke(hash: u64) -> bool {
        UnixStream::connect(socket(hash)).and_then(|mut s| s.write_all(b"a")).is_ok()
    }

    pub fn listen(instance: Instance, on_signal: impl Fn() + Send + 'static, on_agent: impl Fn() + Send + 'static) {
        let Some(listener) = instance.listener else { return };
        std::thread::Builder::new()
            .name("stickit-instance".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { continue };
                    // A relaunch connects and closes; `stickit mcp` sends "a" first.
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(200)));
                    let mut byte = [0u8; 1];
                    match stream.read(&mut byte) {
                        Ok(1) if byte[0] == b'a' => on_agent(),
                        _ => on_signal(),
                    }
                }
            })
            .ok();
    }
}

/// Becomes the running copy for `key` (the database path), or, when one already runs, signals
/// it and returns `None`.
pub fn acquire(key: &Path) -> Option<Instance> {
    #[cfg(any(windows, unix))]
    return imp::acquire(key_hash(key));
    #[cfg(not(any(windows, unix)))]
    {
        let _ = key;
        Some(Instance {})
    }
}

/// Wakes the copy running for `key` to apply agent edits queued in the database; false when no
/// copy is running.
pub fn poke(key: &Path) -> bool {
    #[cfg(any(windows, unix))]
    return imp::poke(key_hash(key));
    #[cfg(not(any(windows, unix)))]
    {
        let _ = key;
        false
    }
}

impl Instance {
    /// Calls `on_signal` (on a background thread) whenever another launch is redirected here,
    /// and `on_agent` when `stickit mcp` has queued edits.
    pub fn listen(self, on_signal: impl Fn() + Send + 'static, on_agent: impl Fn() + Send + 'static) {
        #[cfg(any(windows, unix))]
        imp::listen(self, on_signal, on_agent);
        #[cfg(not(any(windows, unix)))]
        let _ = (on_signal, on_agent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_ignores_case() {
        assert_eq!(key_hash(Path::new("C:\\A\\stickit.db")), key_hash(Path::new("c:\\a\\STICKIT.db")));
        assert_ne!(key_hash(Path::new("a.db")), key_hash(Path::new("b.db")));
    }
}
