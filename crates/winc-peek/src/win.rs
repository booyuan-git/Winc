//! Windows-specific implementation of `winc-peek`.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    DVASPECT_CONTENT, FORMATETC, IDataObject, IServiceProvider, STGMEDIUM, TYMED_HGLOBAL,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentThreadId};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::Shell::{
    DragQueryFileW, HDROP, IShellBrowser, IShellWindows, IWebBrowserApp, SID_STopLevelBrowser,
    SVGIO_SELECTION, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, FindWindowExW, GUITHREADINFO, GetClassNameW,
    GetForegroundWindow, GetGUIThreadInfo, GetMessageW, GetWindowThreadProcessId, IsWindowVisible,
    KBDLLHOOKSTRUCT, MSG, PostMessageW, PostThreadMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_CLOSE, WM_KEYDOWN, WM_SYSKEYDOWN,
};
use windows::core::{Interface, w};

/// Custom thread message posted from the keyboard hook to the main loop.
const WM_APP_TOGGLE_PREVIEW: u32 = WM_APP + 1;

/// Main UI thread ID that owns the message loop.
static MAIN_THREAD_ID: AtomicU32 = AtomicU32::new(0);

/// Process ID of the currently running `winc.exe --preview` window, if any.
static PREVIEW_PID: AtomicU32 = AtomicU32::new(0);

/// Starts the single-instance Spacebar quick-preview daemon.
pub fn run() {
    // SAFETY: Creating a named mutex for single-instance enforcement is valid on Windows.
    let _mutex = unsafe { CreateMutexW(None, false, w!("Local\\WincPeekSingleton")) };
    // SAFETY: Checking `GetLastError` immediately after `CreateMutexW`.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return;
    }

    // SAFETY: Initializing STA COM on the main thread for `IShellWindows`.
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let com_ok = com_hr.is_ok();

    // SAFETY: `GetCurrentThreadId` has no preconditions.
    let thread_id = unsafe { GetCurrentThreadId() };
    MAIN_THREAD_ID.store(thread_id, Ordering::Release);

    // SAFETY: `GetModuleHandleW(None)` returns the current executable module handle.
    let module = unsafe { GetModuleHandleW(None) }.ok();
    // SAFETY: Installing a process-owned low-level keyboard hook on the thread running a message loop.
    let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), module.map(Into::into), 0) };
    let Ok(hook) = hook else {
        if com_ok {
            // SAFETY: Paired with successful `CoInitializeEx`.
            unsafe { CoUninitialize() };
        }
        return;
    };

    let mut preview_child: Option<Child> = None;
    let mut msg = MSG::default();

    // SAFETY: Standard Win32 message loop for this thread.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        if msg.message == WM_APP_TOGGLE_PREVIEW {
            let fg = HWND(msg.wParam.0 as *mut _);
            handle_toggle_preview(fg, &mut preview_child);
            continue;
        }
        // SAFETY: Dispatching the message retrieved by `GetMessageW`.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // SAFETY: Cleaning up the hook installed above.
    unsafe {
        let _ = UnhookWindowsHookEx(hook);
    }
    if com_ok {
        // SAFETY: Paired with successful `CoInitializeEx`.
        unsafe { CoUninitialize() };
    }
}

/// Low-level keyboard hook callback.
///
/// Only performs fast window-class and focus-control checks so Windows never
/// times out the hook; COM selection lookup and process spawning run on the
/// main message loop thread via `WM_APP_TOGGLE_PREVIEW`.
unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
        // SAFETY: For `code >= 0`, `lparam` points to a valid `KBDLLHOOKSTRUCT`.
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if kb.vkCode == u32::from(VK_SPACE.0) && !any_modifier_down() {
            // SAFETY: `GetForegroundWindow` is safe to call from a hook.
            let fg = unsafe { GetForegroundWindow() };
            if !fg.is_invalid() && should_intercept(fg) {
                let tid = MAIN_THREAD_ID.load(Ordering::Acquire);
                if tid != 0 {
                    // SAFETY: Posting a custom message to the main loop thread.
                    let _ = unsafe {
                        PostThreadMessageW(
                            tid,
                            WM_APP_TOGGLE_PREVIEW,
                            WPARAM(fg.0 as usize),
                            LPARAM(0),
                        )
                    };
                    return LRESULT(1);
                }
            }
        }
    }
    // SAFETY: Forwarding unhandled events down the hook chain.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Returns `true` if Ctrl, Alt, Shift, or Win is currently pressed.
