use std::io;
use std::ptr::null_mut;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, MAPVK_VK_TO_VSC_EX, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
    MapVirtualKeyExW, RegisterHotKey, UnregisterHotKey, VK_CONTROL, VK_F9, VK_LWIN, VK_MENU,
    VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, HWND_BROADCAST, IsChild, IsIconic, IsWindowVisible,
    MSG, PM_REMOVE, PeekMessageW, PostMessageW, SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
    WM_HOTKEY, WM_KEYDOWN, WM_KEYUP,
};

use crate::settings::Settings;

pub(crate) const STOP_SHORTCUT: &str = "Ctrl+Shift+F9";
const HOTKEY_ID: i32 = 1;
const CHECK_INTERVAL: Duration = Duration::from_millis(10);

#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub title: String,
    identity: WindowIdentity,
}

impl PartialEq for Target {
    fn eq(&self, other: &Self) -> bool {
        self.identity == other.identity
    }
}

impl Eq for Target {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WindowIdentity {
    // Store the opaque handle value so the identity can cross threads.
    hwnd: usize,
    thread: u32,
    process: u32,
    created: (u32, u32),
}

impl WindowIdentity {
    fn read(hwnd: HWND) -> Option<Self> {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut process) };
        if thread == 0 || process == 0 {
            return None;
        }

        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process) };
        if handle.is_null() {
            return None;
        }
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let ok = unsafe {
            let ok = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user);
            CloseHandle(handle);
            ok
        };
        let mut current_process = 0;
        let current_thread = unsafe { GetWindowThreadProcessId(hwnd, &mut current_process) };
        if ok == 0 || current_thread != thread || current_process != process {
            return None;
        }

        Some(Self {
            hwnd: hwnd as usize,
            thread,
            process,
            created: (created.dwHighDateTime, created.dwLowDateTime),
        })
    }

    fn handle(self) -> HWND {
        self.hwnd as HWND
    }

    fn valid(self) -> bool {
        // Win32 can recycle an HWND within the same process and thread. This
        // snapshot checks the process incarnation but cannot detect that reuse.
        Self::read(self.handle()) == Some(self)
    }

    fn foreground(self) -> bool {
        (unsafe { GetForegroundWindow() }) == self.handle()
    }

    fn contains(self, hwnd: HWND) -> bool {
        if hwnd.is_null() || hwnd == HWND_BROADCAST {
            return false;
        }
        if hwnd == self.handle() {
            return true;
        }
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut process) };
        thread == self.thread
            && process == self.process
            && unsafe { IsChild(self.handle(), hwnd) != 0 }
    }

    fn recipient(self, previous: HWND) -> HWND {
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(self.thread, &mut info) } != 0 && self.contains(info.hwndFocus)
        {
            info.hwndFocus
        } else if self.contains(previous) {
            previous
        } else {
            self.handle()
        }
    }
}

pub(crate) fn windows() -> Vec<Target> {
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> i32 {
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return 1;
        }
        let Some(identity) = WindowIdentity::read(hwnd) else {
            return 1;
        };
        if identity.process == std::process::id() {
            return 1;
        }
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len <= 0 || len == i32::MAX {
            return 1;
        }
        let mut title = vec![0; len as usize + 1];
        let copied = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), len + 1) };
        if copied > 0 {
            let title = String::from_utf16_lossy(&title[..copied as usize]);
            if !title.trim().is_empty() && identity.valid() {
                unsafe { &mut *(data as *mut Vec<Target>) }.push(Target { title, identity });
            }
        }
        1
    }

    let mut targets = Vec::new();
    unsafe { EnumWindows(Some(collect), &mut targets as *mut Vec<Target> as LPARAM) };
    targets
}

pub(crate) struct Run {
    stop_signal: Option<Sender<()>>,
    worker: Option<JoinHandle<String>>,
}

