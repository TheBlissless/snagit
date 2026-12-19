use std::{
    cell::{Cell, RefCell},
    mem::size_of,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use image::RgbaImage;
use windows::{
    core::{w, Result, PCWSTR},
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::{
            BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection,
            CreateFontW, CreatePen, CreateSolidBrush, DeleteDC, DeleteObject, EndPaint, ExtCreatePen,
            FillRect, GetDC, GetStockObject, GetTextExtentPoint32W, InvalidateRect, LineTo,
            LOGBRUSH, MoveToEx, Polyline, ReleaseDC, SelectObject, SetBkColor, SetBkMode,
            SetTextColor, TextOutW, UpdateWindow, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
            BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, BS_SOLID, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
            DEFAULT_GUI_FONT, DEFAULT_QUALITY, DIB_RGB_COLORS, FF_DONTCARE, FW_MEDIUM, FW_SEMIBOLD,
            HBRUSH, HDC, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PEN_STYLE, PS_ENDCAP_ROUND, PS_GEOMETRIC,
            PS_JOIN_ROUND, PS_SOLID, SRCCOPY, TRANSPARENT,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{EM_SETMARGINS, EM_SETSEL},
            Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, SetFocus},
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                AdjustWindowRect, CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyIcon,
                DestroyWindow, DrawIconEx, GetClientRect, GetCursorPos, GetSystemMetrics,
                GetWindowRect, HICON, KillTimer, LoadCursorW, LoadImageW, MoveWindow, PostMessageW,
                RegisterClassW, SendMessageW, SetCursor, SetForegroundWindow, SetTimer,
                SetWindowPos, SetWindowTextW, SetWindowsHookExW, ShowWindow, SystemParametersInfoW,
                UnhookWindowsHookEx, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW,
                DI_NORMAL, EC_LEFTMARGIN, EC_RIGHTMARGIN, IMAGE_ICON, LR_LOADFROMFILE,
                ES_AUTOVSCROLL, ES_MULTILINE, ES_NOHIDESEL, ES_WANTRETURN, HHOOK, HWND_TOPMOST,
                IDC_ARROW, IDC_HAND, MSLLHOOKSTRUCT, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
                SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOSIZE, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, ULW_ALPHA,
                WH_MOUSE_LL, WINDOW_STYLE, WM_CLOSE, WM_CTLCOLOREDIT, WM_DESTROY, WM_ERASEBKGND,
                WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT,
                WM_SETFONT, WM_SETCURSOR, WM_SIZE, WM_TIMER, WNDCLASSW, WS_CAPTION, WS_CHILD,
                WS_EX_CLIENTEDGE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
                WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
                WS_VISIBLE, WS_VSCROLL,
            },
        },
    },
};

use crate::{
    capture::{
        capture_frozen_displays, colorref, copy_rgba_to_clipboard, copy_text_to_clipboard,
        crop_freehand_image, crop_rect_image, save_rgba_screenshot, screen_pixel_color,
        FrozenCapture,
    },
    ocr::recognize_text,
    systray::candidate_asset_paths,
};

const PILL_WIDTH: i32 = 448;
const PILL_HEIGHT: i32 = 44;
const PILL_RADIUS: f64 = 8.0;
const BTN_RADIUS: f64 = 5.0;
const PILL_BTN_COUNT: i32 = 7;

const COMPACT_PILL_WIDTH: i32 = 330;
const COMPACT_PILL_BTN_COUNT: i32 = 3;

/// Drawn size of the pill button icons (source assets are 32x32).
const PILL_ICON_SIZE: i32 = 32;

fn pill_icon_size_for_slot(_slot: i32) -> i32 {
    PILL_ICON_SIZE
}

/// Per-slot glyph names in `assets\`, one per full-pill button in order.
const PILL_ICON_FILES: [&str; PILL_BTN_COUNT as usize] = [
    "square.ico",
    "freehand.ico",
    "singledisplay.ico",
    "multidisplay.ico",
    "colorpicker.ico",
    "ocr.ico",
    "x.ico",
];

const HINT_WIDTH: i32 = 198;
const HINT_HEIGHT: i32 = 70;
const HINT_RADIUS: f64 = 8.0;
const HINT_OFFSET_X: i32 = 18;
const HINT_OFFSET_Y: i32 = 22;

const PREVIEW_BOX_W: i32 = 304;
const PREVIEW_BOX_H: i32 = 304;
const PREVIEW_MAX_W: u32 = 300;
const PREVIEW_MAX_H: u32 = 300;
const TOAST_WIDTH: i32 = 332;
const TOAST_HEIGHT: i32 = 372;
const TOAST_RADIUS: f64 = 8.0;
const TOAST_TIMER_ID: usize = 42;
const TOAST_DURATION_MS: u32 = 3500;
const FREEZE_DEBOUNCE_TIMER_ID: usize = 43;
const FREEZE_DEBOUNCE_MS: u32 = 500;

// Private pill message: the color picker saved a color with a left click and
// wants the whole session torn down (WM_APP + 1).
const WM_APP_CLOSE_SESSION: u32 = 0x8001;

const MA_NOACTIVATE: isize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptureMode {
    Rectangle,
    Freehand,
    OneDisplay,
    AllDisplays,
    ColorPicker,
    CopyText,
}

impl CaptureMode {
    fn slot(self) -> i32 {
        match self {
            CaptureMode::Rectangle => 0,
            CaptureMode::Freehand => 1,
            CaptureMode::OneDisplay => 2,
            CaptureMode::AllDisplays => 3,
            CaptureMode::ColorPicker => 4,
            CaptureMode::CopyText => 5,
        }
    }

    fn from_slot(slot: i32) -> Option<Self> {
        match slot {
            0 => Some(CaptureMode::Rectangle),
            1 => Some(CaptureMode::Freehand),
            2 => Some(CaptureMode::OneDisplay),
            3 => Some(CaptureMode::AllDisplays),
            4 => Some(CaptureMode::ColorPicker),
            5 => Some(CaptureMode::CopyText),
            _ => None,
        }
    }
}

struct SessionState {
    overlay_hwnd: HWND,
    pill_hwnd: HWND,
    hint_hwnd: HWND,
    mouse_hook: HHOOK,
    frozen: FrozenCapture,
    mode: CaptureMode,
    previous_mode: CaptureMode,   // <-- new: mode to return to after ColorPicker
    hovered_slot: Option<i32>,
    dragging_selection: bool,
    drag_start: POINT,
    drag_current: POINT,
    freehand_points: Vec<POINT>,
    hovered_display: Option<usize>,
    dragging_pill: bool,
    pill_drag_offset: POINT,
    color_frozen: bool,
}

struct ToastPreview {
    w: i32,
    h: i32,
    /// Top-down 32-bit BGRA pixels
    bgra: Vec<u8>,
}

struct ToastState {
    hwnd: HWND,
    x: i32,
    y: i32,
    title: String,
    subtitle: String,
    file_path: Option<PathBuf>,
    preview: Option<ToastPreview>,
    /// Picked color shown as a filled swatch in the toast (Color mode).
    color_swatch: Option<(u8, u8, u8)>,
}

thread_local! {
    static SESSION: RefCell<Option<SessionState>> = const { RefCell::new(None) };
    static TOAST: RefCell<Option<ToastState>> = const { RefCell::new(None) };
    static TEXT_RESULT: RefCell<Option<TextResultState>> = const { RefCell::new(None) };
    static LAST_HINT_RENDER: Cell<Option<Instant>> = const { Cell::new(None) };
    static FREEZE_DEBOUNCE_UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
}

struct TextResultState {
    hwnd: HWND,
    edit_hwnd: HWND,
    brush: HBRUSH,
}

/// Signed distance to a rounded box centered at origin with half-extents `(hx, hy)` and corner radius `r`.
fn rounded_box_sdf(px: f64, py: f64, hx: f64, hy: f64, r: f64) -> f64 {
    let eff_r = r.min(hx).min(hy).max(0.0);
    let qx = px.abs() - (hx - eff_r);
    let qy = py.abs() - (hy - eff_r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    let outside = (ox * ox + oy * oy).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - eff_r
}

/// Blends an anti-aliased rounded rectangle with border into a top-down premultiplied 32-bit BGRA buffer.
fn draw_aa_rounded_rect(
    buf: &mut [u8],
    buf_w: i32,
    buf_h: i32,
    rect: RECT,
    radius: f64,
    fill_rgb: (u8, u8, u8, u8),
    border_rgb: Option<(u8, u8, u8, u8)>,
    border_px: f64,
) {
    let left = rect.left.max(0);
    let top = rect.top.max(0);
    let right = rect.right.min(buf_w);
    let bottom = rect.bottom.min(buf_h);
    if right <= left || bottom <= top {
        return;
    }

    let w = (rect.right - rect.left) as f64;
    let h = (rect.bottom - rect.top) as f64;
    let cx = rect.left as f64 + w * 0.5;
    let cy = rect.top as f64 + h * 0.5;
    let hx = w * 0.5;
    let hy = h * 0.5;

    for y in top..bottom {
        for x in left..right {
            let dist = rounded_box_sdf(x as f64 + 0.5 - cx, y as f64 + 0.5 - cy, hx, hy, radius);
            let fill_cov = (0.5 - dist).clamp(0.0, 1.0);

            let (mut r_out, mut g_out, mut b_out, mut a_out) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
            if fill_cov > 0.0 {
                let fa = (fill_rgb.3 as f64 / 255.0) * fill_cov;
                r_out = fill_rgb.0 as f64 * fa;
                g_out = fill_rgb.1 as f64 * fa;
                b_out = fill_rgb.2 as f64 * fa;
                a_out = fa;
            }

            if let Some(b_col) = border_rgb {
                let half_b = border_px * 0.5;
                let ring_dist = dist.abs() - half_b;
                let border_cov = (0.5 - ring_dist).clamp(0.0, 1.0);
                if border_cov > 0.0 {
                    let ba = (b_col.3 as f64 / 255.0) * border_cov;
                    let br = b_col.0 as f64 * ba;
                    let bg = b_col.1 as f64 * ba;
                    let bb = b_col.2 as f64 * ba;
                    r_out = br + r_out * (1.0 - ba);
                    g_out = bg + g_out * (1.0 - ba);
                    b_out = bb + b_out * (1.0 - ba);
                    a_out = ba + a_out * (1.0 - ba);
                }
            }

            if a_out > 0.0 {
                let idx = ((y * buf_w + x) * 4) as usize;
                let dst_b = buf[idx] as f64 / 255.0;
                let dst_g = buf[idx + 1] as f64 / 255.0;
                let dst_r = buf[idx + 2] as f64 / 255.0;
                let dst_a = buf[idx + 3] as f64 / 255.0;

                let inv_a = 1.0 - a_out;
                let out_b = (b_out / 255.0) + dst_b * inv_a;
                let out_g = (g_out / 255.0) + dst_g * inv_a;
                let out_r = (r_out / 255.0) + dst_r * inv_a;
                let out_a = a_out + dst_a * inv_a;

                buf[idx] = (out_b.clamp(0.0, 1.0) * 255.0).round() as u8;
                buf[idx + 1] = (out_g.clamp(0.0, 1.0) * 255.0).round() as u8;
                buf[idx + 2] = (out_r.clamp(0.0, 1.0) * 255.0).round() as u8;
                buf[idx + 3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
}

unsafe fn present_layered_bgra(
    hwnd: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    premultiplied_bgra: &[u8],
) {
    unsafe {
        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));

        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
        if let Ok(bmp) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bmp.is_invalid() && !bits.is_null() {
                core::ptr::copy_nonoverlapping(
                    premultiplied_bgra.as_ptr(),
                    bits.cast::<u8>(),
                    premultiplied_bgra.len().min((w * h * 4) as usize),
                );
                let old_bmp = SelectObject(mem_dc, bmp.into());

                let pt_dst = POINT { x, y };
                let size_dst = SIZE { cx: w, cy: h };
                let pt_src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };

                let _ = UpdateLayeredWindow(
                    hwnd,
                    Some(screen_dc),
                    Some(&pt_dst),
                    Some(&size_dst),
                    Some(mem_dc),
                    Some(&pt_src),
                    Default::default(),
                    Some(&blend),
                    ULW_ALPHA,
                );

                let _ = SelectObject(mem_dc, old_bmp);
            }
            let _ = DeleteObject(bmp.into());
        }

        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
    }
}

fn virtual_screen_rect() -> RECT {
    unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }
}