fn any_modifier_down() -> bool {
    let keys = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN];
    keys.iter().any(|vk| {
        // SAFETY: `GetAsyncKeyState` accepts any virtual key code.
        (unsafe { GetAsyncKeyState(i32::from(vk.0)) } as u16 & 0x8000) != 0
    })
}

/// Returns `true` when bare Space should toggle or close the Winc preview.
fn should_intercept(fg: HWND) -> bool {
    let active_pid = window_pid(fg);
    let preview_pid = PREVIEW_PID.load(Ordering::Acquire);
    if preview_pid != 0 && active_pid == preview_pid {
        return true;
    }

    let class = window_class(fg);
    let allowed = matches!(
        class.as_str(),
        "CabinetWClass" | "ExploreWClass" | "Progman" | "WorkerW"
    );
    if !allowed {
        return false;
    }

    // Do not hijack Space while the user is renaming a file or typing in a search box.
    !focus_is_text_input(fg)
}

/// Returns the owning process ID for `hwnd`.
fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid mutable pointer.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

/// Returns the Win32 class name of `hwnd`.
fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: `buf` is a writable UTF-16 buffer of length `buf.len()`.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

/// Returns `true` if the focused child control in `hwnd`'s thread accepts text input.
fn focus_is_text_input(hwnd: HWND) -> bool {
    // SAFETY: Passing `None` for the PID pointer is allowed.
    let tid = unsafe { GetWindowThreadProcessId(hwnd, None) };
    if tid == 0 {
        return false;
    }
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `cbSize` is properly initialized.
    if unsafe { GetGUIThreadInfo(tid, &mut info) }.is_err() {
        return false;
    }
    if info.hwndFocus.is_invalid() {
        return false;
    }
    let focus_class = window_class(info.hwndFocus);
    matches!(
        focus_class.as_str(),
        "Edit" | "ComboBox" | "RichEdit" | "RichEdit20W" | "RICHEDIT50W" | "SearchEditBox" | "Scintilla"
    )
}

/// Handles a toggle request on the main thread.
fn handle_toggle_preview(fg: HWND, child: &mut Option<Child>) {
    // Reap exited preview process if it already closed.
    if let Some(c) = child.as_mut()
        && !matches!(c.try_wait(), Ok(None))
    {
        *child = None;
        PREVIEW_PID.store(0, Ordering::Release);
    }

    // If the preview window itself is foreground, close it cleanly on Space.
    let preview_pid = PREVIEW_PID.load(Ordering::Acquire);
    if preview_pid != 0 && window_pid(fg) == preview_pid {
        // SAFETY: Posting `WM_CLOSE` politely asks the preview window to exit.
        let _ = unsafe { PostMessageW(Some(fg), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        return;
    }

    let Some(path) = selected_path_for_window(fg) else {
        return;
    };
    if !path.is_file() {
        return;
    }

    // Replace any previous preview instance so only one quick-preview window stays open.
    if let Some(mut prev) = child.take() {
        let _ = prev.kill();
        let _ = prev.wait();
        PREVIEW_PID.store(0, Ordering::Release);
    }

    if let Some(proc) = spawn_preview(&path) {
        PREVIEW_PID.store(proc.id(), Ordering::Release);
        *child = Some(proc);
    }
}

/// Spawns `winc.exe --preview "<path>"` from the sibling directory or `PATH`.
fn spawn_preview(path: &Path) -> Option<Child> {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("winc.exe")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("winc.exe"));

    Command::new(exe).arg("--preview").arg(path).spawn().ok()
}

/// Finds the active `ShellTabWindowClass` child window inside a Windows 11 tabbed Explorer window.
fn find_active_explorer_tab(fg: HWND) -> Option<HWND> {
    let mut prev: Option<HWND> = None;
    let mut first: Option<HWND> = None;
    loop {
        // SAFETY: Enumerating child windows of `fg` matching `ShellTabWindowClass`.
        let Ok(child) = (unsafe { FindWindowExW(Some(fg), prev, w!("ShellTabWindowClass"), None) })
        else {
            break;
        };
        if child.is_invalid() {
            break;
        }
        if first.is_none() {
            first = Some(child);
        }
        // SAFETY: Checking visibility of a valid child window handle.
        if unsafe { IsWindowVisible(child) }.as_bool() {
            return Some(child);
        }
        prev = Some(child);
    }
    first
}

/// Queries the first selected file path in File Explorer or on the Desktop via COM.
fn selected_path_for_window(fg: HWND) -> Option<PathBuf> {
    let class = window_class(fg);
    let is_desktop = matches!(class.as_str(), "Progman" | "WorkerW");

    // SAFETY: COM is initialized on this thread as STA.
    let shell_windows: IShellWindows =
        unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }.ok()?;

    if is_desktop {
        let empty = VARIANT::default();
        let mut hwnd_out = 0i32;
        // SAFETY: Valid `VARIANT` pointers and output HWND pointer.
        let dispatch = unsafe {
            shell_windows.FindWindowSW(
                &empty,
                &empty,
                SWC_DESKTOP,
                &mut hwnd_out,
                SWFO_NEEDDISPATCH,
            )
        }
        .ok()?;
        let browser: IWebBrowserApp = dispatch.cast().ok()?;
        return first_selected_file(&browser);
    }

    let active_tab = find_active_explorer_tab(fg);

    // SAFETY: Calling `Count` on a valid `IShellWindows` interface.
    let count = unsafe { shell_windows.Count() }.ok()?;
    for index in 0..count {
        let idx = VARIANT::from(index);
        // SAFETY: Passing a valid `VT_I4` `VARIANT`.
        let Ok(dispatch) = (unsafe { shell_windows.Item(&idx) }) else {
            continue;
        };
        let Ok(browser) = dispatch.cast::<IWebBrowserApp>() else {
            continue;
        };
        // SAFETY: Querying the top-level window handle for this Explorer window.
        let Ok(handle) = (unsafe { browser.HWND() }) else {
            continue;
        };
        if handle.0 != fg.0 as isize {
            continue;
        }
        let Ok(provider) = browser.cast::<IServiceProvider>() else {
            continue;
        };
        // SAFETY: Querying `IShellBrowser` via `SID_STopLevelBrowser`.
        let Ok(shell_browser) = (unsafe { provider.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) }) else {
            continue;
        };
        if let Some(active_tab) = active_tab {
            // SAFETY: Valid `IShellBrowser`.
            let Ok(tab_hwnd) = (unsafe { shell_browser.GetWindow() }) else {
                continue;
            };
            if tab_hwnd != active_tab {
                continue;
            }
        }
        return first_selected_file_from_browser(&shell_browser);
    }

    None
}

