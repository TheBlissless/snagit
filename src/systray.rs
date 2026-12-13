use std::{
    cell::RefCell,
    fs,
    mem::size_of,
    path::PathBuf,
};
use windows::{
    core::{w, Result, PCWSTR},
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::{
            BeginPaint, BitBlt, CreateBitmap, CreateCompatibleBitmap, CreateCompatibleDC,
            CreateDIBSection, CreateFontW, CreateSolidBrush, DeleteDC, DeleteObject, EndPaint,
            FillRect, FrameRect, GetDC, GetTextExtentPoint32W, InvalidateRect, ReleaseDC,
            SelectObject, SetBkMode, SetTextColor, TextOutW, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_QUALITY, DIB_RGB_COLORS, FF_DONTCARE,
            FW_MEDIUM, FW_SEMIBOLD, HBRUSH, HDC, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY,
            TRANSPARENT,
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            Registry::{
                RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
                HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT,
                MOD_CONTROL, MOD_SHIFT, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
                VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_SHIFT,
            },
            Shell::{
                Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
                NOTIFYICONDATAW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
                DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, LoadCursorW, LoadIconW,
                LoadImageW, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassW,
                SetForegroundWindow, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage,
                CS_HREDRAW, CS_VREDRAW, HICON, HWND_TOPMOST, ICONINFO, IDC_ARROW, IDI_APPLICATION,
                IMAGE_ICON, LR_DEFAULTSIZE, LR_LOADFROMFILE, LR_SHARED, MF_CHECKED, MF_ENABLED,
                MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, PM_REMOVE, SWP_NOACTIVATE, SW_SHOW,
                TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND,
                WM_KEYDOWN, WM_LBUTTONDOWN, WM_NULL, WM_PAINT, WM_SYSKEYDOWN, WNDCLASSW,
                WS_EX_TOPMOST, WS_EX_TOOLWINDOW, WS_POPUP,
            },
        },
    },
};

use crate::{
    capture::colorref,
    session::show_info_toast,
};

pub const WM_TRAYICON: u32 = 0x8001;
pub const HOTKEY_ID: i32 = 1;

const MENU_RUN_STARTUP: usize = 1001;
const MENU_SET_HOTKEY: usize = 1002;
const MENU_EXIT: usize = 1003;

const RECORDER_W: i32 = 360;
const RECORDER_H: i32 = 166;

const BTN_SAVE: RECT = RECT {
    left: 20,
    top: 118,
    right: 118,
    bottom: 148,
};
const BTN_DEFAULT: RECT = RECT {
    left: 130,
    top: 118,
    right: 230,
    bottom: 148,
};
const BTN_CANCEL: RECT = RECT {
    left: 242,
    top: 118,
    right: 340,
    bottom: 148,
};

const RUN_KEY_PATH: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE_NAME: PCWSTR = w!("snagit");

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HotkeyConfig {
    pub modifiers: u32,
    pub vk: u32,
}

impl HotkeyConfig {
    pub fn default_config() -> Self {
        Self {
            modifiers: MOD_CONTROL.0 | MOD_ALT.0,
            vk: b'S' as u32,
        }
    }

    pub fn format_label(self) -> String {
        let mut parts = Vec::new();
        if (self.modifiers & MOD_CONTROL.0) != 0 {
            parts.push("Ctrl".to_string());
        }
        if (self.modifiers & MOD_ALT.0) != 0 {
            parts.push("Alt".to_string());
        }
        if (self.modifiers & MOD_SHIFT.0) != 0 {
            parts.push("Shift".to_string());
        }
        let key_name = vk_to_label(self.vk);
        if !key_name.is_empty() {
            parts.push(key_name);
        }
        if parts.is_empty() {
            "Ctrl+Alt+S".to_string()
        } else {
            parts.join("+")
        }
    }
}

