//! The plug-in's window on Windows, in Pro Wave's own process. A top-level window holds a child
//! view that the plug-in draws into (CLAP `win32` API, VST3 `HWND`). Closing the window only
//! hides it, so the plug-in keeps its view and reopening is instant.
//!
//! Every call here is on the UI thread, which is also where window messages are dispatched.

use crate::EditorParent;
use std::ffi::c_void;
use std::sync::Once;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, IsWindowVisible,
    RegisterClassExW, SetWindowPos, SetWindowTextW, ShowWindow, CW_USEDEFAULT, SWP_NOMOVE,
    SWP_NOZORDER, SW_HIDE, SW_SHOWNORMAL, WM_CLOSE, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const CLASS: &str = "ProWaveEditorWindow";
/// The size before the plug-in says how big its view is.
const START_W: i32 = 480;
const START_H: i32 = 320;

/// A NUL-terminated UTF-16 string for a Win32 call.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Closing the window hides it; the plug-in's view stays attached until Pro Wave quits.
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_CLOSE {
        // SAFETY: `hwnd` is the window this procedure was called for.
        unsafe { ShowWindow(hwnd, SW_HIDE) };
        return 0;
    }
    // SAFETY: forwarded unchanged from the system's call.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// Registers the window class once. A failed registration shows up as a failed window creation.
fn register_class(instance: *mut c_void) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let class = wide(CLASS);
        let class_info = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        // SAFETY: `class_info` and the class name it points to outlive this call.
        unsafe { RegisterClassExW(&class_info) };
    });
}

/// The module handle of this program, for window classes and windows.
fn instance() -> *mut c_void {
    // SAFETY: a null name asks for the handle of the program itself.
    unsafe { GetModuleHandleW(std::ptr::null()) }
}

/// One plug-in window: the top-level window and the child view the plug-in draws into.
pub(crate) struct Window {
    top: HWND,
    view: HWND,
}

// SAFETY: a `Window` is only created, shown, resized and destroyed on the UI thread. It is moved
// between threads only inside the instance's lock, and every access to it happens on that thread.
unsafe impl Send for Window {}

impl Window {
    /// A hidden window titled `title`. `None` if Windows refuses to make it.
    pub(crate) fn new(title: &str) -> Option<Window> {
        let module = instance();
        register_class(module);
        let class = wide(CLASS);
        let name = wide(title);
        // SAFETY: the strings are NUL-terminated and outlive the call; the parent is null.
        let top = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                name.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                START_W,
                START_H,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                module,
                std::ptr::null(),
            )
        };
        if top.is_null() {
            return None;
        }
        let static_class = wide("STATIC");
        // SAFETY: as above; the child is owned by `top` and sized to the window's client area.
        let view = unsafe {
            CreateWindowExW(
                0,
                static_class.as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE,
                0,
                0,
                START_W,
                START_H,
                top,
                std::ptr::null_mut(),
                module,
                std::ptr::null(),
            )
        };
        if view.is_null() {
            // SAFETY: `top` was made above and is not used again.
            unsafe { DestroyWindow(top) };
            return None;
        }
        Some(Window { top, view })
    }

    /// The parent the plug-in's view is attached to.
    pub(crate) fn editor_parent(&self) -> EditorParent {
        EditorParent::Win32(self.view as *mut c_void)
    }

    pub(crate) fn set_title(&self, title: &str) {
        let text = wide(title);
        // SAFETY: `text` is NUL-terminated and lives for the call.
        unsafe { SetWindowTextW(self.top, text.as_ptr()) };
    }

    /// Sizes the window so that its client area is `width` by `height` pixels.
    pub(crate) fn set_plugin_size(&self, width: u32, height: u32) {
        let (w, h) = (width.max(1) as i32, height.max(1) as i32);
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        // SAFETY: `rect` is a valid RECT for the call; the window has no menu.
        unsafe { AdjustWindowRectEx(&mut rect, WS_OVERLAPPEDWINDOW, 0, 0) };
        // SAFETY: both windows are live; the flags keep the position and the stacking order.
        unsafe {
            SetWindowPos(
                self.top,
                std::ptr::null_mut(),
                0,
                0,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOMOVE | SWP_NOZORDER,
            );
            SetWindowPos(self.view, std::ptr::null_mut(), 0, 0, w, h, SWP_NOZORDER);
        }
    }

    pub(crate) fn show(&self) {
        // SAFETY: the window is live.
        unsafe { ShowWindow(self.top, SW_SHOWNORMAL) };
    }

    pub(crate) fn hide(&self) {
        // SAFETY: the window is live.
        unsafe { ShowWindow(self.top, SW_HIDE) };
    }

    pub(crate) fn is_visible(&self) -> bool {
        // SAFETY: the window is live.
        unsafe { IsWindowVisible(self.top) != 0 }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: the window is destroyed once, here; the plug-in's view was detached before
        // this by its host (see the instance's editor close).
        unsafe { DestroyWindow(self.top) };
    }
}

#[cfg(test)]
mod tests {
    use super::wide;

    #[test]
    fn wide_strings_are_nul_terminated_utf16() {
        assert_eq!(wide("ab"), vec![b'a' as u16, b'b' as u16, 0]);
        assert_eq!(wide(""), vec![0]);
    }
}