/// Extracts the first selected file path from an `IWebBrowserApp` shell view.
fn first_selected_file(browser: &IWebBrowserApp) -> Option<PathBuf> {
    let provider: IServiceProvider = browser.cast().ok()?;
    // SAFETY: Querying `IShellBrowser` via `SID_STopLevelBrowser`.
    let shell_browser: IShellBrowser =
        unsafe { provider.QueryService(&SID_STopLevelBrowser) }.ok()?;
    first_selected_file_from_browser(&shell_browser)
}

/// Extracts the first selected file path from an `IShellBrowser`.
fn first_selected_file_from_browser(shell_browser: &IShellBrowser) -> Option<PathBuf> {
    // SAFETY: Valid `IShellBrowser`.
    let view = unsafe { shell_browser.QueryActiveShellView() }.ok()?;
    // SAFETY: Valid `IShellView`.
    let data: IDataObject = unsafe { view.GetItemObject(SVGIO_SELECTION) }.ok()?;

    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };

    // SAFETY: Calling `GetData` with a valid `FORMATETC`.
    let mut medium: STGMEDIUM = unsafe { data.GetData(&format) }.ok()?;
    let path = {
        // SAFETY: `tymed` was requested as `TYMED_HGLOBAL`.
        let hglobal = unsafe { medium.u.hGlobal };
        let hdrop = HDROP(hglobal.0);
        // SAFETY: Querying file count in the `HDROP`.
        let file_count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, None) };
        if file_count == 0 {
            None
        } else {
            // SAFETY: Querying required buffer length for index 0.
            let len = unsafe { DragQueryFileW(hdrop, 0, None) };
            let mut buf = vec![0u16; len as usize + 1];
            // SAFETY: Reading the file path into `buf`.
            let written = unsafe { DragQueryFileW(hdrop, 0, Some(&mut buf)) };
            if written == 0 {
                None
            } else {
                Some(PathBuf::from(String::from_utf16_lossy(&buf[..written as usize])))
            }
        }
    };

    // SAFETY: Releasing the `STGMEDIUM` returned by `GetData`.
    unsafe { ReleaseStgMedium(&mut medium) };
    path
}
