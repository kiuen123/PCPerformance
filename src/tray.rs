//! Notification area icon, balloon notifications, and hiding the main window there.
//!
//! The icon lives on its own thread, so it keeps working while the main window is hidden and
//! egui does not run. The main window is hidden and shown through Win32 for the same reason.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use parking_lot::Mutex;

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::settings::TrayMetric;

static MAIN_WINDOW: AtomicIsize = AtomicIsize::new(0);
static TRAY_WINDOW: AtomicIsize = AtomicIsize::new(0);
static ICON_VISIBLE: AtomicBool = AtomicBool::new(false);
static HIDDEN: AtomicBool = AtomicBool::new(false);
static QUITTING: AtomicBool = AtomicBool::new(false);
static REMOVED: AtomicBool = AtomicBool::new(false);
static STATUS: Mutex<Status> = Mutex::new(Status { value: None, tooltip: String::new(), is_en: true });
static BALLOONS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

#[derive(Clone, PartialEq)]
struct Status {
    value: Option<u32>,
    tooltip: String,
    is_en: bool,
}

pub fn is_window_hidden() -> bool {
    HIDDEN.load(Ordering::Relaxed)
}

/// Whether a close request should only hide the window. False once the user chose Exit, and
/// while there is no icon to get the window back with.
pub fn should_hide_on_close(close_to_tray: bool) -> bool {
    close_to_tray && ICON_VISIBLE.load(Ordering::Relaxed) && !QUITTING.load(Ordering::Relaxed)
}

/// Update the number and tooltip of the icon.
pub fn set_status(store: &MetricStore) {
    let last = |buf: &crate::buffer::RingBuffer<crate::utils::DataPoint>| buf.last().map(|d| d.value);
    let cpu = last(&store.cpu_total);
    let ram = last(&store.ram_percent);
    let cpu_temp = last(&store.cpu_temp);
    let gpu_temp = store.gpu_temp.iter().filter_map(last).reduce(f64::max);
    let value = match store.settings.tray_metric {
        TrayMetric::CpuUsage => cpu,
        TrayMetric::CpuTemp => cpu_temp,
        TrayMetric::GpuTemp => gpu_temp,
        TrayMetric::RamUsage => ram,
    };
    let text = |v: Option<f64>, unit: &str| v.map_or("N/A".to_string(), |v| format!("{v:.0}{unit}"));
    let status = Status {
        value: value.map(|v| v.round().clamp(0.0, 999.0) as u32),
        tooltip: format!(
            "CPU {} {}\nGPU {}\nRAM {}",
            text(cpu, "%"),
            text(cpu_temp, "°C"),
            text(gpu_temp, "°C"),
            text(ram, "%")
        ),
        is_en: store.language == AppLanguage::English,
    };
    let mut current = STATUS.lock();
    if *current != status {
        *current = status;
        drop(current);
        win::post(win::MSG_STATUS);
    }
}

/// Show a Windows notification.
pub fn notify(title: &str, message: &str) {
    BALLOONS.lock().push((title.to_string(), message.to_string()));
    win::post(win::MSG_NOTIFY);
}

/// Hide the main window. Call on the UI thread.
pub fn hide_window() {
    static EXPLAINED: AtomicBool = AtomicBool::new(false);
    HIDDEN.store(true, Ordering::Relaxed);
    win::hide_main_window();
    if !EXPLAINED.swap(true, Ordering::Relaxed) {
        if STATUS.lock().is_en {
            notify("PC Performance", "Still monitoring here. Right-click the icon to exit.");
        } else {
            notify("PC Performance", "Vẫn đang theo dõi tại đây. Nhấp chuột phải vào biểu tượng để thoát.");
        }
    }
}

pub use win::{activate_running_instance, ask_running_instance_to_quit, claim_single_instance, paint_hidden_window, remove, running_instance, start};

const ICON_SIZE: usize = 32;

