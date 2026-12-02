//! Small desktop-integration helpers.
//!
//! Windows is the primary target: global cursor tracking, foreground-window
//! awareness, and click-through toggling are all Win32 calls. Other platforms
//! keep the original event-driven behaviour.

use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// Whether the platform can report the cursor position outside our window.
pub const GLOBAL_CURSOR: bool = cfg!(windows);

#[derive(Clone, Debug)]
pub struct ForegroundWindow {
    pub hwnd: isize,
    pub title: String,
    pub process: String,
    pub fullscreen: bool,
}

#[derive(Clone, Debug)]
pub struct ForegroundGeometry {
    pub hwnd: isize,
    pub shell: bool,
    /// Transient menu/tool window: not a surface worth perching on.
    pub popup: bool,
    pub rect: Option<WindowRect>,
    pub monitor: Option<WindowRect>,
    pub fullscreen: bool,
}

/// Integer rectangle in desktop coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl WindowRect {
    pub fn center_x(self) -> f64 {
        (self.left as f64 + self.right as f64) * 0.5
    }
}

pub fn hwnd(window: &Window) -> Option<isize> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[cfg(windows)]
mod win32 {
    use std::mem::size_of;

    use windows_sys::Win32::Foundation::{CloseHandle, HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ScreenToClient,
    };
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO, VK_CONTROL, VK_MENU,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
        GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
        IsWindowVisible, IsZoomed, SetWindowLongPtrW, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    use super::{ForegroundGeometry, ForegroundWindow, WindowRect, hwnd};

    impl From<RECT> for WindowRect {
        fn from(rect: RECT) -> Self {
            Self {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            }
        }
    }

    pub fn cursor_client_position(window: &winit::window::Window) -> Option<(f64, f64)> {
        let hwnd = hwnd(window)? as HWND;
        let mut point = POINT { x: 0, y: 0 };
        unsafe {
            if GetCursorPos(&mut point) == 0 || ScreenToClient(hwnd, &mut point) == 0 {
                return None;
            }
        }
        Some((point.x as f64, point.y as f64))
    }