fn vk_to_label(vk: u32) -> String {
    if vk == 0 {
        return String::new();
    }
    if (b'A' as u32..=b'Z' as u32).contains(&vk) || (b'0' as u32..=b'9' as u32).contains(&vk) {
        return char::from_u32(vk).unwrap_or('S').to_string();
    }
    if (0x70..=0x87).contains(&vk) {
        return format!("F{}", vk - 0x6F);
    }
    match vk {
        0x20 => "Space".to_string(),
        0x09 => "Tab".to_string(),
        0x0D => "Enter".to_string(),
        0x2E => "Delete".to_string(),
        0x2D => "Insert".to_string(),
        0x24 => "Home".to_string(),
        0x23 => "End".to_string(),
        0x21 => "PageUp".to_string(),
        0x22 => "PageDown".to_string(),
        0x25 => "Left".to_string(),
        0x26 => "Up".to_string(),
        0x27 => "Right".to_string(),
        0x28 => "Down".to_string(),
        0xBA => ";".to_string(),
        0xBB => "=".to_string(),
        0xBC => ",".to_string(),
        0xBD => "-".to_string(),
        0xBE => ".".to_string(),
        0xBF => "/".to_string(),
        0xC0 => "`".to_string(),
        0xDB => "[".to_string(),
        0xDC => "\\".to_string(),
        0xDD => "]".to_string(),
        0xDE => "'".to_string(),
        _ => format!("Key(0x{vk:02X})"),
    }
}

fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk,
        x if x == VK_SHIFT.0 as u32
            || x == VK_LSHIFT.0 as u32
            || x == VK_RSHIFT.0 as u32
            || x == VK_MENU.0 as u32
            || x == VK_LMENU.0 as u32
            || x == VK_RMENU.0 as u32
            || x == VK_CONTROL.0 as u32
            || x == VK_LCONTROL.0 as u32
            || x == VK_RCONTROL.0 as u32
            || x == 0x5B
            || x == 0x5C
    )
}

fn is_key_down_async(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

fn current_modifiers() -> u32 {
    let mut mods = 0u32;
    if is_key_down_async(VK_CONTROL.0 as i32)
        || is_key_down_async(VK_LCONTROL.0 as i32)
        || is_key_down_async(VK_RCONTROL.0 as i32)
    {
        mods |= MOD_CONTROL.0;
    }
    if is_key_down_async(VK_MENU.0 as i32)
        || is_key_down_async(VK_LMENU.0 as i32)
        || is_key_down_async(VK_RMENU.0 as i32)
    {
        mods |= MOD_ALT.0;
    }
    if is_key_down_async(VK_SHIFT.0 as i32)
        || is_key_down_async(VK_LSHIFT.0 as i32)
        || is_key_down_async(VK_RSHIFT.0 as i32)
    {
        mods |= MOD_SHIFT.0;
    }
    mods
}

fn config_file_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("snagit").join("hotkey.cfg"))
}

pub fn load_hotkey_config() -> HotkeyConfig {
    if let Some(path) = config_file_path() {
        if let Ok(content) = fs::read_to_string(path) {
            let mut parts = content.split_whitespace();
            if let (Some(m_str), Some(k_str)) = (parts.next(), parts.next()) {
                if let (Ok(modifiers), Ok(vk)) = (m_str.parse::<u32>(), k_str.parse::<u32>()) {
                    if vk != 0 {
                        return HotkeyConfig { modifiers, vk };
                    }
                }
            }
        }
    }
    HotkeyConfig::default_config()
}

pub fn save_hotkey_config(cfg: HotkeyConfig) {
    if let Some(path) = config_file_path() {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, format!("{} {}", cfg.modifiers, cfg.vk));
    }
}

pub fn apply_hotkey(hwnd: HWND, cfg: HotkeyConfig) -> Result<()> {
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
        RegisterHotKey(
            Some(hwnd),
            HOTKEY_ID,
            HOT_KEY_MODIFIERS(cfg.modifiers),
            cfg.vk,
        )
    }
}

