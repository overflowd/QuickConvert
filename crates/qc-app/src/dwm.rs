//! Windows DWM dark titlebar & caption color integration for native OS window chrome.

use iced::window;
use iced::Task;

/// Packs an 8-bit RGB triplet into Win32 `COLORREF` (`0x00BBGGRR`).
pub const fn rgb_to_colorref(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// Applies immersive dark mode and matches the Windows 11 titlebar caption/border colors
/// to QuickConvert's Obsidian canvas (`#0D0E10` / `#242830`).
///
/// Safe on Windows 10 (unsupported Win11 attributes return an error `HRESULT` and are ignored).
pub fn apply_dark_titlebar<M: Send + 'static>(id: window::Id) -> Task<M> {
    window::run(id, |w| {
        #[cfg(windows)]
        {
            use iced::window::raw_window_handle::RawWindowHandle;
            if let Ok(handle) = w.window_handle() {
                if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                    apply_dark_titlebar_hwnd(win32.hwnd.get() as *mut core::ffi::c_void);
                }
            }
        }
        #[cfg(not(windows))]
        let _ = w;
    })
    .discard()
}

#[cfg(windows)]
fn apply_dark_titlebar_hwnd(hwnd: *mut core::ffi::c_void) {
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
    };

    let dark_mode: i32 = 1;
    let caption_color: u32 = rgb_to_colorref(13, 14, 16); // #0D0E10
    let border_color: u32 = rgb_to_colorref(36, 40, 48); // #242830
    let text_color: u32 = rgb_to_colorref(240, 242, 245); // #F0F2F5

    // SAFETY: `hwnd` is a live top-level Win32 window handle obtained from winit/iced, and
    // each value pointer points to a valid 4-byte scalar matching the DWM attribute size.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark_mode as *const i32).cast(),
            core::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR as u32,
            (&caption_color as *const u32).cast(),
            core::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            (&border_color as *const u32).cast(),
            core::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR as u32,
            (&text_color as *const u32).cast(),
            core::mem::size_of::<u32>() as u32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_to_colorref_packs_bgr_bytes() {
        assert_eq!(rgb_to_colorref(13, 14, 16), 0x0010_0E0D);
        assert_eq!(rgb_to_colorref(36, 40, 48), 0x0030_2824);
        assert_eq!(rgb_to_colorref(240, 242, 245), 0x00F5_F2F0);
    }
}