    /// Toggle `WS_EX_TRANSPARENT` without adding `WS_EX_LAYERED`; the window is
    /// a DirectComposition swapchain and must not become a layered GDI window.
    pub fn set_click_through(window: &winit::window::Window, click_through: bool) -> bool {
        let Some(hwnd) = hwnd(window).map(|handle| handle as HWND) else {
            return false;
        };
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let desired = if click_through {
                style | WS_EX_TRANSPARENT
            } else {
                style & !WS_EX_TRANSPARENT
            };
            if desired != style {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired as isize);
            }
            desired & WS_EX_TRANSPARENT != 0
        }
    }

    pub fn idle_seconds() -> Option<f64> {
        let mut info = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if unsafe { GetLastInputInfo(&mut info) } == 0 {
            return None;
        }
        let now = unsafe { GetTickCount() };
        Some(now.wrapping_sub(info.dwTime) as f64 / 1000.0)
    }

    pub fn foreground_window() -> Option<ForegroundWindow> {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd == 0 {
            return None;
        }
        let process = process_name(hwnd).unwrap_or_default();
        let fullscreen = !process.eq_ignore_ascii_case("explorer.exe") && is_fullscreen(hwnd);
        Some(ForegroundWindow {
            hwnd: hwnd as isize,
            title: window_title(hwnd),
            process,
            fullscreen,
        })
    }

    /// Lightweight foreground query for the perch loop. It avoids opening the
    /// process to read its image name, so it is cheap enough to poll every frame.
    pub fn foreground_geometry() -> Option<ForegroundGeometry> {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd == 0 {
            return None;
        }
        let class = window_class(hwnd);
        let shell = is_shell_class(&class);
        let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        let popup = class == "#32768" || ex_style & WS_EX_TOOLWINDOW != 0;
        let fullscreen = !shell && is_fullscreen(hwnd);
        let rect = if unsafe { IsIconic(hwnd) } == 0 {
            window_bounds(hwnd).map(WindowRect::from)
        } else {
            None
        };
        let monitor = monitor_bounds(hwnd).map(WindowRect::from);
        Some(ForegroundGeometry {
            hwnd: hwnd as isize,
            shell,
            popup,
            rect,
            monitor,
            fullscreen,
        })
    }

    /// Global Ctrl+Alt+P state, polled from the tick loop so perch can be
    /// toggled without focusing the overlay. Edge detection lives in the app.
    pub fn perch_hotkey_down() -> bool {
        const P: i32 = 0x50;
        let down = |key: i32| unsafe { GetAsyncKeyState(key) as u16 & 0x8000 != 0 };
        down(VK_CONTROL as i32) && down(VK_MENU as i32) && down(P)
    }

    /// Whether a previously perched window is still a valid surface.
    pub fn window_available(hwnd: isize) -> bool {
        let hwnd = hwnd as HWND;
        unsafe { IsWindow(hwnd) != 0 && IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 }
    }

    fn is_shell_class(class: &str) -> bool {
        matches!(
            class,
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        )
    }

    fn window_class(hwnd: HWND) -> String {
        let mut buffer = [0u16; 256];
        let len = unsafe { GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
        String::from_utf16_lossy(&buffer[..len.max(0) as usize])
    }

    fn window_title(hwnd: HWND) -> String {
        let mut buffer = [0u16; 512];
        let len = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
        String::from_utf16_lossy(&buffer[..len.max(0) as usize])
    }

    fn process_name(hwnd: HWND) -> Option<String> {
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid == 0 {
            return None;
        }
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process == 0 {
            return None;
        }
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut len) };
        unsafe {
            CloseHandle(process);
        }
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        path.rsplit(|c| c == '\\' || c == '/')
            .next()
            .map(str::to_owned)
    }

    fn window_bounds(hwnd: HWND) -> Option<RECT> {
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        if unsafe { GetWindowRect(hwnd, &mut rect) } != 0
            && rect.right > rect.left
            && rect.bottom > rect.top
        {
            return Some(rect);
        }
        None
    }

    fn monitor_bounds(hwnd: HWND) -> Option<RECT> {
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        if monitor == 0 {
            return None;
        }
        let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            return None;
        }
        Some(info.rcMonitor)
    }

    fn is_fullscreen(hwnd: HWND) -> bool {
        // A maximized window is not fullscreen. `GetWindowRect` for a maximized
        // window extends past the monitor by its resize border, so comparing
        // the plain window rect (not DWM's visible bounds) also avoids the
        // false positive that DWM bounds cause with auto-hide taskbars.
        if unsafe { IsIconic(hwnd) } != 0 || unsafe { IsZoomed(hwnd) } != 0 {
            return false;
        }
        let (Some(window), Some(monitor)) = (window_bounds(hwnd), monitor_bounds(hwnd)) else {
            return false;
        };
        const TOLERANCE: i32 = 2;
        (window.left - monitor.left).abs() <= TOLERANCE
            && (window.top - monitor.top).abs() <= TOLERANCE
            && (window.right - monitor.right).abs() <= TOLERANCE
            && (window.bottom - monitor.bottom).abs() <= TOLERANCE
    }
}

#[cfg(windows)]
pub use win32::{
    cursor_client_position, foreground_geometry, foreground_window, idle_seconds,
    perch_hotkey_down, set_click_through, window_available,
};

#[cfg(not(windows))]
pub fn cursor_client_position(_window: &Window) -> Option<(f64, f64)> {
    None
}

#[cfg(not(windows))]
pub fn set_click_through(_window: &Window, _click_through: bool) -> bool {
    false
}

#[cfg(not(windows))]
pub fn idle_seconds() -> Option<f64> {
    None
}

#[cfg(not(windows))]
pub fn foreground_window() -> Option<ForegroundWindow> {
    None
}

#[cfg(not(windows))]
pub fn foreground_geometry() -> Option<ForegroundGeometry> {
    None
}

#[cfg(not(windows))]
pub fn window_available(_hwnd: isize) -> bool {
    false
}

#[cfg(not(windows))]
pub fn perch_hotkey_down() -> bool {
    false
}