impl Run {
    /// Returns the terminal outcome once, after the worker has finished cleanup.
    pub(crate) fn poll(&mut self) -> Option<String> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        self.stop();
        self.worker.take().map(|worker| {
            worker
                .join()
                .unwrap_or_else(|_| "The keyboard worker stopped unexpectedly.".into())
        })
    }

    /// Requests cleanup without waiting for it. Dropping the Run joins the worker.
    pub(crate) fn stop(&mut self) {
        self.stop_signal.take();
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub(crate) fn start(target: Target, settings: Settings) -> Result<Run, String> {
    if settings.keys.is_empty() || settings.interval.is_empty() || settings.hold.is_empty() {
        return Err("Select at least one key and enter valid timing ranges.".into());
    }
    let identity = target.identity;
    if !identity.valid() {
        return Err("The selected window is no longer available.".into());
    }

    let (ready, registration) = mpsc::channel();
    let (stop_signal, command) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("target-keyboard".into())
        .spawn(move || {
            let hotkey = match Hotkey::register() {
                Ok(hotkey) => hotkey,
                Err(error) => {
                    let _ = ready.send(Err(error.clone()));
                    return error;
                }
            };
            if ready.send(Ok(())).is_err() || command.recv().is_err() {
                return "Stopped before the first key press.".into();
            }
            run_keys(identity, settings, &hotkey, &command)
        })
        .map_err(|error| format!("Could not start the keyboard worker ({error})."))?;
    let run = Run {
        stop_signal: Some(stop_signal),
        worker: Some(worker),
    };
    registration
        .recv()
        .map_err(|_| "The keyboard worker exited during startup.".to_owned())??;

    // The initiating GUI thread has the user's foreground activation permission.
    if !identity.valid() {
        return Err("The selected window is no longer available.".into());
    }
    if unsafe { IsIconic(identity.handle()) } != 0 {
        unsafe { ShowWindowAsync(identity.handle(), SW_RESTORE) };
    }
    if !identity.foreground() {
        unsafe { SetForegroundWindow(identity.handle()) };
    }
    run.stop_signal
        .as_ref()
        .unwrap()
        .send(())
        .map_err(|_| "The keyboard worker exited during startup.".to_owned())?;
    Ok(run)
}

struct Hotkey;

impl Hotkey {
    fn register() -> Result<Self, String> {
        // Ensure this thread has a message queue before registering a thread hotkey.
        let mut message = MSG::default();
        unsafe { PeekMessageW(&mut message, null_mut(), WM_HOTKEY, WM_HOTKEY, PM_REMOVE) };
        if unsafe {
            RegisterHotKey(
                null_mut(),
                HOTKEY_ID,
                MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                u32::from(VK_F9),
            )
        } == 0
        {
            return Err(format!(
                "Could not register {STOP_SHORTCUT} ({}).",
                io::Error::last_os_error()
            ));
        }
        Ok(Self)
    }

    fn pressed(&self) -> bool {
        let mut message = MSG::default();
        (unsafe { PeekMessageW(&mut message, null_mut(), WM_HOTKEY, WM_HOTKEY, PM_REMOVE) }) != 0
            && message.message == WM_HOTKEY
            && message.wParam == HOTKEY_ID as usize
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        unsafe { UnregisterHotKey(null_mut(), HOTKEY_ID) };
    }
}

fn stopped(hotkey: &Hotkey, command: &Receiver<()>) -> Option<&'static str> {
    if command.try_recv() != Err(TryRecvError::Empty) {
        Some("Stopped.")
    } else if hotkey.pressed() {
        Some("Stopped with the global hotkey.")
    } else {
        None
    }
}

fn input_allowed(pause_on_focus_loss: bool, focused: bool) -> bool {
    !pause_on_focus_loss || focused
}

fn focus_wait(can_send: bool, holding_key: bool, remaining: Duration) -> Duration {
    if can_send {
        remaining.min(CHECK_INTERVAL)
    } else if holding_key {
        Duration::ZERO // End the hold immediately; the caller releases the key.
    } else {
        CHECK_INTERVAL // Wait without sending input or accumulating missed presses.
    }
}