fn hint_position(cursor: POINT) -> (i32, i32) {
    let screen = virtual_screen_rect();
    let mut x = cursor.x + HINT_OFFSET_X;
    let mut y = cursor.y + HINT_OFFSET_Y;

    if x + HINT_WIDTH > screen.right {
        x = cursor.x - HINT_WIDTH - HINT_OFFSET_X;
    }
    if y + HINT_HEIGHT > screen.bottom {
        y = cursor.y - HINT_HEIGHT - HINT_OFFSET_Y;
    }

    (
        x.max(screen.left),
        y.max(screen.top),
    )
}

unsafe fn render_and_present_hint(hwnd: HWND, x: i32, y: i32, rgb: Option<(u8, u8, u8)>) {
    unsafe {
        let mut buf = vec![0u8; (HINT_WIDTH * HINT_HEIGHT * 4) as usize];
        draw_aa_rounded_rect(
            &mut buf,
            HINT_WIDTH,
            HINT_HEIGHT,
            RECT {
                left: 0,
                top: 0,
                right: HINT_WIDTH,
                bottom: HINT_HEIGHT,
            },
            HINT_RADIUS,
            (30, 34, 42, 255),
            Some((75, 85, 104, 255)),
            1.5,
        );

        let swatch = rgb.unwrap_or((20, 23, 29));
        draw_aa_rounded_rect(
            &mut buf,
            HINT_WIDTH,
            HINT_HEIGHT,
            RECT {
                left: 12,
                top: 15,
                right: 54,
                bottom: 57,
            },
            6.0,
            (swatch.0, swatch.1, swatch.2, 255),
            Some((148, 163, 184, 255)),
            1.0,
        );

        let hex = rgb
            .map(|(r, g, b)| format!("#{r:02X}{g:02X}{b:02X}"))
            .unwrap_or_else(|| "#------".to_string());
        let rgb_line = rgb
            .map(|(r, g, b)| format!("RGB {r}, {g}, {b}"))
            .unwrap_or_else(|| "Move to sample".to_string());

        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: HINT_WIDTH,
            biHeight: -HINT_HEIGHT,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
        if let Ok(bmp) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bmp.is_invalid() && !bits.is_null() {
                core::ptr::copy_nonoverlapping(buf.as_ptr(), bits.cast::<u8>(), buf.len());
                let old_bmp = SelectObject(mem_dc, bmp.into());

                let hex_font = CreateFontW(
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
                let rgb_font = CreateFontW(
                    -12,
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
                let tip_font = CreateFontW(
                    -10,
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

                let _ = SetBkMode(mem_dc, TRANSPARENT);

                let old_f = SelectObject(mem_dc, hex_font.into());
                let _ = SetTextColor(mem_dc, colorref(255, 255, 255));
                let hex_wide: Vec<u16> = hex.encode_utf16().collect();
                let _ = TextOutW(mem_dc, 64, 8, &hex_wide);
                let _ = SelectObject(mem_dc, old_f);

                let old_f = SelectObject(mem_dc, rgb_font.into());
                let _ = SetTextColor(mem_dc, colorref(203, 213, 225));
                let rgb_wide: Vec<u16> = rgb_line.encode_utf16().collect();
                let _ = TextOutW(mem_dc, 64, 31, &rgb_wide);
                let _ = SelectObject(mem_dc, old_f);

                let old_f = SelectObject(mem_dc, tip_font.into());
                let _ = SetTextColor(mem_dc, colorref(100, 116, 139));
                let tip: Vec<u16> = "Left click to copy".encode_utf16().collect();
                let _ = TextOutW(mem_dc, 64, 48, &tip);
                let _ = SelectObject(mem_dc, old_f);

                let mut read_back = vec![0u8; (HINT_WIDTH * HINT_HEIGHT * 4) as usize];
                core::ptr::copy_nonoverlapping(
                    bits.cast::<u8>(),
                    read_back.as_mut_ptr(),
                    read_back.len(),
                );
                for py in 0..HINT_HEIGHT {
                    for px in 0..HINT_WIDTH {
                        let idx = ((py * HINT_WIDTH + px) * 4) as usize;
                        let a = buf[idx + 3] as f64 / 255.0;
                        read_back[idx] = (read_back[idx] as f64 * a).round() as u8;
                        read_back[idx + 1] = (read_back[idx + 1] as f64 * a).round() as u8;
                        read_back[idx + 2] = (read_back[idx + 2] as f64 * a).round() as u8;
                        read_back[idx + 3] = buf[idx + 3];
                    }
                }

                let _ = DeleteObject(hex_font.into());
                let _ = DeleteObject(rgb_font.into());
                let _ = DeleteObject(tip_font.into());
                let _ = SelectObject(mem_dc, old_bmp);
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);

                present_layered_bgra(hwnd, x, y, HINT_WIDTH, HINT_HEIGHT, &read_back);
                return;
            }
            let _ = DeleteObject(bmp.into());
        }

        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
    }
}

fn build_toast_preview(img: &RgbaImage) -> Option<ToastPreview> {
    let (src_w, src_h) = img.dimensions();
    if src_w == 0 || src_h == 0 {
        return None;
    }

    let scale_x = PREVIEW_MAX_W as f64 / src_w as f64;
    let scale_y = PREVIEW_MAX_H as f64 / src_h as f64;
    let scale = scale_x.min(scale_y).min(1.0);

    let dst_w = ((src_w as f64 * scale).round() as u32)
        .max(1)
        .min(PREVIEW_MAX_W);
    let dst_h = ((src_h as f64 * scale).round() as u32)
        .max(1)
        .min(PREVIEW_MAX_H);

    let mut bgra = vec![0u8; (dst_w * dst_h * 4) as usize];
    for y in 0..dst_h {
        let sy = ((y as f64 + 0.5) / scale)
            .floor()
            .min((src_h - 1) as f64) as u32;
        for x in 0..dst_w {
            let sx = ((x as f64 + 0.5) / scale)
                .floor()
                .min((src_w - 1) as f64) as u32;
            let px = img.get_pixel(sx, sy);
            let idx = ((y * dst_w + x) * 4) as usize;
            bgra[idx] = px[2];
            bgra[idx + 1] = px[1];
            bgra[idx + 2] = px[0];
            bgra[idx + 3] = 255;
        }
    }

    Some(ToastPreview {
        w: dst_w as i32,
        h: dst_h as i32,
        bgra,
    })
}

fn open_in_image_viewer(path: &Path) {
    unsafe {
        let wide: Vec<u16> = path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR::from_raw(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

pub fn has_active_session() -> bool {
    SESSION.with(|cell| cell.borrow().is_some())
}

pub fn handle_escape() {
    let mode = SESSION.with(|cell| cell.borrow().as_ref().map(|s| s.mode));
    match mode {
        Some(CaptureMode::ColorPicker) => exit_color_picker_to_frozen(),
        Some(_) => commit_and_close(None),
        None => {}
    }
}

pub fn close_session() {
    FREEZE_DEBOUNCE_UNTIL.with(|cell| cell.set(None));
    let extracted = SESSION.with(|cell| cell.borrow_mut().take());
    if let Some(state) = extracted {
        unsafe {
            // Remove the global hook first so it can no longer fire while the
            // session windows are torn down.
            if !state.mouse_hook.is_invalid() {
                let _ = UnhookWindowsHookEx(state.mouse_hook);
            }
            if !state.pill_hwnd.is_invalid() {
                let _ = DestroyWindow(state.pill_hwnd);
            }
            if !state.hint_hwnd.is_invalid() {
                let _ = DestroyWindow(state.hint_hwnd);
            }
            if !state.overlay_hwnd.is_invalid() {
                let _ = DestroyWindow(state.overlay_hwnd);
            }
            state.frozen.destroy_bitmaps();
        }
    }
}

pub fn close_toast() {
    let extracted = TOAST.with(|cell| cell.borrow_mut().take());
    if let Some(t) = extracted {
        unsafe {
            if !t.hwnd.is_invalid() {
                let _ = KillTimer(Some(t.hwnd), TOAST_TIMER_ID);
                let _ = ShowWindow(t.hwnd, SW_HIDE);
                let _ = DestroyWindow(t.hwnd);
            }
        }
    }
}

pub fn show_info_toast(title: &str, subtitle: &str) {
    show_bottom_right_toast(title, subtitle, None, None, None);
}

/// Shows the small info toast with a color swatch next to the text.
fn show_color_toast(title: &str, subtitle: &str, rgb: (u8, u8, u8)) {
    show_bottom_right_toast(title, subtitle, None, None, Some(rgb));
}

unsafe fn render_and_present_toast(hwnd: HWND, state: &ToastState) {
    unsafe {
        let toast_h = if state.preview.is_some() {
            TOAST_HEIGHT
        } else {
            64
        };

        let mut buf = vec![0u8; (TOAST_WIDTH * toast_h * 4) as usize];
        draw_aa_rounded_rect(
            &mut buf,
            TOAST_WIDTH,
            toast_h,
            RECT {
                left: 0,
                top: 0,
                right: TOAST_WIDTH,
                bottom: toast_h,
            },
            TOAST_RADIUS,
            (30, 34, 42, 255),
            Some((75, 85, 104, 255)),
            1.5,
        );

        if let Some(ref pv) = state.preview {
            let box_left = (TOAST_WIDTH - PREVIEW_BOX_W) / 2;
            let box_top = 56;
            draw_aa_rounded_rect(
                &mut buf,
                TOAST_WIDTH,
                toast_h,
                RECT {
                    left: box_left,
                    top: box_top,
                    right: box_left + PREVIEW_BOX_W,
                    bottom: box_top + PREVIEW_BOX_H,
                },
                6.0,
                (20, 23, 29, 255),
                Some((75, 85, 104, 255)),
                1.0,
            );

            let draw_x = box_left + ((PREVIEW_BOX_W - pv.w).max(0)) / 2;
            let draw_y = box_top + ((PREVIEW_BOX_H - pv.h).max(0)) / 2;
            for py in 0..pv.h {
                for px in 0..pv.w {
                    let s_idx = ((py * pv.w + px) * 4) as usize;
                    let d_idx = (((draw_y + py) * TOAST_WIDTH + (draw_x + px)) * 4) as usize;
                    buf[d_idx] = pv.bgra[s_idx];
                    buf[d_idx + 1] = pv.bgra[s_idx + 1];
                    buf[d_idx + 2] = pv.bgra[s_idx + 2];
                    buf[d_idx + 3] = 255;
                }
            }
        }

        // Picked-color swatch on the small toast layout: a filled rounded
        // square at the right edge, vertically centered.
        if let Some((r, g, b)) = state.color_swatch {
            const SWATCH_SIZE: i32 = 28;
            let swatch_left = TOAST_WIDTH - SWATCH_SIZE - 16;
            let swatch_top = (toast_h - SWATCH_SIZE) / 2;
            draw_aa_rounded_rect(
                &mut buf,
                TOAST_WIDTH,
                toast_h,
                RECT {
                    left: swatch_left,
                    top: swatch_top,
                    right: swatch_left + SWATCH_SIZE,
                    bottom: swatch_top + SWATCH_SIZE,
                },
                6.0,
                (r, g, b, 255),
                Some((255, 255, 255, 220)),
                1.0,
            );
        }

        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: TOAST_WIDTH,
            biHeight: -toast_h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
        if let Ok(bmp) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bmp.is_invalid() && !bits.is_null() {
                core::ptr::copy_nonoverlapping(buf.as_ptr(), bits.cast::<u8>(), buf.len());
                let old_bmp = SelectObject(mem_dc, bmp.into());

                let title_font = CreateFontW(
                    -15,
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
                let sub_font = CreateFontW(
                    -12,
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

                let _ = SetBkMode(mem_dc, TRANSPARENT);
                let old_f = SelectObject(mem_dc, title_font.into());
                let _ = SetTextColor(mem_dc, colorref(255, 255, 255));
                let title_w: Vec<u16> = state.title.encode_utf16().collect();
                let _ = TextOutW(mem_dc, 14, 12, &title_w);
                let _ = SelectObject(mem_dc, old_f);

                if !state.subtitle.is_empty() {
                    let old_sf = SelectObject(mem_dc, sub_font.into());
                    let _ = SetTextColor(mem_dc, colorref(203, 213, 225));
                    let sub_w: Vec<u16> = state.subtitle.encode_utf16().collect();
                    let _ = TextOutW(mem_dc, 14, 32, &sub_w);
                    let _ = SelectObject(mem_dc, old_sf);
                }

                let mut read_back = vec![0u8; (TOAST_WIDTH * toast_h * 4) as usize];
                core::ptr::copy_nonoverlapping(
                    bits.cast::<u8>(),
                    read_back.as_mut_ptr(),
                    read_back.len(),
                );
                for y in 0..toast_h {
                    for x in 0..TOAST_WIDTH {
                        let idx = ((y * TOAST_WIDTH + x) * 4) as usize;
                        let a = buf[idx + 3] as f64 / 255.0;
                        read_back[idx] = (read_back[idx] as f64 * a).round() as u8;
                        read_back[idx + 1] = (read_back[idx + 1] as f64 * a).round() as u8;
                        read_back[idx + 2] = (read_back[idx + 2] as f64 * a).round() as u8;
                        read_back[idx + 3] = buf[idx + 3];
                    }
                }

                let _ = DeleteObject(title_font.into());
                let _ = DeleteObject(sub_font.into());
                let _ = SelectObject(mem_dc, old_bmp);
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);

                present_layered_bgra(hwnd, state.x, state.y, TOAST_WIDTH, toast_h, &read_back);
                return;
            }
            let _ = DeleteObject(bmp.into());
        }

        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
    }
}

fn show_bottom_right_toast(
    title: &str,
    subtitle: &str,
    file_path: Option<PathBuf>,
    preview: Option<ToastPreview>,
    color_swatch: Option<(u8, u8, u8)>,
) {
    close_toast();

    unsafe {
        let Ok(instance) = windows::Win32::System::LibraryLoader::GetModuleHandleW(None) else {
            return;
        };

        let mut work_area = RECT::default();
        let got_work = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work_area as *mut _ as *mut _),
            Default::default(),
        )
        .is_ok();

        if !got_work {
            work_area = RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            };
        }

        let toast_h = if preview.is_some() {
            TOAST_HEIGHT
        } else {
            64
        };
        let margin = 18;
        let x = work_area.right - TOAST_WIDTH - margin;
        let y = work_area.bottom - toast_h - margin;

        let toast_class: PCWSTR = w!("SnagitBottomRightToastClass");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(toast_wnd_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: toast_class,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            toast_class,
            w!("Snagit Toast"),
            WS_POPUP,
            x,
            y,
            TOAST_WIDTH,
            toast_h,
            None,
            None,
            Some(instance.into()),
            None,
        ) else {
            return;
        };

        let state = ToastState {
            hwnd,
            x,
            y,
            title: title.to_string(),
            subtitle: subtitle.to_string(),
            file_path,
            preview,
            color_swatch,
        };
        render_and_present_toast(hwnd, &state);

        TOAST.with(|cell| {
            *cell.borrow_mut() = Some(state);
        });

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetTimer(Some(hwnd), TOAST_TIMER_ID, TOAST_DURATION_MS, None);
    }
}

unsafe extern "system" fn toast_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
            WM_LBUTTONDOWN => {
                let target_path = TOAST.with(|cell| {
                    cell.borrow().as_ref().and_then(|t| t.file_path.clone())
                });
                close_toast();
                if let Some(path) = target_path {
                    open_in_image_viewer(&path);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                if wparam.0 == TOAST_TIMER_ID {
                    close_toast();
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(hwnd), TOAST_TIMER_ID);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

pub fn commit_and_close(result_img: Option<RgbaImage>) {
    close_session();
    if let Some(img) = result_img {
        let preview = build_toast_preview(&img);
        let copied = copy_rgba_to_clipboard(&img).is_ok();
        match save_rgba_screenshot(&img) {
            Ok(path) => {
                let file_label = Path::new(&path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Screenshot.png");
                let status = if copied {
                    format!("{file_label} (Clipboard · Click to open)")
                } else {
                    format!("{file_label} (Click to open)")
                };
                show_bottom_right_toast("Screenshot saved", &status, Some(path), preview, None);
            }
            Err(err) => {
                eprintln!("Failed to save screenshot: {err}");
                let title = if copied {
                    "Copied to clipboard"
                } else {
                    "Capture failed"
                };
                show_bottom_right_toast(title, "Could not write PNG file", None, preview, None);
            }
        }
    }
}

fn raise_pill_above_overlay() {
    SESSION.with(|cell| {
        if let Some(s) = cell.borrow().as_ref() {
            if !s.pill_hwnd.is_invalid() {
                unsafe {
                    let _ = SetWindowPos(
                        s.pill_hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    });
}

fn slot_from_x(x: i32, total_width: i32, count: i32) -> i32 {
    let slot_w = (total_width / count).max(1);
    (x / slot_w).clamp(0, count - 1)
}

unsafe fn draw_thick_rect(hdc: HDC, r: RECT, thickness: i32, brush: HBRUSH) {
    unsafe {
        if r.right <= r.left || r.bottom <= r.top {
            return;
        }
        let t = thickness
            .max(1)
            .min((r.right - r.left) / 2)
            .min((r.bottom - r.top) / 2);
        let top_bar = RECT {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.top + t,
        };
        let bottom_bar = RECT {
            left: r.left,
            top: r.bottom - t,
            right: r.right,
            bottom: r.bottom,
        };
        let left_bar = RECT {
            left: r.left,
            top: r.top,
            right: r.left + t,
            bottom: r.bottom,
        };
        let right_bar = RECT {
            left: r.right - t,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        };
        let _ = FillRect(hdc, &top_bar, brush);
        let _ = FillRect(hdc, &bottom_bar, brush);
        let _ = FillRect(hdc, &left_bar, brush);
        let _ = FillRect(hdc, &right_bar, brush);
    }
}

unsafe fn draw_dashed_rect(hdc: HDC, r: RECT, thickness: i32, brush: HBRUSH) {
    unsafe {
        if r.right <= r.left || r.bottom <= r.top {
            return;
        }
        let t = thickness
            .max(1)
            .min((r.right - r.left) / 2)
            .min((r.bottom - r.top) / 2);
        let dash: i32 = 8;
        let gap: i32 = 5;
        let step = (dash + gap).max(1);

        // Top and bottom edges
        let mut x = r.left;
        while x < r.right {
            let x2 = (x + dash).min(r.right);
            let top = RECT { left: x, top: r.top, right: x2, bottom: r.top + t };
            let bottom = RECT { left: x, top: r.bottom - t, right: x2, bottom: r.bottom };
            let _ = FillRect(hdc, &top, brush);
            let _ = FillRect(hdc, &bottom, brush);
            x += step;
        }

        // Left and right edges (avoid overdrawing corners by starting after corner thickness)
        let mut y = r.top + t;
        let y_end = r.bottom - t;
        while y < y_end {
            let y2 = (y + dash).min(y_end);
            let left = RECT { left: r.left, top: y, right: r.left + t, bottom: y2 };
            let right = RECT { left: r.right - t, top: y, right: r.right, bottom: y2 };
            let _ = FillRect(hdc, &left, brush);
            let _ = FillRect(hdc, &right, brush);
            y += step;
        }
    }
}

unsafe extern "system" fn hint_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn toast_contains(pt: POINT) -> bool {
    TOAST.with(|cell| {
        cell.borrow().as_ref().is_some_and(|t| {
            let height = if t.preview.is_some() {
                TOAST_HEIGHT
            } else {
                64
            };
            pt.x >= t.x && pt.x < t.x + TOAST_WIDTH && pt.y >= t.y && pt.y < t.y + height
        })
    })
}

fn hint_render_due() -> bool {
    let now = Instant::now();
    LAST_HINT_RENDER.with(|cell| {
        let due = cell
            .get()
            .map_or(true, |last| now.duration_since(last) >= Duration::from_millis(30));
        if due {
            cell.set(Some(now));
        }
        due
    })
}

/// Samples the color shown at a screen point. In the frozen picker the
/// undimmed captured frame is authoritative, which also avoids sampling our
/// own hint window. In live mode the real desktop is read.
fn sample_color_at(pt: POINT) -> Option<(u8, u8, u8)> {
    let frozen_sample = SESSION.with(|cell| {
        let borrow = cell.borrow();
        let s = borrow.as_ref()?;
        if s.mode != CaptureMode::ColorPicker || !s.color_frozen {
            return None;
        }
        let x = pt.x - s.frozen.vx;
        let y = pt.y - s.frozen.vy;
        if x < 0 || y < 0 || x >= s.frozen.vw || y >= s.frozen.vh {
            return None;
        }
        let px = s.frozen.rgba.get_pixel(x as u32, y as u32);
        Some((px[0], px[1], px[2]))
    });
    frozen_sample.or_else(|| screen_pixel_color(pt.x, pt.y))
}

/// Samples the pixel under `pt` and shows the color hint above all other windows.
fn show_color_hint_at(hint_hwnd: HWND, pt: POINT) {
    unsafe {
        if hint_hwnd.is_invalid() {
            return;
        }
        if let Some(rgb) = sample_color_at(pt) {
            let (hx, hy) = hint_position(pt);
            render_and_present_hint(hint_hwnd, hx, hy, Some(rgb));
            let _ = ShowWindow(hint_hwnd, SW_SHOWNOACTIVATE);
            // The overlay is topmost as well, so explicitly raise the hint.
            let _ = SetWindowPos(
                hint_hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

unsafe extern "system" fn color_mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code < 0 {
            return CallNextHookEx(None, code, wparam, lparam);
        }

        let (active, pill_hwnd, hint_hwnd) = SESSION.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|s| {
                    (
                        s.mode == CaptureMode::ColorPicker,
                        s.pill_hwnd,
                        s.hint_hwnd,
                    )
                })
                .unwrap_or((false, HWND::default(), HWND::default()))
        });
        if !active || hint_hwnd.is_invalid() {
            return CallNextHookEx(None, code, wparam, lparam);
        }

        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let pt = info.pt;

        let mut pill_rect = RECT::default();
        let _ = GetWindowRect(pill_hwnd, &mut pill_rect);
        let over_pill = pt.x >= pill_rect.left
            && pt.x < pill_rect.right
            && pt.y >= pill_rect.top
            && pt.y < pill_rect.bottom;
        let over_toast = toast_contains(pt);

        match wparam.0 as u32 {
            WM_MOUSEMOVE => {
                if over_pill || over_toast {
                    let _ = ShowWindow(hint_hwnd, SW_HIDE);
                } else if hint_render_due() {
                    show_color_hint_at(hint_hwnd, pt);
                }
                CallNextHookEx(None, code, wparam, lparam)
            }
            WM_LBUTTONDOWN => {
                if over_pill || over_toast {
                    // Let the pill buttons and toast behave normally.
                    return CallNextHookEx(None, code, wparam, lparam);
                }
                let _ = ShowWindow(hint_hwnd, SW_HIDE);
                if let Some(rgb) = sample_color_at(pt) {
                    copy_hex_color(rgb);
                }
                // Saving a color is a one-shot action: queue the session
                // teardown on the pill window so it runs on the message loop,
                // not from inside the low-level hook callback.
                let _ = PostMessageW(
                    Some(pill_hwnd),
                    WM_APP_CLOSE_SESSION,
                    WPARAM(0),
                    LPARAM(0),
                );
                // Swallow the click so it does not activate the app below.
                LRESULT(1)
            }
            WM_LBUTTONUP => {
                if over_pill || over_toast {
                    return CallNextHookEx(None, code, wparam, lparam);
                }
                // Swallow the matching release as well.
                LRESULT(1)
            }
            _ => CallNextHookEx(None, code, wparam, lparam),
        }
    }
}

fn copy_hex_color(rgb: (u8, u8, u8)) {
    let hex = format!("#{:02X}{:02X}{:02X}", rgb.0, rgb.1, rgb.2);
    let _ = copy_text_to_clipboard(&hex);
    show_color_toast(
        "Color copied",
        &format!("{hex}  ·  RGB {}, {}, {}", rgb.0, rgb.1, rgb.2),
        rgb,
    );
}

unsafe fn enter_color_picker(pill_hwnd: HWND) {
    unsafe {
        let (overlay_hwnd, hint_hwnd) = SESSION.with(|cell| {
            let borrow = cell.borrow();
            match borrow.as_ref() {
                Some(s) => (s.overlay_hwnd, s.hint_hwnd),
                None => (HWND::default(), HWND::default()),
            }
        });
        if overlay_hwnd.is_invalid() {
            return;
        }

        // Track the mouse globally so picker clicks can be swallowed before
        // they reach the frozen overlay (or the live desktop below it).
        let Ok(hook) = SetWindowsHookExW(WH_MOUSE_LL, Some(color_mouse_hook), None, 0) else {
            return;
        };

        // Force the first hover sample to render immediately.
        LAST_HINT_RENDER.with(|cell| cell.set(None));
        FREEZE_DEBOUNCE_UNTIL.with(|cell| cell.set(None));

        let mut win_rect = RECT::default();
        let _ = GetWindowRect(pill_hwnd, &mut win_rect);

        SESSION.with(|cell| {
            let mut borrow = cell.borrow_mut();
            if let Some(s) = borrow.as_mut() {
                s.mouse_hook = hook;
                s.previous_mode = s.mode;          // <-- remember where we came from
                s.mode = CaptureMode::ColorPicker;
                s.color_frozen = true;
                s.hovered_slot = None;
                s.dragging_selection = false;
                s.freehand_points.clear();
            }
        });

        // Repaint the (still visible) overlay with the bright, undimmed frame.
        let _ = InvalidateRect(Some(overlay_hwnd), None, false);
        let _ = UpdateWindow(overlay_hwnd);

        // Keep the pill's center fixed while it shrinks to the compact size.
        let compact_left = win_rect.left + (PILL_WIDTH - COMPACT_PILL_WIDTH) / 2;
        let _ = SetWindowPos(
            pill_hwnd,
            Some(HWND_TOPMOST),
            compact_left,
            win_rect.top,
            COMPACT_PILL_WIDTH,
            PILL_HEIGHT,
            SWP_NOACTIVATE,
        );
        render_and_present_pill(pill_hwnd, compact_left, win_rect.top);
        raise_pill_above_overlay();

        if let Ok(cursor) = LoadCursorW(None, IDC_HAND) {
            let _ = SetCursor(Some(cursor));
        }

        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let mut pill_rect = RECT::default();
        let _ = GetWindowRect(pill_hwnd, &mut pill_rect);
        let over_pill = cursor.x >= pill_rect.left
            && cursor.x < pill_rect.right
            && cursor.y >= pill_rect.top
            && cursor.y < pill_rect.bottom;

        if !hint_hwnd.is_invalid() {
            if over_pill || toast_contains(cursor) {
                let _ = ShowWindow(hint_hwnd, SW_HIDE);
            } else {
                show_color_hint_at(hint_hwnd, cursor);
            }
        }
    }
}

/// True while the freeze/unfreeze toggle is inside its cooldown window.
fn freeze_debounce_active() -> bool {
    FREEZE_DEBOUNCE_UNTIL.with(|cell| {
        cell.get()
            .is_some_and(|until| Instant::now() < until)
    })
}

/// Starts the toggle cooldown and schedules a pill repaint for when it ends.
fn arm_freeze_debounce(pill_hwnd: HWND) {
    FREEZE_DEBOUNCE_UNTIL.with(|cell| {
        cell.set(Some(Instant::now() + Duration::from_millis(FREEZE_DEBOUNCE_MS as u64)))
    });
    if !pill_hwnd.is_invalid() {
        unsafe {
            let _ = SetTimer(
                Some(pill_hwnd),
                FREEZE_DEBOUNCE_TIMER_ID,
                FREEZE_DEBOUNCE_MS,
                None,
            );
        }
    }
}

/// Toggles the color picker between the frozen (undimmed) frame and the live
/// desktop. Re-freezing captures a fresh frame.
pub fn toggle_color_freeze() {
    if freeze_debounce_active() {
        // Swallow clicks that arrive inside the cooldown window: rapid
        // freeze/unfreeze toggling corrupts the overlay/pill state.
        return;
    }

    let (pill_hwnd, overlay_hwnd, hint_hwnd, was_frozen) = SESSION.with(|cell| {
        let borrow = cell.borrow();
        match borrow.as_ref() {
            Some(s) if s.mode == CaptureMode::ColorPicker => (
                s.pill_hwnd,
                s.overlay_hwnd,
                s.hint_hwnd,
                s.color_frozen,
            ),
            _ => (
                HWND::default(),
                HWND::default(),
                HWND::default(),
                true,
            ),
        }
    });

    if pill_hwnd.is_invalid() || overlay_hwnd.is_invalid() {
        return;
    }

    let mut pill_rect = RECT::default();
    unsafe {
        let _ = GetWindowRect(pill_hwnd, &mut pill_rect);
        let _ = ShowWindow(hint_hwnd, SW_HIDE);
    }

    if was_frozen {
        // Show the live desktop again; sampling now reads real pixels.
        unsafe {
            let _ = ShowWindow(overlay_hwnd, SW_HIDE);
        }
        SESSION.with(|cell| {
            if let Some(s) = cell.borrow_mut().as_mut() {
                s.color_frozen = false;
            }
        });
    } else {
        // Capture a fresh frame while our own windows are out of the way.
        unsafe {
            close_toast();
            let _ = ShowWindow(pill_hwnd, SW_HIDE);
            let new_frozen = capture_frozen_displays().ok();

            SESSION.with(|cell| {
                let mut borrow = cell.borrow_mut();
                if let Some(s) = borrow.as_mut() {
                    if let Some(new_frozen) = new_frozen {
                        s.frozen.destroy_bitmaps();
                        s.frozen = new_frozen;
                    }
                    s.color_frozen = true;
                }
            });

            let (left, top, width, height) = SESSION.with(|cell| {
                let borrow = cell.borrow();
                match borrow.as_ref() {
                    Some(s) => (s.frozen.vx, s.frozen.vy, s.frozen.vw, s.frozen.vh),
                    None => (0, 0, 1, 1),
                }
            });

            let _ = ShowWindow(pill_hwnd, SW_SHOW);
            let _ = SetWindowPos(
                pill_hwnd,
                Some(HWND_TOPMOST),
                pill_rect.left,
                pill_rect.top,
                COMPACT_PILL_WIDTH,
                PILL_HEIGHT,
                SWP_NOACTIVATE,
            );
            let _ = SetWindowPos(
                overlay_hwnd,
                Some(HWND_TOPMOST),
                left,
                top,
                width,
                height,
                SWP_NOACTIVATE,
            );
            let _ = ShowWindow(overlay_hwnd, SW_SHOW);
            let _ = InvalidateRect(Some(overlay_hwnd), None, false);
        }
    }

    // Arm the cooldown before the repaint so the pill renders the greyed
    // Freeze/Unfreeze entry right away.
    arm_freeze_debounce(pill_hwnd);

    unsafe {
        render_and_present_pill(pill_hwnd, pill_rect.left, pill_rect.top);
        raise_pill_above_overlay();
        if let Ok(cursor) = LoadCursorW(None, IDC_HAND) {
            let _ = SetCursor(Some(cursor));
        }

        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let mut current_pill = RECT::default();
        let _ = GetWindowRect(pill_hwnd, &mut current_pill);
        let over_pill = cursor.x >= current_pill.left
            && cursor.x < current_pill.right
            && cursor.y >= current_pill.top
            && cursor.y < current_pill.bottom;
        if over_pill || toast_contains(cursor) {
            let _ = ShowWindow(hint_hwnd, SW_HIDE);
        } else {
            show_color_hint_at(hint_hwnd, cursor);
        }
    }
}

/// Leaves the live color picker and returns to the previous frozen selection
/// mode without recapturing the screen.
pub fn exit_color_picker_to_frozen() {
    let (pill_hwnd, overlay_hwnd, hint_hwnd, mouse_hook) =
        SESSION.with(|cell| {
            let borrow = cell.borrow();
            match borrow.as_ref() {
                Some(s) if s.mode == CaptureMode::ColorPicker => (
                    s.pill_hwnd,
                    s.overlay_hwnd,
                    s.hint_hwnd,
                    s.mouse_hook,
                ),
                _ => (
                    HWND::default(),
                    HWND::default(),
                    HWND::default(),
                    HHOOK::default(),
                ),
            }
        });

    if pill_hwnd.is_invalid() || overlay_hwnd.is_invalid() {
        return;
    }

    close_toast();
    FREEZE_DEBOUNCE_UNTIL.with(|cell| cell.set(None));

    unsafe {
        let _ = ShowWindow(hint_hwnd, SW_HIDE);
        if !mouse_hook.is_invalid() {
            let _ = UnhookWindowsHookEx(mouse_hook);
        }
        let _ = KillTimer(Some(pill_hwnd), FREEZE_DEBOUNCE_TIMER_ID);

        let mut pill_rect = RECT::default();
        let _ = GetWindowRect(pill_hwnd, &mut pill_rect);

        SESSION.with(|cell| {
            let mut borrow = cell.borrow_mut();
            if let Some(s) = borrow.as_mut() {
                s.mouse_hook = HHOOK::default();
                // Restore whichever mode the user was in before opening the picker.
                let restored = if s.previous_mode == CaptureMode::ColorPicker {
                    CaptureMode::Rectangle // safety: never allow re-entering ColorPicker
                } else {
                    s.previous_mode
                };
                s.mode = restored;
                s.previous_mode = CaptureMode::Rectangle; // reset for next session
                s.color_frozen = false;
                s.hovered_slot = None;
                s.dragging_selection = false;
                s.freehand_points.clear();
                s.drag_start = POINT::default();
                s.drag_current = POINT::default();
                s.hovered_display = None;
            }
        });

        // Restore the frozen overlay view (it may have been hidden while unfrozen).
        let _ = ShowWindow(overlay_hwnd, SW_SHOW);
        let _ = InvalidateRect(Some(overlay_hwnd), None, false);

        let restored_left = pill_rect.left - (PILL_WIDTH - COMPACT_PILL_WIDTH) / 2;
        let _ = SetWindowPos(
            pill_hwnd,
            Some(HWND_TOPMOST),
            restored_left,
            pill_rect.top,
            PILL_WIDTH,
            PILL_HEIGHT,
            SWP_NOACTIVATE,
        );
        let _ = ShowWindow(pill_hwnd, SW_SHOWNOACTIVATE);
        render_and_present_pill(pill_hwnd, restored_left, pill_rect.top);
        let _ = ShowWindow(pill_hwnd, SW_SHOWNOACTIVATE);
        let _ = SetForegroundWindow(overlay_hwnd);
        raise_pill_above_overlay();
        let _ = SetWindowPos(
            pill_hwnd,
            Some(HWND_TOPMOST),
            restored_left,
            pill_rect.top,
            PILL_WIDTH,
            PILL_HEIGHT,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        let _ = ShowWindow(pill_hwnd, SW_SHOWNOACTIVATE);
        if let Ok(cursor) = LoadCursorW(None, IDC_ARROW) {
            let _ = SetCursor(Some(cursor));
        }
    }
}

fn finish_text_capture(img: Option<RgbaImage>, selection: Option<RECT>) {
    let (vx, vy) = SESSION.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|s| (s.frozen.vx, s.frozen.vy))
            .unwrap_or((0, 0))
    });
    close_session();

    let Some(img) = img else {
        show_info_toast("No text selected", "Drag a box around the text you want");
        return;
    };

    match recognize_text(&img) {
        Ok(text) => {
            let text = text.trim().to_string();
            if text.is_empty() {
                show_info_toast("No text found", "Try selecting a larger area");
                return;
            }
            let copied = copy_text_to_clipboard(&text).is_ok();
            let anchor = selection.map(|r| RECT {
                left: vx + r.left,
                top: vy + r.top,
                right: vx + r.right,
                bottom: vy + r.bottom,
            });
            // Keep the captured area open as an editable text panel so the
            // user can select parts, copy, paste and edit the result.
            show_text_result(&text, anchor, copied);
        }
        Err(err) => {
            eprintln!("OCR failed: {err}");
            show_info_toast("Text copy failed", "The OCR engine is unavailable");
        }
    }
}

pub fn close_text_result() {
    let hwnd = TEXT_RESULT.with(|cell| cell.borrow().as_ref().map(|s| s.hwnd));
    match hwnd {
        Some(hwnd) if !hwnd.is_invalid() => unsafe {
            let _ = DestroyWindow(hwnd);
        },
        _ => {}
    }
}

unsafe fn register_text_result_class() -> Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class: PCWSTR = w!("SnagitTextResultClass");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(text_result_wnd_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
        Ok(())
    }
}

fn show_text_result(text: &str, anchor: Option<RECT>, copied: bool) {
    close_text_result();

    unsafe {
        if let Err(err) = register_text_result_class() {
            eprintln!("Failed to register text result class: {err}");
            return;
        }
        let Ok(instance) = GetModuleHandleW(None) else {
            return;
        };

        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME;
        let mut client = RECT {
            left: 0,
            top: 0,
            right: 420,
            bottom: 230,
        };
        if let Some(a) = anchor {
            client.right = (a.right - a.left).clamp(340, 900);
            client.bottom = (a.bottom - a.top).clamp(170, 520);
        }
        let mut outer = client;
        let _ = AdjustWindowRect(&mut outer, style, false);
        let outer_w = (outer.right - outer.left).max(220);
        let outer_h = (outer.bottom - outer.top).max(140);

        let screen = virtual_screen_rect();
        let (mut x, mut y) = match anchor {
            Some(a) => (a.left, a.top),
            None => (screen.left + 140, screen.top + 140),
        };
        x = x.clamp(screen.left, (screen.right - outer_w).max(screen.left));
        y = y.clamp(screen.top, (screen.bottom - outer_h).max(screen.top));

        let title: PCWSTR = if copied {
            w!("Copied Text")
        } else {
            w!("Recognized Text")
        };
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("SnagitTextResultClass"),
            title,
            style,
            x,
            y,
            outer_w,
            outer_h,
            None,
            None,
            Some(instance.into()),
            None,
        ) else {
            return;
        };

        let edit_style = WS_CHILD
            | WS_VISIBLE
            | WS_VSCROLL
            | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | ES_NOHIDESEL) as u32);
        let edit = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            w!("EDIT"),
            w!(""),
            edit_style,
            10,
            10,
            (client.right - 20).max(20),
            (client.bottom - 20).max(20),
            Some(hwnd),
            None,
            None,
            None,
        );

        let brush = CreateSolidBrush(colorref(17, 20, 26));
        match edit {
            Ok(edit) => {
                let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                let _ = SetWindowTextW(edit, PCWSTR::from_raw(wide.as_ptr()));
                let font = GetStockObject(DEFAULT_GUI_FONT);
                let _ = SendMessageW(
                    edit,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
                let margins = ((EC_RIGHTMARGIN as isize) << 16) | EC_LEFTMARGIN as isize;
                let _ = SendMessageW(
                    edit,
                    EM_SETMARGINS,
                    Some(WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize)),
                    Some(LPARAM(margins)),
                );

                TEXT_RESULT.with(|cell| {
                    *cell.borrow_mut() = Some(TextResultState {
                        hwnd,
                        edit_hwnd: edit,
                        brush,
                    });
                });

                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);
                let _ = SetFocus(Some(edit));
                // Place the caret at the start instead of selecting everything,
                // so the user can start selecting the parts they need.
                let _ = SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(0)));
            }
            Err(err) => {
                eprintln!("Failed to create text result editor: {err}");
                let _ = DeleteObject(brush.into());
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

unsafe extern "system" fn text_result_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => {
                let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let brush = CreateSolidBrush(colorref(22, 26, 32));
                let _ = FillRect(hdc, &rc, brush);
                let _ = DeleteObject(brush.into());
                LRESULT(1)
            }
            WM_SIZE => {
                let edit = TEXT_RESULT.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .map(|s| s.edit_hwnd)
                        .unwrap_or_default()
                });
                if !edit.is_invalid() {
                    let mut rc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rc);
                    let w = (rc.right - rc.left - 20).max(20);
                    let h = (rc.bottom - rc.top - 20).max(20);
                    let _ = MoveWindow(edit, 10, 10, w, h, true);
                }
                LRESULT(0)
            }
            WM_CTLCOLOREDIT => {
                let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
                let brush = TEXT_RESULT.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .map(|s| s.brush)
                        .unwrap_or_default()
                });
                let _ = SetTextColor(hdc, colorref(226, 232, 240));
                let _ = SetBkColor(hdc, colorref(17, 20, 26));
                LRESULT(brush.0 as isize)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                if let Some(state) = TEXT_RESULT.with(|cell| cell.borrow_mut().take()) {
                    let _ = DeleteObject(state.brush.into());
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_SETCURSOR => {
                let color_mode = SESSION.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .is_some_and(|s| s.mode == CaptureMode::ColorPicker)
                });
                if color_mode {
                    if let Ok(cursor) = LoadCursorW(None, IDC_HAND) {
                        let _ = SetCursor(Some(cursor));
                    }
                    return LRESULT(1);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_LBUTTONDOWN => {
                let x = (lparam.0 as i16) as i32;
                let y = ((lparam.0 >> 16) as i16) as i32;
                let pt = POINT { x, y };

                let action = SESSION.with(|cell| {
                    let mut borrow = cell.borrow_mut();
                    let Some(s) = borrow.as_mut() else {
                        return None;
                    };
                    let vw = s.frozen.vw;
                    let vh = s.frozen.vh;
                    match s.mode {
                        CaptureMode::Rectangle | CaptureMode::CopyText => {
                            s.dragging_selection = true;
                            s.drag_start = pt;
                            s.drag_current = pt;
                            let _ = SetCapture(hwnd);
                            None
                        }
                        CaptureMode::Freehand => {
                            s.dragging_selection = true;
                            s.freehand_points.clear();
                            s.freehand_points.push(pt);
                            let _ = SetCapture(hwnd);
                            None
                        }
                        CaptureMode::OneDisplay => {
                            let idx = s.hovered_display.or_else(|| {
                                s.frozen.displays.iter().position(|d| {
                                    x >= d.rel_rect.left
                                        && x < d.rel_rect.right
                                        && y >= d.rel_rect.top
                                        && y < d.rel_rect.bottom
                                })
                            });
                            idx.map(|i| {
                                crop_rect_image(
                                    &s.frozen.rgba,
                                    s.frozen.displays[i].rel_rect,
                                    vw,
                                    vh,
                                )
                            })
                        }
                        CaptureMode::AllDisplays => Some(Some(s.frozen.rgba.clone())),
                        CaptureMode::ColorPicker => None,
                    }
                });

                let _ = InvalidateRect(Some(hwnd), None, false);
                if let Some(img_opt) = action {
                    commit_and_close(img_opt);
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let x = (lparam.0 as i16) as i32;
                let y = ((lparam.0 >> 16) as i16) as i32;
                let pt = POINT { x, y };

                let needs_redraw = SESSION.with(|cell| {
                    let mut borrow = cell.borrow_mut();
                    let Some(s) = borrow.as_mut() else {
                        return false;
                    };
                    if s.dragging_selection {
                        match s.mode {
                            CaptureMode::Rectangle | CaptureMode::CopyText => {
                                if s.drag_current.x != pt.x || s.drag_current.y != pt.y {
                                    s.drag_current = pt;
                                    return true;
                                }
                            }
                            CaptureMode::Freehand => {
                                if let Some(last) = s.freehand_points.last() {
                                    let dx = x - last.x;
                                    let dy = y - last.y;
                                    if dx != 0 || dy != 0 {
                                        s.freehand_points.push(pt);
                                        return true;
                                    }
                                } else {
                                    s.freehand_points.push(pt);
                                    return true;
                                }
                            }
                            _ => {}
                        }
                        false
                    } else if s.mode == CaptureMode::OneDisplay {
                        let next_hover = s.frozen.displays.iter().position(|d| {
                            x >= d.rel_rect.left
                                && x < d.rel_rect.right
                                && y >= d.rel_rect.top
                                && y < d.rel_rect.bottom
                        });
                        if s.hovered_display != next_hover {
                            s.hovered_display = next_hover;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                });

                if needs_redraw {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let x = (lparam.0 as i16) as i32;
                let y = ((lparam.0 >> 16) as i16) as i32;
                let pt = POINT { x, y };
                let _ = ReleaseCapture();

                let finished = SESSION.with(|cell| {
                    let mut borrow = cell.borrow_mut();
                    let Some(s) = borrow.as_mut() else {
                        return None;
                    };
                    if !s.dragging_selection {
                        return None;
                    }
                    s.dragging_selection = false;
                    let vw = s.frozen.vw;
                    let vh = s.frozen.vh;
                    let (mode, result, selection) = match s.mode {
                        CaptureMode::Rectangle | CaptureMode::CopyText => {
                            s.drag_current = pt;
                            let r = RECT {
                                left: s.drag_start.x.min(s.drag_current.x),
                                top: s.drag_start.y.min(s.drag_current.y),
                                right: s.drag_start.x.max(s.drag_current.x),
                                bottom: s.drag_start.y.max(s.drag_current.y),
                            };
                            (
                                s.mode,
                                crop_rect_image(&s.frozen.rgba, r, vw, vh),
                                Some(r),
                            )
                        }
                        CaptureMode::Freehand => {
                            if s.freehand_points
                                .last()
                                .is_none_or(|last| last.x != pt.x || last.y != pt.y)
                            {
                                s.freehand_points.push(pt);
                            }
                            let poly = s.freehand_points.clone();
                            (
                                s.mode,
                                crop_freehand_image(&s.frozen.rgba, &poly, vw, vh),
                                None,
                            )
                        }
                        _ => (s.mode, None, None),
                    };
                    result.map(|img| (mode, img, selection))
                });

                if let Some((mode, img, selection)) = finished {
                    if mode == CaptureMode::CopyText {
                        finish_text_capture(Some(img), selection);
                    } else {
                        commit_and_close(Some(img));
                    }
                }
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);

                SESSION.with(|cell| {
                    let borrow = cell.borrow();
                    let Some(s) = borrow.as_ref() else {
                        return;
                    };
                    let vw = s.frozen.vw;
                    let vh = s.frozen.vh;

                    let back_dc = CreateCompatibleDC(Some(hdc));
                    let back_bmp = CreateCompatibleBitmap(hdc, vw, vh);
                    let old_back = SelectObject(back_dc, back_bmp.into());

                    let dim_dc = CreateCompatibleDC(Some(hdc));
                    let base_bitmap = if s.mode == CaptureMode::ColorPicker && s.color_frozen {
                        s.frozen.bright_hbitmap
                    } else {
                        s.frozen.dimmed_hbitmap
                    };
                    let old_dim = SelectObject(dim_dc, base_bitmap.into());
                    let _ = BitBlt(back_dc, 0, 0, vw, vh, Some(dim_dc), 0, 0, SRCCOPY);
                    let _ = SelectObject(dim_dc, old_dim);
                    let _ = DeleteDC(dim_dc);

                    let bright_dc = CreateCompatibleDC(Some(hdc));
                    let old_bright = SelectObject(bright_dc, s.frozen.bright_hbitmap.into());

                    if s.mode == CaptureMode::OneDisplay {
                        for (idx, d) in s.frozen.displays.iter().enumerate() {
                            let is_hover = s.hovered_display == Some(idx);
                            if is_hover {
                                let w = d.rel_rect.right - d.rel_rect.left;
                                let h = d.rel_rect.bottom - d.rel_rect.top;
                                let _ = BitBlt(
                                    back_dc,
                                    d.rel_rect.left,
                                    d.rel_rect.top,
                                    w,
                                    h,
                                    Some(bright_dc),
                                    d.rel_rect.left,
                                    d.rel_rect.top,
                                    SRCCOPY,
                                );
                            }
                            let pen_color = if is_hover {
                                colorref(16, 185, 129)
                            } else {
                                colorref(96, 165, 250)
                            };
                            let brush = CreateSolidBrush(pen_color);
                            draw_thick_rect(back_dc, d.rel_rect, 2, brush);
                            let _ = DeleteObject(brush.into());
                        }
                    } else if s.mode == CaptureMode::AllDisplays {
                        let _ = BitBlt(back_dc, 0, 0, vw, vh, Some(bright_dc), 0, 0, SRCCOPY);
                        let brush = CreateSolidBrush(colorref(16, 185, 129));
                        let virtual_rect = RECT {
                            left: 0,
                            top: 0,
                            right: vw,
                            bottom: vh,
                        };
                        draw_thick_rect(back_dc, virtual_rect, 3, brush);
                        for d in &s.frozen.displays {
                            draw_thick_rect(back_dc, d.rel_rect, 3, brush);
                        }
                        let _ = DeleteObject(brush.into());
                    }

                    if matches!(s.mode, CaptureMode::Rectangle | CaptureMode::CopyText)
                        && s.dragging_selection
                    {
                        let r = RECT {
                            left: s.drag_start.x.min(s.drag_current.x),
                            top: s.drag_start.y.min(s.drag_current.y),
                            right: s.drag_start.x.max(s.drag_current.x),
                            bottom: s.drag_start.y.max(s.drag_current.y),
                        };
                        let w = r.right - r.left;
                        let h = r.bottom - r.top;
                        if w > 0 && h > 0 {
                            let _ = BitBlt(
                                back_dc,
                                r.left,
                                r.top,
                                w,
                                h,
                                Some(bright_dc),
                                r.left,
                                r.top,
                                SRCCOPY,
                            );
                        }
                        let border = if s.mode == CaptureMode::CopyText {
                            colorref(167, 139, 250)
                        } else {
                            colorref(56, 189, 248)
                        };
                        let brush = CreateSolidBrush(border);
                        draw_dashed_rect(back_dc, r, 2, brush);
                        let _ = DeleteObject(brush.into());
                    }

                    if s.mode == CaptureMode::Freehand && s.freehand_points.len() >= 2 {
                        let brush = LOGBRUSH {
                            lbStyle: BS_SOLID,
                            lbColor: colorref(56, 189, 248),
                            lbHatch: 0,
                        };
                        let style = PEN_STYLE(PS_GEOMETRIC.0 | PS_JOIN_ROUND.0 | PS_ENDCAP_ROUND.0);
                        let pen = ExtCreatePen(style, 3, &brush, None);
                        let old_pen = SelectObject(back_dc, pen.into());
                        let _ = Polyline(back_dc, &s.freehand_points);
                        let _ = SelectObject(back_dc, old_pen);
                        let _ = DeleteObject(pen.into());
                    }

                    let _ = SelectObject(bright_dc, old_bright);
                    let _ = DeleteDC(bright_dc);

                    let _ = BitBlt(hdc, 0, 0, vw, vh, Some(back_dc), 0, 0, SRCCOPY);
                    let _ = SelectObject(back_dc, old_back);
                    let _ = DeleteObject(back_bmp.into());
                    let _ = DeleteDC(back_dc);
                });

                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// Loads the icon for one full-pill slot from `assets\<name>` next to the
/// executable (or working directory). Caller owns the handle and must
/// `DestroyIcon` it.
unsafe fn load_pill_icon(slot: i32) -> Option<HICON> {
    unsafe {
        let file = PILL_ICON_FILES.get(slot.unsigned_abs() as usize)?;
        let size = pill_icon_size_for_slot(slot);
        for path in candidate_asset_paths(&format!("assets\\{file}")) {
            if !path.exists() {
                continue;
            }
            let wide: Vec<u16> = path
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            if let Ok(handle) = LoadImageW(
                None,
                PCWSTR::from_raw(wide.as_ptr()),
                IMAGE_ICON,
                size,
                size,
                LR_LOADFROMFILE,
            ) {
                let icon = HICON(handle.0);
                if !icon.is_invalid() {
                    return Some(icon);
                }
            }
        }
    }
    None
}

/// Draws `icon` centered in the `(left, top, right, bottom)` slot.
unsafe fn draw_pill_icon(
    mem_dc: HDC, icon: HICON, slot: i32,
    left: i32, top: i32, right: i32, bottom: i32,
) {
    unsafe {
        let wanted = pill_icon_size_for_slot(slot);
        let size = wanted.min(right - left).min(bottom - top);
        if size <= 0 { return; }
        let ix = left + ((right - left) - size) / 2;
        let iy = top + ((bottom - top) - size) / 2;
        let _ = DrawIconEx(mem_dc, ix, iy, icon, size, size, 0, None, DI_NORMAL);
    }
}

unsafe fn render_and_present_pill(hwnd: HWND, x: i32, y: i32) {
    unsafe {
        let (current_mode, hovered_slot, color_frozen) = SESSION.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|s| (s.mode, s.hovered_slot, s.color_frozen))
                .unwrap_or((CaptureMode::Rectangle, None, true))
        });

        let compact = current_mode == CaptureMode::ColorPicker;
        let freeze_locked = freeze_debounce_active();
        let freeze_label = if color_frozen { "Unfreeze" } else { "Freeze" };
        // The full pill renders one icon per slot; the compact Color-mode pill
        // keeps its text labels (Back / Freeze / Exit have no icons).
        let compact_labels: [&str; 3] = ["Back", freeze_label, "Exit"];
        let labels: &[&str] = &compact_labels;
        let width = if compact {
            COMPACT_PILL_WIDTH
        } else {
            PILL_WIDTH
        };
        let btn_count = if compact {
            COMPACT_PILL_BTN_COUNT
        } else {
            PILL_BTN_COUNT
        };
        let slot_w = width / btn_count;
        let destructive = btn_count - 1;

        let mut buf = vec![0u8; (width * PILL_HEIGHT * 4) as usize];
        draw_aa_rounded_rect(
            &mut buf,
            width,
            PILL_HEIGHT,
            RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: PILL_HEIGHT,
            },
            PILL_RADIUS,
            (30, 34, 42, 255),
            Some((75, 85, 104, 255)),
            1.5,
        );

        for i in 0..btn_count {
            let left = i * slot_w + 5;
            let right = (i + 1) * slot_w - 5;
            let top = 6;
            let bottom = PILL_HEIGHT - 6;

            let is_active = if compact {
                i == 1 && color_frozen && !freeze_locked
            } else {
                current_mode.slot() == i
            };
            // No hover highlight on the freeze toggle while it is debounced.
            let is_hovered = hovered_slot == Some(i) && !(compact && freeze_locked && i == 1);

            if is_active {
                draw_aa_rounded_rect(
                    &mut buf,
                    width,
                    PILL_HEIGHT,
                    RECT {
                        left,
                        top,
                        right,
                        bottom,
                    },
                    BTN_RADIUS,
                    (13, 148, 136, 255),
                    None,
                    0.0,
                );
            } else if is_hovered {
                let col = if i == destructive {
                    (127, 29, 44, 255)
                } else {
                    (51, 59, 74, 255)
                };
                draw_aa_rounded_rect(
                    &mut buf,
                    width,
                    PILL_HEIGHT,
                    RECT {
                        left,
                        top,
                        right,
                        bottom,
                    },
                    BTN_RADIUS,
                    col,
                    None,
                    0.0,
                );
            }
        }

        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -PILL_HEIGHT,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
        if let Ok(bmp) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bmp.is_invalid() && !bits.is_null() {
                core::ptr::copy_nonoverlapping(buf.as_ptr(), bits.cast::<u8>(), buf.len());
                let old_bmp = SelectObject(mem_dc, bmp.into());

                if !compact {
                    let divider_pen = CreatePen(PS_SOLID, 1, colorref(65, 75, 92));
                    let old_p = SelectObject(mem_dc, divider_pen.into());
                    let sep_x = (btn_count - 1) * slot_w;
                    let _ = MoveToEx(mem_dc, sep_x, 11, None);
                    let _ = LineTo(mem_dc, sep_x, PILL_HEIGHT - 11);
                    let _ = SelectObject(mem_dc, old_p);
                    let _ = DeleteObject(divider_pen.into());
                }

                let font = CreateFontW(
                    -14,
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
                let active_font = CreateFontW(
                    -14,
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

                let _ = SetBkMode(mem_dc, TRANSPARENT);
                if compact {
                    // Compact pill (Color mode): text labels, unchanged.
                    for (i, text) in labels.iter().enumerate() {
                        let idx = i as i32;
                        let left = idx * slot_w + 5;
                        let right = (idx + 1) * slot_w - 5;
                        let top = 6;
                        let bottom = PILL_HEIGHT - 6;

                        let is_active = idx == 1 && color_frozen && !freeze_locked;

                        let chosen_font = if is_active { active_font } else { font };
                        let old_f = SelectObject(mem_dc, chosen_font.into());

                        let text_color = if is_active {
                            colorref(255, 255, 255)
                        } else if freeze_locked && idx == 1 {
                            // Greyed out while the toggle is debounced.
                            colorref(127, 140, 154)
                        } else if idx == destructive {
                            colorref(254, 205, 211)
                        } else {
                            colorref(241, 245, 249)
                        };
                        let _ = SetTextColor(mem_dc, text_color);

                        let wide: Vec<u16> = text.encode_utf16().collect();
                        let mut extent = SIZE::default();
                        let _ = GetTextExtentPoint32W(mem_dc, &wide, &mut extent);
                        let tx = left + ((right - left) - extent.cx).max(4) / 2;
                        let ty = top + ((bottom - top) - extent.cy).max(2) / 2;
                        let _ = TextOutW(mem_dc, tx, ty, &wide);
                        let _ = SelectObject(mem_dc, old_f);
                    }
                } else {
                    // Full pill: one icon per slot, loaded from assets\.
                    let mut drawn_icons: Vec<(usize, HICON)> = Vec::new();
                    let mut missing: Vec<i32> = Vec::new();
                    for i in 0..btn_count {
                        let left = i * slot_w + 5;
                        let right = (i + 1) * slot_w - 5;
                        let top = 6;
                        let bottom = PILL_HEIGHT - 6;
                        match load_pill_icon(i) {
                            Some(icon) => {
                                draw_pill_icon(mem_dc, icon, i, left, top, right, bottom); // add `i`
                                drawn_icons.push((i as usize, icon));
                            }
                            None => missing.push(i),
                        }
                    }
                    for (_, icon) in drawn_icons {
                        let _ = DestroyIcon(icon);
                    }
                    // Fallback when the icons are unavailable (e.g. the
                    // portable exe runs without its assets folder): render
                    // short text labels in the empty slots.
                    if !missing.is_empty() {
                        const FALLBACK_LABELS: [&str; PILL_BTN_COUNT as usize] = [
                            "Rect",
                            "Free",
                            "1 Dsp",
                            "All",
                            "Color",
                            "Text",
                            "X",
                        ];
                        let old_f = SelectObject(mem_dc, font.into());
                        let _ = SetTextColor(mem_dc, colorref(241, 245, 249));
                        for i in missing {
                            let left = i * slot_w + 5;
                            let right = (i + 1) * slot_w - 5;
                            let top = 6;
                            let bottom = PILL_HEIGHT - 6;
                            if let Some(text) = FALLBACK_LABELS.get(i as usize) {
                                let wide: Vec<u16> = text.encode_utf16().collect();
                                let mut extent = SIZE::default();
                                let _ = GetTextExtentPoint32W(mem_dc, &wide, &mut extent);
                                let tx = left + ((right - left) - extent.cx).max(4) / 2;
                                let ty = top + ((bottom - top) - extent.cy).max(2) / 2;
                                let _ = TextOutW(mem_dc, tx, ty, &wide);
                            }
                        }
                        let _ = SelectObject(mem_dc, old_f);
                    }
                }

                let mut read_back = vec![0u8; (width * PILL_HEIGHT * 4) as usize];
                core::ptr::copy_nonoverlapping(
                    bits.cast::<u8>(),
                    read_back.as_mut_ptr(),
                    read_back.len(),
                );
                for py in 0..PILL_HEIGHT {
                    for px in 0..width {
                        let idx = ((py * width + px) * 4) as usize;
                        let a = buf[idx + 3] as f64 / 255.0;
                        read_back[idx] = (read_back[idx] as f64 * a).round() as u8;
                        read_back[idx + 1] = (read_back[idx + 1] as f64 * a).round() as u8;
                        read_back[idx + 2] = (read_back[idx + 2] as f64 * a).round() as u8;
                        read_back[idx + 3] = buf[idx + 3];
                    }
                }

                let _ = DeleteObject(font.into());
                let _ = DeleteObject(active_font.into());
                let _ = SelectObject(mem_dc, old_bmp);
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);

                present_layered_bgra(hwnd, x, y, width, PILL_HEIGHT, &read_back);
                return;
            }
            let _ = DeleteObject(bmp.into());
        }

        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
    }
}

unsafe extern "system" fn pill_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_SETCURSOR => {
                if let Ok(cursor) = LoadCursorW(None, IDC_HAND) {
                    let _ = SetCursor(Some(cursor));
                }
                LRESULT(1)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
            WM_LBUTTONDOWN => {
                let x = (lparam.0 as i16) as i32;
                let y = ((lparam.0 >> 16) as i16) as i32;

                if y < 4 || y > PILL_HEIGHT - 4 {
                    let mut cursor = POINT::default();
                    let mut win_rect = RECT::default();
                    let _ = GetCursorPos(&mut cursor);
                    let _ = GetWindowRect(hwnd, &mut win_rect);
                    SESSION.with(|cell| {
                        if let Some(s) = cell.borrow_mut().as_mut() {
                            s.dragging_pill = true;
                            s.pill_drag_offset = POINT {
                                x: cursor.x - win_rect.left,
                                y: cursor.y - win_rect.top,
                            };
                        }
                    });
                    let _ = SetCapture(hwnd);
                    return LRESULT(0);
                }

                let compact = SESSION.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .map(|s| s.mode == CaptureMode::ColorPicker)
                        .unwrap_or(false)
                });

                if compact {
                    let slot = slot_from_x(x, COMPACT_PILL_WIDTH, COMPACT_PILL_BTN_COUNT);
                    match slot {
                        0 => exit_color_picker_to_frozen(),
                        1 => toggle_color_freeze(),
                        _ => commit_and_close(None),
                    }
                    return LRESULT(0);
                }

                let slot = slot_from_x(x, PILL_WIDTH, PILL_BTN_COUNT);
                if slot == PILL_BTN_COUNT - 1 {
                    commit_and_close(None);
                    return LRESULT(0);
                }
                if slot == CaptureMode::ColorPicker.slot() {
                    enter_color_picker(hwnd);
                    return LRESULT(0);
                }

                let selected_mode = CaptureMode::from_slot(slot).unwrap_or(CaptureMode::Rectangle);

                let mut overlay_to_redraw = HWND::default();
                let mut win_rect = RECT::default();
                let _ = GetWindowRect(hwnd, &mut win_rect);

                SESSION.with(|cell| {
                    let mut borrow = cell.borrow_mut();
                    if let Some(s) = borrow.as_mut() {
                        s.mode = selected_mode;
                        s.dragging_selection = false;
                        s.freehand_points.clear();
                        overlay_to_redraw = s.overlay_hwnd;
                    }
                });

                render_and_present_pill(hwnd, win_rect.left, win_rect.top);
                if !overlay_to_redraw.is_invalid() {
                    let _ = InvalidateRect(Some(overlay_to_redraw), None, false);
                }
                raise_pill_above_overlay();
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let x = (lparam.0 as i16) as i32;
                let (compact, hint_hwnd) = SESSION.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .map(|s| (s.mode == CaptureMode::ColorPicker, s.hint_hwnd))
                        .unwrap_or((false, HWND::default()))
                });
                let slot = if compact {
                    let _ = ShowWindow(hint_hwnd, SW_HIDE);
                    slot_from_x(x, COMPACT_PILL_WIDTH, COMPACT_PILL_BTN_COUNT)
                } else {
                    slot_from_x(x, PILL_WIDTH, PILL_BTN_COUNT)
                };

                let (hover_changed, drag_offset) = SESSION.with(|cell| {
                    let mut borrow = cell.borrow_mut();
                    let Some(s) = borrow.as_mut() else {
                        return (false, None);
                    };
                    let changed = s.hovered_slot != Some(slot);
                    if changed {
                        s.hovered_slot = Some(slot);
                    }
                    (changed, s.dragging_pill.then_some(s.pill_drag_offset))
                });

                let mut win_rect = RECT::default();
                let _ = GetWindowRect(hwnd, &mut win_rect);

                if let Some(offset) = drag_offset {
                    let mut cursor = POINT::default();
                    let _ = GetCursorPos(&mut cursor);
                    let nx = cursor.x - offset.x;
                    let ny = cursor.y - offset.y;
                    render_and_present_pill(hwnd, nx, ny);
                } else if hover_changed {
                    render_and_present_pill(hwnd, win_rect.left, win_rect.top);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                SESSION.with(|cell| {
                    if let Some(s) = cell.borrow_mut().as_mut() {
                        s.dragging_pill = false;
                    }
                });
                LRESULT(0)
            }
            WM_TIMER => {
                if wparam.0 == FREEZE_DEBOUNCE_TIMER_ID {
                    // The cooldown elapsed: clear it and repaint the pill so
                    // the Freeze/Unfreeze entry is interactive again.
                    let remaining_ms = FREEZE_DEBOUNCE_UNTIL.with(|cell| {
                        let mut remaining = 0u32;
                        if let Some(until) = cell.get() {
                            let now = Instant::now();
                            if now >= until {
                                cell.set(None);
                            } else {
                                remaining = (until - now).as_millis() as u32 + 1;
                            }
                        }
                        remaining
                    });
                    if remaining_ms == 0 {
                        let _ = KillTimer(Some(hwnd), FREEZE_DEBOUNCE_TIMER_ID);
                        let mut r = RECT::default();
                        let _ = GetWindowRect(hwnd, &mut r);
                        render_and_present_pill(hwnd, r.left, r.top);
                    } else {
                        // WM_TIMER is an "at least" deadline: re-arm briefly.
                        let _ = SetTimer(
                            Some(hwnd),
                            FREEZE_DEBOUNCE_TIMER_ID,
                            remaining_ms,
                            None,
                        );
                    }
                }
                LRESULT(0)
            }
            WM_APP_CLOSE_SESSION => {
                // The color picker saved a color with a left click: end the
                // session, exactly like the pill's Exit slot.
                commit_and_close(None);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

pub fn open_frozen_pill_session(instance: HMODULE) -> Result<()> {
    if has_active_session() {
        return Ok(());
    }
    close_toast();

    let frozen = capture_frozen_displays()?;
    let vx = frozen.vx;
    let vy = frozen.vy;
    let vw = frozen.vw;
    let vh = frozen.vh;

    let primary_rect = frozen
        .displays
        .iter()
        .find(|d| d.is_primary)
        .map(|d| d.screen_rect)
        .unwrap_or(RECT {
            left: vx,
            top: vy,
            right: vx + vw,
            bottom: vy + vh,
        });

    let primary_w = primary_rect.right - primary_rect.left;
    let pill_x = primary_rect.left + (primary_w - PILL_WIDTH) / 2;
    let pill_y = primary_rect.top + 28;

    unsafe {
        let overlay_class: PCWSTR = w!("SnagitFrozenOverlayClass");
        let pill_class: PCWSTR = w!("SnagitFloatingPillClass");
        let hint_class: PCWSTR = w!("SnagitColorHintClass");

        let overlay_wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: overlay_class,
            ..Default::default()
        };
        let _ = RegisterClassW(&overlay_wc);

        let pill_wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(pill_wnd_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: pill_class,
            ..Default::default()
        };
        let _ = RegisterClassW(&pill_wc);

        let hint_wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(hint_wnd_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_HAND)?,
            lpszClassName: hint_class,
            ..Default::default()
        };
        let _ = RegisterClassW(&hint_wc);

        let overlay_hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            overlay_class,
            w!("Frozen Displays"),
            WS_POPUP,
            vx,
            vy,
            vw,
            vh,
            None,
            None,
            Some(instance.into()),
            None,
        )?;

        let pill_hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            pill_class,
            w!("Capture Mode Pill"),
            WS_POPUP,
            pill_x,
            pill_y,
            PILL_WIDTH,
            PILL_HEIGHT,
            None,
            None,
            Some(instance.into()),
            None,
        )?;

        let hint_hwnd = CreateWindowExW(
            WS_EX_LAYERED
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_TRANSPARENT,
            hint_class,
            w!("Color Hint"),
            WS_POPUP,
            0,
            0,
            HINT_WIDTH,
            HINT_HEIGHT,
            None,
            None,
            Some(instance.into()),
            None,
        )?;

        SESSION.with(|cell| {
            *cell.borrow_mut() = Some(SessionState {
                overlay_hwnd,
                pill_hwnd,
                hint_hwnd,
                mouse_hook: HHOOK::default(),
                frozen,
                mode: CaptureMode::Rectangle,
                previous_mode: CaptureMode::Rectangle,   // <-- init
                hovered_slot: None,
                dragging_selection: false,
                drag_start: POINT { x: 0, y: 0 },
                drag_current: POINT { x: 0, y: 0 },
                freehand_points: Vec::new(),
                hovered_display: None,
                dragging_pill: false,
                pill_drag_offset: POINT { x: 0, y: 0 },
                color_frozen: false,
            });
        });

        let _ = ShowWindow(overlay_hwnd, SW_SHOW);
        let _ = SetWindowPos(
            overlay_hwnd,
            Some(HWND_TOPMOST),
            vx,
            vy,
            vw,
            vh,
            SWP_NOACTIVATE,
        );
        let _ = SetForegroundWindow(overlay_hwnd);

        render_and_present_pill(pill_hwnd, pill_x, pill_y);
        let _ = ShowWindow(pill_hwnd, SW_SHOW);
    }

    Ok(())
}