pub fn is_run_on_startup_enabled() -> bool {
    unsafe {
        let mut hkey: HKEY = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_KEY_PATH,
            None,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let mut size: u32 = 0;
        let query_res = RegQueryValueExW(
            hkey,
            RUN_VALUE_NAME,
            None,
            None,
            None,
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);
        query_res.is_ok() && size > 0
    }
}

pub fn set_run_on_startup(enabled: bool) {
    unsafe {
        let mut hkey: HKEY = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_KEY_PATH,
            None,
            KEY_WRITE,
            &mut hkey,
        )
        .is_err()
        {
            return;
        }

        if enabled {
            if let Ok(exe_path) = std::env::current_exe() {
                let quoted = format!("\"{}\"", exe_path.display());
                let wide: Vec<u16> = quoted
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                let bytes = std::slice::from_raw_parts(
                    wide.as_ptr().cast::<u8>(),
                    wide.len() * size_of::<u16>(),
                );
                let _ = RegSetValueExW(hkey, RUN_VALUE_NAME, None, REG_SZ, Some(bytes));
            }
        } else {
            let _ = RegDeleteValueW(hkey, RUN_VALUE_NAME);
        }

        let _ = RegCloseKey(hkey);
    }
}

/// Filesystem locations to probe for an asset, relative to the working
/// directory and the executable (plus two parent levels), mirroring how the
/// portable zip and installer lay out `assets\`.
pub(crate) fn candidate_asset_paths(rel: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        paths.push(cwd.join(rel));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            paths.push(dir.join(rel));
            if let Some(parent1) = dir.parent() {
                paths.push(parent1.join(rel));
                if let Some(parent2) = parent1.parent() {
                    paths.push(parent2.join(rel));
                }
            }
        }
    }
    paths
}

unsafe fn icon_from_png_path(path: &PathBuf) -> Option<HICON> {
    unsafe {
        let img = image::open(path).ok()?.into_rgba8();
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return None;
        }
        let target_w = 32i32;
        let target_h = 32i32;
        let resized = image::imageops::resize(
            &img,
            target_w as u32,
            target_h as u32,
            image::imageops::FilterType::Lanczos3,
        );

        let mut bgra = vec![0u8; (target_w * target_h * 4) as usize];
        for (idx, px) in resized.pixels().enumerate() {
            let a = px[3] as f64 / 255.0;
            let o = idx * 4;
            bgra[o] = (px[2] as f64 * a).round() as u8;
            bgra[o + 1] = (px[1] as f64 * a).round() as u8;
            bgra[o + 2] = (px[0] as f64 * a).round() as u8;
            bgra[o + 3] = px[3];
        }

        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: target_w,
            biHeight: -target_h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
        let color_bmp =
            CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if color_bmp.is_invalid() || bits.is_null() {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return None;
        }
        core::ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), bgra.len());
        let mask_bmp = CreateBitmap(target_w, target_h, 1, 1, None);

        let mut info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp.into(),
        };
        let hicon = CreateIconIndirect(&mut info).ok();

        let _ = DeleteObject(color_bmp.into());
        let _ = DeleteObject(mask_bmp.into());
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
        hicon
    }
}

unsafe fn resolve_tray_icon() -> Result<HICON> {
    unsafe {
        for path in candidate_asset_paths("assets\\icon.ico") {
            if path.exists() {
                let wide: Vec<u16> = path
                    .to_string_lossy()
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                if let Ok(handle) = LoadImageW(
                    None,
                    PCWSTR::from_raw(wide.as_ptr()),
                    IMAGE_ICON,
                    0,
                    0,
                    LR_LOADFROMFILE | LR_DEFAULTSIZE,
                ) {
                    if !handle.is_invalid() {
                        return Ok(HICON(handle.0));
                    }
                }
            }
        }

        for path in candidate_asset_paths("assets\\icon.png") {
            if path.exists() {
                if let Some(hicon) = icon_from_png_path(&path) {
                    return Ok(hicon);
                }
            }
        }

        if let Ok(handle) = LoadImageW(
            None,
            IDI_APPLICATION,
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE | LR_SHARED,
        ) {
            if !handle.is_invalid() {
                return Ok(HICON(handle.0));
            }
        }
        LoadIconW(None, IDI_APPLICATION)
    }
}