fn run_keys(
    target: WindowIdentity,
    settings: Settings,
    hotkey: &Hotkey,
    command: &Receiver<()>,
) -> String {
    let started = Instant::now();
    let duration = settings.duration.map(Duration::from_millis);
    let check = || {
        if let Some(reason) = stopped(hotkey, command) {
            Some(reason)
        } else if duration.is_some_and(|limit| started.elapsed() >= limit) {
            Some("Completed the configured duration.")
        } else if !target.valid() {
            Some("Stopped because the selected window is no longer available.")
        } else {
            None
        }
    };
    let may_send = || input_allowed(settings.pause_on_focus_loss, target.foreground());
    let wait = |since: Instant, period: Duration, holding_key: bool| {
        loop {
            if let Some(reason) = check() {
                return Err(reason);
            }
            let remaining = period.saturating_sub(since.elapsed());
            let pause = focus_wait(may_send(), holding_key, remaining);
            if pause.is_zero() {
                return Ok(());
            }
            let pause = duration.map_or(pause, |limit| {
                pause.min(limit.saturating_sub(started.elapsed()))
            });
            if command.recv_timeout(pause) != Err(mpsc::RecvTimeoutError::Timeout) {
                return Err("Stopped.");
            }
        }
    };

    let mut gap_started = started;
    let mut interval = Duration::ZERO;
    let mut recipient = target.handle();
    loop {
        if let Err(reason) = wait(gap_started, interval, false) {
            return reason.into();
        }
        let key = settings.keys[rand::random_range(0..settings.keys.len())];
        let hold = Duration::from_millis(rand::random_range(settings.hold.clone()));
        let next_interval = Duration::from_millis(rand::random_range(settings.interval.clone()));
        recipient = target.recipient(recipient);
        let mapped = unsafe {
            MapVirtualKeyExW(
                u32::from(key.0),
                MAPVK_VK_TO_VSC_EX,
                GetKeyboardLayout(target.thread),
            )
        };
        let Some(bits) = key_message_bits(mapped) else {
            return format!("Could not map virtual key 0x{:02X} to a scan code.", key.0);
        };
        if let Some(reason) = check() {
            return reason.into();
        }
        let foreground = target.foreground();
        if !input_allowed(settings.pause_on_focus_loss, foreground) {
            continue;
        }
        interval = next_interval;
        if foreground
            && [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN, key.0]
                .into_iter()
                .any(|vk| unsafe { GetAsyncKeyState(i32::from(vk)) } < 0)
        {
            gap_started = Instant::now();
            continue;
        }
        let message = KeyMessage {
            target,
            recipient,
            vk: key.0,
            bits,
        };
        if let Err(error) = message.post(false) {
            return format!("Could not post key-down to the selected window ({error}).");
        }
        let mut pressed = PressedKey(Some(message));
        gap_started = Instant::now();
        let outcome = wait(gap_started, hold, true);
        if let Err(error) = pressed.release().or_else(|_| pressed.release()) {
            return format!(
                "Could not confirm key release for 0x{:02X} ({error}).",
                key.0
            );
        }
        if let Err(reason) = outcome {
            return reason.into();
        }
    }
}

fn key_message_bits(mapped: u32) -> Option<u32> {
    let extended = match mapped >> 8 {
        0 => 0,
        0xE0 => 1 << 24,
        _ => return None,
    };
    let scan = mapped & 0xFF;
    (scan != 0).then_some(1 | (scan << 16) | extended)
}

#[derive(Clone, Copy)]
struct KeyMessage {
    target: WindowIdentity,
    recipient: HWND,
    vk: u16,
    bits: u32,
}

