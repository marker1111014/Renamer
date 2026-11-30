use slint::winit_030::winit::window::Window;

/// Enables Windows 10/11 dark mode window frame / titlebar on supported systems.
#[cfg(target_os = "windows")]
pub fn apply_windows_dark_titlebar(window: &Window) {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};

    if let Ok(handle) = window.window_handle()
        && let RawWindowHandle::Win32(win32) = handle.as_raw()
    {
        let hwnd = win32.hwnd.get() as HWND;
        let dark: i32 = 1;
        // SAFETY: `hwnd` is a valid top-level Win32 window handle obtained from winit,
        // and `dark` is a stack-allocated 4-byte Win32 BOOL passed with its exact byte size.
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as _,
                (&raw const dark).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn apply_windows_dark_titlebar(_window: &Window) {}