pub fn add_tray_icon(hwnd: HWND) -> Result<()> {
    unsafe {
        let hicon = resolve_tray_icon()?;
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAYICON,
            hIcon: hicon,
            ..Default::default()
        };

        let tip: Vec<u16> = "snagit".encode_utf16().collect();
        for (dst, &src) in nid.szTip.iter_mut().zip(tip.iter()) {
            *dst = src;
        }

        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
    Ok(())
}

pub fn remove_tray_icon(hwnd: HWND) {
    unsafe {
        let nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

struct RecorderState {
    draft: HotkeyConfig,
    saved_result: Option<HotkeyConfig>,
    done: bool,
}

thread_local! {
    static RECORDER: RefCell<RecorderState> = RefCell::new(RecorderState {
        draft: HotkeyConfig::default_config(),
        saved_result: None,
        done: false,
    });
}

fn point_in_rect(x: i32, y: i32, r: RECT) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

unsafe fn draw_button(
    hdc: HDC,
    r: RECT,
    label: &str,
    fill: HBRUSH,
    text_col: COLORREF,
    font: HFONT,
) {
    unsafe {
        let border = CreateSolidBrush(colorref(90, 102, 122));
        let _ = FillRect(hdc, &r, fill);
        let _ = FrameRect(hdc, &r, border);
        let old_f = SelectObject(hdc, font.into());
        let _ = SetTextColor(hdc, text_col);
        let wide: Vec<u16> = label.encode_utf16().collect();
        let mut ext = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &wide, &mut ext);
        let tx = r.left + ((r.right - r.left) - ext.cx).max(4) / 2;
        let ty = r.top + ((r.bottom - r.top) - ext.cy).max(2) / 2;
        let _ = TextOutW(hdc, tx, ty, &wide);
        let _ = SelectObject(hdc, old_f);
        let _ = DeleteObject(border.into());
    }
}

unsafe extern "system" fn recorder_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = wparam.0 as u32;
                if vk == VK_ESCAPE.0 as u32 {
                    RECORDER.with(|cell| {
                        let mut st = cell.borrow_mut();
                        st.saved_result = None;
                        st.done = true;
                    });
                    let _ = DestroyWindow(hwnd);
                    return LRESULT(0);
                }
                let mods = current_modifiers();
                if is_modifier_vk(vk) {
                    RECORDER.with(|cell| {
                        let mut st = cell.borrow_mut();
                        if mods != 0 {
                            st.draft.modifiers = mods;
                        }
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                } else {
                    RECORDER.with(|cell| {
                        cell.borrow_mut().draft = HotkeyConfig {
                            modifiers: mods,
                            vk,
                        };
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let x = (lparam.0 as i16) as i32;
                let y = ((lparam.0 >> 16) as i16) as i32;

                if point_in_rect(x, y, BTN_SAVE) {
                    RECORDER.with(|cell| {
                        let mut st = cell.borrow_mut();
                        if st.draft.vk != 0 {
                            st.saved_result = Some(st.draft);
                            st.done = true;
                        }
                    });
                    let _ = DestroyWindow(hwnd);
                } else if point_in_rect(x, y, BTN_DEFAULT) {
                    RECORDER.with(|cell| {
                        cell.borrow_mut().draft = HotkeyConfig::default_config();
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                } else if point_in_rect(x, y, BTN_CANCEL) {
                    RECORDER.with(|cell| {
                        let mut st = cell.borrow_mut();
                        st.saved_result = None;
                        st.done = true;
                    });
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);

                let draft_label = RECORDER.with(|cell| cell.borrow().draft.format_label());

                let back_dc = CreateCompatibleDC(Some(hdc));
                let back_bmp = CreateCompatibleBitmap(hdc, RECORDER_W, RECORDER_H);
                let old_back = SelectObject(back_dc, back_bmp.into());

                let bg_brush: HBRUSH = CreateSolidBrush(colorref(30, 34, 42));
                let box_brush: HBRUSH = CreateSolidBrush(colorref(20, 23, 29));
                let border_brush: HBRUSH = CreateSolidBrush(colorref(13, 148, 136));
                let save_brush: HBRUSH = CreateSolidBrush(colorref(13, 148, 136));
                let neutral_brush: HBRUSH = CreateSolidBrush(colorref(51, 59, 74));

                let full_rect = RECT {
                    left: 0,
                    top: 0,
                    right: RECORDER_W,
                    bottom: RECORDER_H,
                };
                let _ = FillRect(back_dc, &full_rect, bg_brush);
                let _ = FrameRect(back_dc, &full_rect, border_brush);

                let title_font = CreateFontW(
                    -16,
                    0,
                    0,
                    0,
                    FW_SEMIBOLD.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    DEFAULT_QUALITY,
                    FF_DONTCARE.0 as u32,
                    w!("Segoe UI"),
                );
                let body_font = CreateFontW(
                    -13,
                    0,
                    0,
                    0,
                    FW_MEDIUM.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    DEFAULT_QUALITY,
                    FF_DONTCARE.0 as u32,
                    w!("Segoe UI"),
                );

                let _ = SetBkMode(back_dc, TRANSPARENT);
                let old_f = SelectObject(back_dc, title_font.into());
                let _ = SetTextColor(back_dc, colorref(255, 255, 255));
                let heading: Vec<u16> = "Edit Capture Hotkey".encode_utf16().collect();
                let mut ext = SIZE::default();
                let _ = GetTextExtentPoint32W(back_dc, &heading, &mut ext);
                let _ = TextOutW(back_dc, (RECORDER_W - ext.cx).max(16) / 2, 16, &heading);
                let _ = SelectObject(back_dc, old_f);

                let pill_box = RECT {
                    left: 20,
                    top: 44,
                    right: RECORDER_W - 20,
                    bottom: 80,
                };
                let _ = FillRect(back_dc, &pill_box, box_brush);

                let old_bf = SelectObject(back_dc, body_font.into());
                let _ = SetTextColor(back_dc, colorref(45, 212, 191));
                let combo_w: Vec<u16> = draft_label.encode_utf16().collect();
                let mut c_ext = SIZE::default();
                let _ = GetTextExtentPoint32W(back_dc, &combo_w, &mut c_ext);
                let _ = TextOutW(back_dc, (RECORDER_W - c_ext.cx).max(16) / 2, 54, &combo_w);

                let _ = SetTextColor(back_dc, colorref(148, 163, 184));
                let sub: Vec<u16> = "Hold Ctrl/Alt/Shift + press any key, then Save"
                    .encode_utf16()
                    .collect();
                let mut s_ext = SIZE::default();
                let _ = GetTextExtentPoint32W(back_dc, &sub, &mut s_ext);
                let _ = TextOutW(back_dc, (RECORDER_W - s_ext.cx).max(16) / 2, 88, &sub);
                let _ = SelectObject(back_dc, old_bf);

                draw_button(
                    back_dc,
                    BTN_SAVE,
                    "Save",
                    save_brush,
                    colorref(255, 255, 255),
                    body_font,
                );
                draw_button(
                    back_dc,
                    BTN_DEFAULT,
                    "Default",
                    neutral_brush,
                    colorref(241, 245, 249),
                    body_font,
                );
                draw_button(
                    back_dc,
                    BTN_CANCEL,
                    "Cancel",
                    neutral_brush,
                    colorref(203, 213, 225),
                    body_font,
                );

                let _ = BitBlt(
                    hdc,
                    0,
                    0,
                    RECORDER_W,
                    RECORDER_H,
                    Some(back_dc),
                    0,
                    0,
                    SRCCOPY,
                );
                let _ = SelectObject(back_dc, old_back);
                let _ = DeleteObject(back_bmp.into());
                let _ = DeleteDC(back_dc);

                let _ = DeleteObject(title_font.into());
                let _ = DeleteObject(body_font.into());
                let _ = DeleteObject(bg_brush.into());
                let _ = DeleteObject(box_brush.into());
                let _ = DeleteObject(border_brush.into());
                let _ = DeleteObject(save_brush.into());
                let _ = DeleteObject(neutral_brush.into());
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                RECORDER.with(|cell| {
                    cell.borrow_mut().done = true;
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn prompt_new_hotkey(owner: HWND, current: HotkeyConfig) -> Option<HotkeyConfig> {
    unsafe {
        let _ = UnregisterHotKey(Some(owner), HOTKEY_ID);

        RECORDER.with(|cell| {
            let mut st = cell.borrow_mut();
            st.draft = current;
            st.saved_result = None;
            st.done = false;
        });

        let Ok(instance) = GetModuleHandleW(None) else {
            let _ = apply_hotkey(owner, current);
            return None;
        };

        let class_name: PCWSTR = w!("SnagitHotkeyRecorderClass");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(recorder_wnd_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: CreateSolidBrush(colorref(30, 34, 42)),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let x = (pt.x - RECORDER_W / 2).max(20);
        let y = (pt.y - RECORDER_H / 2).max(20);

        let Ok(rec_hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name,
            w!("Set Hotkey"),
            WS_POPUP,
            x,
            y,
            RECORDER_W,
            RECORDER_H,
            Some(owner),
            None,
            Some(instance.into()),
            None,
        ) else {
            let _ = apply_hotkey(owner, current);
            return None;
        };

        let _ = ShowWindow(rec_hwnd, SW_SHOW);
        let _ = SetWindowPos(
            rec_hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            RECORDER_W,
            RECORDER_H,
            SWP_NOACTIVATE,
        );
        let _ = SetForegroundWindow(rec_hwnd);
        let _ = InvalidateRect(Some(rec_hwnd), None, false);

        let mut msg = MSG::default();
        loop {
            let is_done = RECORDER.with(|cell| cell.borrow().done);
            if is_done {
                break;
            }
            if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).into() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            } else {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        let captured = RECORDER.with(|cell| cell.borrow().saved_result);
        let active_cfg = captured.unwrap_or(current);
        let _ = apply_hotkey(owner, active_cfg);
        captured
    }
}

pub fn show_tray_menu(hwnd: HWND, current_hotkey: &mut HotkeyConfig) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };

        let startup_checked = is_run_on_startup_enabled();
        let startup_flags = MF_STRING
            | MF_ENABLED
            | if startup_checked {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
        let _ = AppendMenuW(
            menu,
            startup_flags,
            MENU_RUN_STARTUP,
            w!("Run on Startup"),
        );

        let hotkey_label = format!("Set Hotkey ({})", current_hotkey.format_label());
        let hotkey_wide: Vec<u16> = hotkey_label
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let _ = AppendMenuW(
            menu,
            MF_STRING | MF_ENABLED,
            MENU_SET_HOTKEY,
            PCWSTR::from_raw(hotkey_wide.as_ptr()),
        );

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING | MF_ENABLED, MENU_EXIT, w!("Exit"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);

        let cmd = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );

        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);

        match cmd.0 as usize {
            MENU_RUN_STARTUP => {
                set_run_on_startup(!startup_checked);
            }
            MENU_SET_HOTKEY => {
                if let Some(new_cfg) = prompt_new_hotkey(hwnd, *current_hotkey) {
                    *current_hotkey = new_cfg;
                    save_hotkey_config(new_cfg);
                    let label = new_cfg.format_label();
                    show_info_toast("Hotkey updated", &format!("Capture shortcut: {label}"));
                }
            }
            MENU_EXIT => {
                PostQuitMessage(0);
            }
            _ => {}
        }
    }
}