/// Draw a number on a coloured square; pixels are 0xAARRGGBB, top row first.
fn render_icon(value: Option<u32>) -> Vec<u32> {
    // 3x5 digits, one row per 3 bits, top row in the highest bits
    const DIGITS: [u16; 10] = [
        0b111_101_101_101_111, 0b010_110_010_010_111, 0b111_001_111_100_111, 0b111_001_111_001_111, 0b101_101_111_001_001,
        0b111_100_111_001_111, 0b111_100_111_101_111, 0b111_001_010_010_010, 0b111_101_111_101_111, 0b111_101_111_001_111,
    ];
    const DASH: u16 = 0b000_000_111_000_000;

    let background = match value {
        None => 0xFF5B_6472,
        Some(v) if v < 50 => 0xFF15_803D,
        Some(v) if v < 80 => 0xFFB4_5309,
        Some(_) => 0xFFB9_1C1C,
    };
    let glyphs: Vec<u16> = match value {
        Some(v) => v.to_string().bytes().map(|b| DIGITS[(b - b'0') as usize]).collect(),
        None => vec![DASH, DASH],
    };
    let scale_x = if glyphs.len() > 2 { 3 } else { 4 };
    let scale_y = 5;
    let gap = if glyphs.len() > 2 { 1 } else { 3 };
    let width = glyphs.len() * 3 * scale_x + (glyphs.len() - 1) * gap;
    let (left, top) = ((ICON_SIZE - width) / 2, (ICON_SIZE - 5 * scale_y) / 2);

    let mut pixels = vec![background; ICON_SIZE * ICON_SIZE];
    for (i, glyph) in glyphs.iter().enumerate() {
        for y in 0..5 * scale_y {
            for x in 0..3 * scale_x {
                let bit = 14 - (y / scale_y * 3 + x / scale_x);
                if glyph >> bit & 1 == 1 {
                    pixels[(top + y) * ICON_SIZE + left + i * (3 * scale_x + gap) + x] = 0xFFFF_FFFF;
                }
            }
        }
    }
    pixels
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;

    pub const MSG_STATUS: u32 = WM_APP + 1;
    pub const MSG_NOTIFY: u32 = WM_APP + 2;
    const MSG_ICON: u32 = WM_APP + 3;
    const MSG_SHOW: u32 = WM_APP + 4;
    /// Not let through from less privileged programs, unlike the two above.
    const MSG_QUIT: u32 = WM_APP + 5;
    const CLASS: PCWSTR = w!("PCPerformanceTray");
    const MENU_SHOW: usize = 1;
    const MENU_EXIT: usize = 2;

    fn window(slot: &AtomicIsize) -> Option<HWND> {
        let raw = slot.load(Ordering::Relaxed);
        (raw != 0).then_some(HWND(raw as *mut _))
    }

    pub fn post(message: u32) {
        if let Some(hwnd) = window(&TRAY_WINDOW) {
            let _ = unsafe { PostMessageW(hwnd, message, WPARAM(0), LPARAM(0)) };
        }
    }

    /// PID of an instance that is already running, perhaps hidden.
    pub fn running_instance() -> Option<u32> {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(FindWindowW(CLASS, None).ok()?, Some(&mut pid)) };
        (pid != 0).then_some(pid)
    }

    /// Bring the running instance to the front.
    pub fn activate_running_instance() {
        if let Some(pid) = running_instance() {
            unsafe {
                let _ = AllowSetForegroundWindow(pid);
                if let Ok(hwnd) = FindWindowW(CLASS, None) {
                    let _ = PostMessageW(hwnd, MSG_SHOW, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    pub fn ask_running_instance_to_quit() {
        unsafe {
            if let Ok(hwnd) = FindWindowW(CLASS, None) {
                let _ = PostMessageW(hwnd, MSG_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// Become the only instance, waiting up to `wait_ms` for another one to end. The tray window
    /// alone is not enough to tell: it appears only after the graphics have started.
    pub fn claim_single_instance(wait_ms: u32) -> bool {
        use windows::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
        unsafe {
            // Fails with "access denied" if an elevated instance owns it and this one is not.
            let Ok(mutex) = CreateMutexW(None, false, w!("Local\\PCPerformance-Instance")) else {
                return false;
            };
            // Kept until the process ends.
            matches!(WaitForSingleObject(mutex, wait_ms), WAIT_OBJECT_0 | WAIT_ABANDONED)
        }
    }

    /// Create the icon. `main_window` is the HWND of the main window.
    pub fn start(main_window: isize) {
        MAIN_WINDOW.store(main_window, Ordering::Relaxed);
        std::thread::spawn(|| unsafe { run() });
    }

    /// Remove the icon; otherwise it would stay until the mouse moves over it.
    pub fn remove() {
        REMOVED.store(true, Ordering::Relaxed);
        if let Some(hwnd) = window(&TRAY_WINDOW) {
            let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd)) };
        }
    }

    /// Windows does not paint hidden windows, but eframe spins at full speed while a repaint it
    /// asked for is outstanding. Delivering the paint message ourselves ends that.
    pub fn paint_hidden_window() {
        if let Some(hwnd) = window(&MAIN_WINDOW) {
            let _ = unsafe { PostMessageW(hwnd, WM_PAINT, WPARAM(0), LPARAM(0)) };
        }
    }

    pub fn hide_main_window() {
        if let Some(hwnd) = window(&MAIN_WINDOW) {
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }

    unsafe fn show_main_window() {
        if let Some(hwnd) = window(&MAIN_WINDOW) {
            HIDDEN.store(false, Ordering::Relaxed);
            let command = if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW };
            let _ = ShowWindowAsync(hwnd, command);
            let _ = SetForegroundWindow(hwnd);
        }
    }

    unsafe fn run() {
        let class = WNDCLASSW { lpfnWndProc: Some(window_proc), lpszClassName: CLASS, ..Default::default() };
        if RegisterClassW(&class) == 0 {
            return;
        }
        // A normal, never shown window: message-only windows miss the TaskbarCreated broadcast.
        let Ok(hwnd) = CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, None, None) else {
            return;
        };
        // This app is usually elevated. Let Explorer and a second, not elevated start reach it.
        for message in [taskbar_created(), MSG_SHOW, MSG_ICON] {
            let _ = ChangeWindowMessageFilterEx(hwnd, message, MSGFLT_ALLOW, None);
        }
        TRAY_WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
        update_icon(hwnd);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
    }

    /// Sent to all windows when Explorer (re)starts and icons have to be added again.
    fn taskbar_created() -> u32 {
        static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
    }

    unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match message {
            MSG_STATUS => update_icon(hwnd),
            MSG_NOTIFY => show_balloons(hwnd),
            MSG_SHOW => show_main_window(),
            MSG_QUIT => quit(),
            MSG_ICON => match lparam.0 as u32 {
                WM_LBUTTONUP | NIN_BALLOONUSERCLICK => show_main_window(),
                WM_RBUTTONUP => show_menu(hwnd),
                _ => {}
            },
            _ if message == taskbar_created() => update_icon(hwnd),
            _ => return DefWindowProcW(hwnd, message, wparam, lparam),
        }
        LRESULT(0)
    }

    fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
    }

    /// Copy text into a fixed, zero-terminated field, cutting it if needed.
    fn copy_text<const N: usize>(field: &mut [u16; N], text: &str) {
        let mut at = 0;
        for c in text.chars() {
            let mut units = [0; 2];
            let units = c.encode_utf16(&mut units);
            if at + units.len() >= N {
                break;
            }
            field[at..at + units.len()].copy_from_slice(units);
            at += units.len();
        }
    }

    unsafe fn update_icon(hwnd: HWND) {
        if REMOVED.load(Ordering::Relaxed) {
            return;
        }
        let status = STATUS.lock().clone();
        let mut data = icon_data(hwnd);
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = MSG_ICON;
        copy_text(&mut data.szTip, &status.tooltip);

        let pixels = render_icon(status.value);
        let size = ICON_SIZE as i32;
        let mask_bits = [0u8; ICON_SIZE * ICON_SIZE / 8];
        let color = CreateBitmap(size, size, 1, 32, Some(pixels.as_ptr().cast()));
        let mask = CreateBitmap(size, size, 1, 1, Some(mask_bits.as_ptr().cast()));
        let icon = CreateIconIndirect(&ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color });
        let _ = DeleteObject(color);
        let _ = DeleteObject(mask);
        let Ok(icon) = icon else {
            return;
        };
        data.hIcon = icon;
        // Whether the shell still has the icon cannot be known (Explorer may have restarted, a call
        // may have timed out), so try both.
        let shown = Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() || Shell_NotifyIconW(NIM_ADD, &data).as_bool();
        ICON_VISIBLE.store(shown, Ordering::Relaxed);
        let _ = DestroyIcon(icon); // the shell keeps its own copy
        if !shown && HIDDEN.load(Ordering::Relaxed) {
            show_main_window(); // no icon, no other way back
        }
    }

    unsafe fn show_balloons(hwnd: HWND) {
        // One balloon replaces the previous one, so several alerts share one.
        let texts = std::mem::take(&mut *BALLOONS.lock());
        let Some((title, _)) = texts.first() else {
            return;
        };
        let mut data = icon_data(hwnd);
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_WARNING;
        copy_text(&mut data.szInfoTitle, title);
        let messages: Vec<&str> = texts.iter().map(|(_, message)| message.as_str()).collect();
        copy_text(&mut data.szInfo, &messages.join("\n"));
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }

    unsafe fn show_menu(hwnd: HWND) {
        let is_en = STATUS.lock().is_en;
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let (show, exit) = if is_en { (w!("Open"), w!("Exit")) } else { (w!("Mở"), w!("Thoát")) };
        let _ = AppendMenuW(menu, MF_STRING, MENU_SHOW, show);
        let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, exit);
        let _ = SetMenuDefaultItem(menu, MENU_SHOW as u32, 0);
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this the menu would not close when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, 0, hwnd, None);
        let _ = DestroyMenu(menu);
        match choice.0 as usize {
            MENU_SHOW => show_main_window(),
            MENU_EXIT => quit(),
            _ => {}
        }
    }

    unsafe fn quit() {
        QUITTING.store(true, Ordering::Relaxed);
        // egui handles closing (and saving) while drawing, which needs a visible window.
        show_main_window();
        if let Some(main) = window(&MAIN_WINDOW) {
            let _ = PostMessageW(main, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn long_text_is_cut_and_terminated() {
            let mut field = [0u16; 5];
            copy_text(&mut field, "ab😀cd");
            assert_eq!(String::from_utf16_lossy(&field[..4]), "ab😀");
            assert_eq!(field[4], 0);
        }
    }
}

#[cfg(not(windows))]
mod win {
    pub const MSG_STATUS: u32 = 0;
    pub const MSG_NOTIFY: u32 = 0;
    pub fn post(_message: u32) {}
    pub fn running_instance() -> Option<u32> {
        None
    }
    pub fn activate_running_instance() {}
    pub fn ask_running_instance_to_quit() {}
    pub fn claim_single_instance(_wait_ms: u32) -> bool {
        true
    }
    pub fn start(_main_window: isize) {}
    pub fn remove() {}
    pub fn hide_main_window() {}
    pub fn paint_hidden_window() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_shows_different_numbers_and_colours() {
        for value in [None, Some(0), Some(7), Some(42), Some(100), Some(999)] {
            let pixels = render_icon(value);
            assert_eq!(pixels.len(), ICON_SIZE * ICON_SIZE);
            assert!(pixels.contains(&0xFFFF_FFFF), "{value:?} has no text");
        }
        assert_ne!(render_icon(Some(42)), render_icon(Some(43)));
        assert_ne!(render_icon(Some(42))[0], render_icon(Some(95))[0]);
    }
}