impl KeyMessage {
    fn post(self, up: bool) -> io::Result<()> {
        // No global input fallback, even if Windows rejects the message.
        if !self.target.valid() || !self.target.contains(self.recipient) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the input destination changed",
            ));
        }
        let (message, bits) = if up {
            (WM_KEYUP, self.bits | (3 << 30)) // Previous state and transition state.
        } else {
            (WM_KEYDOWN, self.bits)
        };
        if unsafe {
            PostMessageW(
                self.recipient,
                message,
                usize::from(self.vk),
                bits as LPARAM,
            )
        } == 0
        {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

struct PressedKey(Option<KeyMessage>);

impl PressedKey {
    fn release(&mut self) -> io::Result<()> {
        if let Some(message) = self.0 {
            message.post(true)?;
            self.0 = None;
        }
        Ok(())
    }
}

impl Drop for PressedKey {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_enabled_pause_releases_the_key_and_waits_on_focus_loss() {
        let remaining = Duration::from_millis(6);
        let paused = input_allowed(true, false);
        assert!(!paused);
        assert_eq!(focus_wait(paused, true, remaining), Duration::ZERO);
        assert_eq!(focus_wait(paused, false, Duration::ZERO), CHECK_INTERVAL);
        assert_eq!(
            focus_wait(input_allowed(true, true), false, Duration::ZERO),
            Duration::ZERO
        );
        let unpaused = input_allowed(false, false);
        assert!(unpaused);
        assert_eq!(focus_wait(unpaused, true, remaining), remaining);
        assert_eq!(focus_wait(unpaused, false, Duration::ZERO), Duration::ZERO);
    }

    #[test]
    fn scan_mapping_preserves_extended_key_flag() {
        assert_eq!(key_message_bits(0x001E), Some(0x001E0001));
        assert_eq!(key_message_bits(0xE04B), Some(0x014B0001));
        assert_eq!(key_message_bits(0), None);
        assert_eq!(key_message_bits(0xE11D), None);
    }

    #[test]
    fn key_messages_stay_inside_the_selected_window() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_CHILD, WS_POPUP,
        };

        fn window(parent: HWND, style: u32) -> HWND {
            let class: Vec<u16> = "STATIC".encode_utf16().chain([0]).collect();
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    std::ptr::null(),
                    style,
                    0,
                    0,
                    10,
                    10,
                    parent,
                    null_mut(),
                    null_mut(),
                    std::ptr::null(),
                )
            };
            assert!(!hwnd.is_null(), "{}", io::Error::last_os_error());
            hwnd
        }

        let selected = window(null_mut(), WS_POPUP);
        let unrelated = window(null_mut(), WS_POPUP);
        let child = window(selected, WS_CHILD);
        let target = WindowIdentity::read(selected).unwrap();
        assert!(!target.foreground()); // These fixtures are never shown or activated.
        assert_eq!(target.recipient(unrelated), selected);
        let key = KeyMessage {
            target,
            recipient: target.recipient(child),
            vk: 0x41,
            bits: 0x001E0001,
        };
        assert_eq!(key.recipient, child);
        assert!(
            KeyMessage {
                recipient: unrelated,
                ..key
            }
            .post(false)
            .is_err()
        );
        assert!(
            KeyMessage {
                recipient: null_mut(),
                ..key
            }
            .post(false)
            .is_err()
        );
        key.post(false).unwrap();
        drop(PressedKey(Some(key)));

        let mut message = MSG::default();
        let mut read_key = |hwnd| {
            (unsafe { PeekMessageW(&mut message, hwnd, WM_KEYDOWN, WM_KEYUP, PM_REMOVE) } != 0)
                .then_some((
                    message.hwnd,
                    message.message,
                    message.wParam,
                    message.lParam as u32,
                ))
        };
        assert_eq!(read_key(unrelated), None);
        assert_eq!(
            read_key(selected),
            Some((child, WM_KEYDOWN, 0x41, 0x001E0001))
        );
        assert_eq!(
            read_key(selected),
            Some((child, WM_KEYUP, 0x41, 0xC01E0001))
        );
        assert_eq!(read_key(selected), None);
        unsafe {
            DestroyWindow(selected);
            DestroyWindow(unrelated);
        }
    }
}
