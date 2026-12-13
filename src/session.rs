use std::{
    cell::RefCell,
    mem::size_of,
    path::{Path, PathBuf},
};
use image::RgbaImage;
use windows::{
    core::{w, Result, PCWSTR},
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::{
            BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection,
            CreateFontW, CreatePen, CreateSolidBrush, DeleteDC, DeleteObject, EndPaint, FillRect,
            GetDC, GetTextExtentPoint32W, InvalidateRect, LineTo, MoveToEx, Polyline, ReleaseDC,
            SelectObject, SetBkMode, SetTextColor, TextOutW, AC_SRC_ALPHA, AC_SRC_OVER,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLIP_DEFAULT_PRECIS,
            DEFAULT_CHARSET, DEFAULT_QUALITY, DIB_RGB_COLORS, FF_DONTCARE, FW_MEDIUM, FW_SEMIBOLD,
            HBRUSH, HDC, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
        },
        UI::{
            Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE},
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowRect,
                KillTimer, LoadCursorW, RegisterClassW, SetForegroundWindow, SetTimer,
                SetWindowPos, ShowWindow, SystemParametersInfoW, UpdateLayeredWindow, CS_HREDRAW,
                CS_VREDRAW, HWND_TOPMOST, IDC_ARROW, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOSIZE, SW_HIDE, SW_SHOW, SW_SHOWNORMAL, ULW_ALPHA, WM_DESTROY, WM_ERASEBKGND,
                WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
                WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
                WS_EX_TOPMOST, WS_POPUP,
            },
        },
    },
};

use crate::capture::{
    capture_frozen_displays, colorref, copy_rgba_to_clipboard, crop_freehand_image,
    crop_rect_image, save_rgba_screenshot, FrozenCapture,
};

const PILL_WIDTH: i32 = 600;
const PILL_HEIGHT: i32 = 44;
const PILL_BTN_COUNT: i32 = 5;
const PILL_RADIUS: f64 = 8.0;
const BTN_RADIUS: f64 = 5.0;

const PREVIEW_BOX_W: i32 = 304;
const PREVIEW_BOX_H: i32 = 304;
const PREVIEW_MAX_W: u32 = 300;
const PREVIEW_MAX_H: u32 = 300;
const TOAST_WIDTH: i32 = 332;
const TOAST_HEIGHT: i32 = 372;
const TOAST_RADIUS: f64 = 8.0;
const TOAST_TIMER_ID: usize = 42;
const TOAST_DURATION_MS: u32 = 3500;

const MA_NOACTIVATE: isize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptureMode {
    Rectangle,
    Freehand,
    OneDisplay,
    AllDisplays,
}

impl CaptureMode {
    fn label(self) -> &'static str {
        match self {
            CaptureMode::Rectangle => "Rectangle",
            CaptureMode::Freehand => "Freehand",
            CaptureMode::OneDisplay => "1 Display",
            CaptureMode::AllDisplays => "All Displays",
        }
    }
}

struct SessionState {
    overlay_hwnd: HWND,
    pill_hwnd: HWND,
    frozen: FrozenCapture,
    mode: CaptureMode,
    hovered_slot: Option<i32>,
    dragging_selection: bool,
    drag_start: POINT,
    drag_current: POINT,
    freehand_points: Vec<POINT>,
    hovered_display: Option<usize>,
    dragging_pill: bool,
    pill_drag_offset: POINT,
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
}

