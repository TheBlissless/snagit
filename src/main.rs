#![windows_subsystem = "windows"]

mod capture;
mod ocr;
mod session;
mod systray;

use std::cell::{Cell, RefCell};
use windows::{
    core::{w, Error, Result, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::ValidateRect,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            Input::KeyboardAndMouse::{GetKeyState, UnregisterHotKey, VK_ESCAPE},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, LoadCursorW,
                PostQuitMessage, RegisterClassW, ShowWindow, TranslateMessage, CS_HREDRAW,
                CS_VREDRAW, IDC_ARROW, MSG, SW_HIDE, WM_CLOSE, WM_DESTROY, WM_HOTKEY, WM_PAINT,
                WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPEDWINDOW,
            },
        },
    },
};

use session::{
    close_session, close_text_result, close_toast, handle_escape, has_active_session,
    open_frozen_pill_session,
};
use systray::{
    add_tray_icon, apply_hotkey, load_hotkey_config, remove_tray_icon, show_tray_menu,
    HotkeyConfig, HOTKEY_ID, WM_TRAYICON,
};

thread_local! {
    static CURRENT_HOTKEY: RefCell<HotkeyConfig> = const { RefCell::new(HotkeyConfig { modifiers: 0, vk: 0 }) };
    static ESCAPE_HELD: Cell<bool> = const { Cell::new(false) };
}

extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_HOTKEY => {
                if wparam.0 as i32 == HOTKEY_ID {
                    if let Ok(instance) = GetModuleHandleW(None) {
                        if let Err(err) = open_frozen_pill_session(instance.into()) {
                            eprintln!("Failed to open frozen session: {err}");
                        }
                    }
                }
                LRESULT(0)
            }
            WM_TRAYICON => {
                let event = (lparam.0 & 0xFFFF) as u32;
                if event == WM_RBUTTONUP {
                    CURRENT_HOTKEY.with(|cell| {
                        let mut cfg = *cell.borrow();
                        show_tray_menu(hwnd, &mut cfg);
                        *cell.borrow_mut() = cfg;
                    });
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                LRESULT(0)
            }
            WM_DESTROY => {
                close_session();
                close_text_result();
                close_toast();
                remove_tray_icon(hwnd);
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn main() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let instance = GetModuleHandleW(None)?;
        let class_name: PCWSTR = w!("SnagitTrayWindowClass");

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class_name,
            ..Default::default()
        };

        if RegisterClassW(&wc) == 0 {
            return Err(Error::from_thread());
        }

        let hwnd = CreateWindowExW(
            Default::default(),
            class_name,
            w!("snagit"),
            WS_OVERLAPPEDWINDOW,
            100,
            100,
            800,
            600,
            None,
            None,
            Some(instance.into()),
            None,
        )?;

        let initial_hotkey = load_hotkey_config();
        CURRENT_HOTKEY.with(|cell| *cell.borrow_mut() = initial_hotkey);

        add_tray_icon(hwnd)?;
        apply_hotkey(hwnd, initial_hotkey)?;

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).into() {
            let escape_down = (GetKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0;
            if escape_down && has_active_session() {
                ESCAPE_HELD.with(|held| {
                    if !held.get() {
                        held.set(true);
                        handle_escape();
                    }
                });
                continue;
            }
            ESCAPE_HELD.with(|held| held.set(false));
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        Ok(())
    }
}