thread_local! {
    static SESSION: RefCell<Option<SessionState>> = const { RefCell::new(None) };
    static TOAST: RefCell<Option<ToastState>> = const { RefCell::new(None) };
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

pub fn close_session() {
    let extracted = SESSION.with(|cell| cell.borrow_mut().take());
    if let Some(state) = extracted {
        unsafe {
            if !state.pill_hwnd.is_invalid() {
                let _ = DestroyWindow(state.pill_hwnd);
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
    show_bottom_right_toast(title, subtitle, None, None);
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
                show_bottom_right_toast("Screenshot saved", &status, Some(path), preview);
            }
            Err(err) => {
                eprintln!("Failed to save screenshot: {err}");
                let title = if copied {
                    "Copied to clipboard"
                } else {
                    "Capture failed"
                };
                show_bottom_right_toast(title, "Could not write PNG file", None, preview);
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

fn slot_from_x(x: i32) -> i32 {
    let slot_w = PILL_WIDTH / PILL_BTN_COUNT;
    (x / slot_w).clamp(0, PILL_BTN_COUNT - 1)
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

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_KEYDOWN => {
                if wparam.0 as u32 == VK_ESCAPE.0 as u32 {
                    commit_and_close(None);
                }
                LRESULT(0)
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
                        CaptureMode::Rectangle => {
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
                            CaptureMode::Rectangle => {
                                if s.drag_current.x != pt.x || s.drag_current.y != pt.y {
                                    s.drag_current = pt;
                                    return true;
                                }
                            }
                            CaptureMode::Freehand => {
                                if let Some(last) = s.freehand_points.last() {
                                    let dx = x - last.x;
                                    let dy = y - last.y;
                                    if dx * dx + dy * dy >= 16 {
                                        s.freehand_points.push(pt);
                                        return true;
                                    }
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
                    match s.mode {
                        CaptureMode::Rectangle => {
                            s.drag_current = pt;
                            let r = RECT {
                                left: s.drag_start.x,
                                top: s.drag_start.y,
                                right: s.drag_current.x,
                                bottom: s.drag_current.y,
                            };
                            Some(crop_rect_image(&s.frozen.rgba, r, vw, vh))
                        }
                        CaptureMode::Freehand => {
                            s.freehand_points.push(pt);
                            let poly = s.freehand_points.clone();
                            Some(crop_freehand_image(&s.frozen.rgba, &poly, vw, vh))
                        }
                        _ => None,
                    }
                });

                if let Some(img_opt) = finished {
                    commit_and_close(img_opt);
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
                    let old_dim = SelectObject(dim_dc, s.frozen.dimmed_hbitmap.into());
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

                    if s.mode == CaptureMode::Rectangle && s.dragging_selection {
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
                        let brush = CreateSolidBrush(colorref(56, 189, 248));
                        draw_thick_rect(back_dc, r, 2, brush);
                        let _ = DeleteObject(brush.into());
                    }

                    if s.mode == CaptureMode::Freehand && s.freehand_points.len() >= 2 {
                        let pen = CreatePen(PS_SOLID, 3, colorref(56, 189, 248));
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

unsafe fn render_and_present_pill(hwnd: HWND, x: i32, y: i32) {
    unsafe {
        let (current_mode, hovered_slot) = SESSION.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|s| (s.mode, s.hovered_slot))
                .unwrap_or((CaptureMode::Rectangle, None))
        });

        let mut buf = vec![0u8; (PILL_WIDTH * PILL_HEIGHT * 4) as usize];
        draw_aa_rounded_rect(
            &mut buf,
            PILL_WIDTH,
            PILL_HEIGHT,
            RECT {
                left: 0,
                top: 0,
                right: PILL_WIDTH,
                bottom: PILL_HEIGHT,
            },
            PILL_RADIUS,
            (30, 34, 42, 255),
            Some((75, 85, 104, 255)),
            1.5,
        );

        let labels = [
            CaptureMode::Rectangle.label(),
            CaptureMode::Freehand.label(),
            CaptureMode::OneDisplay.label(),
            CaptureMode::AllDisplays.label(),
            "Cancel",
        ];
        let slot_w = PILL_WIDTH / PILL_BTN_COUNT;

        for i in 0..PILL_BTN_COUNT {
            let left = i * slot_w + 5;
            let right = (i + 1) * slot_w - 5;
            let top = 6;
            let bottom = PILL_HEIGHT - 6;

            let is_active = match i {
                0 => current_mode == CaptureMode::Rectangle,
                1 => current_mode == CaptureMode::Freehand,
                2 => current_mode == CaptureMode::OneDisplay,
                3 => current_mode == CaptureMode::AllDisplays,
                _ => false,
            };
            let is_hovered = hovered_slot == Some(i);

            if is_active {
                draw_aa_rounded_rect(
                    &mut buf,
                    PILL_WIDTH,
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
                let col = if i == 4 {
                    (127, 29, 44, 255)
                } else {
                    (51, 59, 74, 255)
                };
                draw_aa_rounded_rect(
                    &mut buf,
                    PILL_WIDTH,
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
            biWidth: PILL_WIDTH,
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

                let divider_pen = CreatePen(PS_SOLID, 1, colorref(65, 75, 92));
                let old_p = SelectObject(mem_dc, divider_pen.into());
                let sep_x = 4 * slot_w;
                let _ = MoveToEx(mem_dc, sep_x, 11, None);
                let _ = LineTo(mem_dc, sep_x, PILL_HEIGHT - 11);
                let _ = SelectObject(mem_dc, old_p);
                let _ = DeleteObject(divider_pen.into());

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
                for (i, text) in labels.iter().enumerate() {
                    let idx = i as i32;
                    let left = idx * slot_w + 5;
                    let right = (idx + 1) * slot_w - 5;
                    let top = 6;
                    let bottom = PILL_HEIGHT - 6;

                    let is_active = match idx {
                        0 => current_mode == CaptureMode::Rectangle,
                        1 => current_mode == CaptureMode::Freehand,
                        2 => current_mode == CaptureMode::OneDisplay,
                        3 => current_mode == CaptureMode::AllDisplays,
                        _ => false,
                    };

                    let chosen_font = if is_active { active_font } else { font };
                    let old_f = SelectObject(mem_dc, chosen_font.into());

                    let text_color = if is_active {
                        colorref(255, 255, 255)
                    } else if idx == 4 {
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

                let mut read_back = vec![0u8; (PILL_WIDTH * PILL_HEIGHT * 4) as usize];
                core::ptr::copy_nonoverlapping(
                    bits.cast::<u8>(),
                    read_back.as_mut_ptr(),
                    read_back.len(),
                );
                for py in 0..PILL_HEIGHT {
                    for px in 0..PILL_WIDTH {
                        let idx = ((py * PILL_WIDTH + px) * 4) as usize;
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

                present_layered_bgra(hwnd, x, y, PILL_WIDTH, PILL_HEIGHT, &read_back);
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

                let slot = slot_from_x(x);
                if slot == 4 {
                    commit_and_close(None);
                    return LRESULT(0);
                }

                let selected_mode = match slot {
                    0 => CaptureMode::Rectangle,
                    1 => CaptureMode::Freehand,
                    2 => CaptureMode::OneDisplay,
                    _ => CaptureMode::AllDisplays,
                };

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
                let slot = slot_from_x(x);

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

        SESSION.with(|cell| {
            *cell.borrow_mut() = Some(SessionState {
                overlay_hwnd,
                pill_hwnd,
                frozen,
                mode: CaptureMode::Rectangle,
                hovered_slot: None,
                dragging_selection: false,
                drag_start: POINT { x: 0, y: 0 },
                drag_current: POINT { x: 0, y: 0 },
                freehand_points: Vec::new(),
                hovered_display: None,
                dragging_pill: false,
                pill_drag_offset: POINT { x: 0, y: 0 },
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