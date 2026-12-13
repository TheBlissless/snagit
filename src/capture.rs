use std::{
    ffi::OsString,
    fs,
    mem::size_of,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use image::{ImageBuffer, Rgba, RgbaImage};
use windows::{
    core::{BOOL, Error, Result, GUID},
    Win32::{
        Foundation::{COLORREF, GlobalFree, HANDLE, LPARAM, POINT, RECT},
        Graphics::Gdi::{
            BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC,
            DeleteObject, EnumDisplayMonitors, GetDC, GetDIBits, GetMonitorInfoW, GetPixel,
            ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
            HDC, HMONITOR, MONITORINFOEXW, SRCCOPY,
        },
        System::{
            Com::CoTaskMemFree,
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        },
        UI::{
            Shell::{
                FOLDERID_Pictures, FOLDERID_Screenshots, SHGetKnownFolderPath, KF_FLAG_CREATE,
                KNOWN_FOLDER_FLAG,
            },
            WindowsAndMessaging::{
                GetSystemMetrics, MONITORINFOF_PRIMARY, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
                SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
            },
        },
    },
};

#[derive(Clone)]
pub struct DisplayInfo {
    /// Virtual-screen relative coordinates (0..vw, 0..vh)
    pub rel_rect: RECT,
    /// Desktop screen coordinates (used for positioning windows)
    pub screen_rect: RECT,
    pub is_primary: bool,
}

pub struct FrozenCapture {
    pub vx: i32,
    pub vy: i32,
    pub vw: i32,
    pub vh: i32,
    pub rgba: RgbaImage,
    pub bright_hbitmap: HBITMAP,
    pub dimmed_hbitmap: HBITMAP,
    pub displays: Vec<DisplayInfo>,
}

impl FrozenCapture {
    pub unsafe fn destroy_bitmaps(&self) {
        unsafe {
            if !self.bright_hbitmap.is_invalid() {
                let _ = DeleteObject(self.bright_hbitmap.into());
            }
            if !self.dimmed_hbitmap.is_invalid() {
                let _ = DeleteObject(self.dimmed_hbitmap.into());
            }
        }
    }
}

pub fn colorref(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

unsafe fn known_folder_path(folder_id: &GUID, create: bool) -> Result<PathBuf> {
    unsafe {
        let flags = if create {
            KF_FLAG_CREATE
        } else {
            KNOWN_FOLDER_FLAG(0)
        };
        let raw_ptr = SHGetKnownFolderPath(folder_id, flags, None)?;
        let len = (0usize..)
            .take_while(|&i| *raw_ptr.0.add(i) != 0)
            .count();
        let slice = std::slice::from_raw_parts(raw_ptr.0, len);
        let path = PathBuf::from(OsString::from_wide(slice));
        CoTaskMemFree(Some(raw_ptr.0.cast()));
        Ok(path)
    }
}

pub fn screenshots_dir() -> Result<PathBuf> {
    unsafe {
        if let Ok(dir) = known_folder_path(&FOLDERID_Screenshots, true) {
            fs::create_dir_all(&dir).map_err(|_| Error::from_thread())?;
            return Ok(dir);
        }
        let mut fallback = known_folder_path(&FOLDERID_Pictures, true)?;
        fallback.push("Screenshots");
        fs::create_dir_all(&fallback).map_err(|_| Error::from_thread())?;
        Ok(fallback)
    }
}

pub fn save_rgba_screenshot(img: &RgbaImage) -> Result<PathBuf> {
    let dir = screenshots_dir()?;
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let out_path = dir.join(format!("Screenshot_{millis}.png"));
    img.save(&out_path).map_err(|_| Error::from_thread())?;
    Ok(out_path)
}

pub fn copy_rgba_to_clipboard(img: &RgbaImage) -> Result<()> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Ok(());
    }

    let header_size = size_of::<BITMAPINFOHEADER>();
    let pixel_bytes = (w as usize) * (h as usize) * 4;
    let total_bytes = header_size + pixel_bytes;

    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, total_bytes)?;
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            return Err(Error::from_thread());
        }

        let bmi = BITMAPINFOHEADER {
            biSize: header_size as u32,
            biWidth: w as i32,
            biHeight: h as i32,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: pixel_bytes as u32,
            ..Default::default()
        };

        core::ptr::copy_nonoverlapping(
            (&bmi as *const BITMAPINFOHEADER).cast::<u8>(),
            ptr.cast::<u8>(),
            header_size,
        );

        let dst_pixels = ptr.cast::<u8>().add(header_size);
        for row in 0..h {
            let src_y = h - 1 - row;
            let row_offset = (row as usize) * (w as usize) * 4;
            for col in 0..w {
                let px = img.get_pixel(col, src_y);
                let out_idx = row_offset + (col as usize) * 4;
                *dst_pixels.add(out_idx) = px[2];
                *dst_pixels.add(out_idx + 1) = px[1];
                *dst_pixels.add(out_idx + 2) = px[0];
                *dst_pixels.add(out_idx + 3) = px[3];
            }
        }

        let _ = GlobalUnlock(hmem);

        if OpenClipboard(None).is_err() {
            return Err(Error::from_thread());
        }

        if EmptyClipboard().is_err() {
            let _ = CloseClipboard();
            return Err(Error::from_thread());
        }

        const CF_DIB: u32 = 8;
        let set_res = SetClipboardData(CF_DIB, Some(HANDLE(hmem.0)));
        let _ = CloseClipboard();
        set_res.map(|_| ())
    }
}

pub fn copy_text_to_clipboard(text: &str) -> Result<()> {
    unsafe {
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = wide.len() * size_of::<u16>();

        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes)?;
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return Err(Error::from_thread());
        }
        core::ptr::copy_nonoverlapping(wide.as_ptr().cast::<u8>(), ptr.cast::<u8>(), bytes);
        let _ = GlobalUnlock(hmem);

        if OpenClipboard(None).is_err() {
            let _ = GlobalFree(Some(hmem));
            return Err(Error::from_thread());
        }
        if EmptyClipboard().is_err() {
            let _ = CloseClipboard();
            let _ = GlobalFree(Some(hmem));
            return Err(Error::from_thread());
        }

        const CF_UNICODETEXT: u32 = 13;
        let set_res = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0)));
        let _ = CloseClipboard();
        if set_res.is_err() {
            let _ = GlobalFree(Some(hmem));
        }
        set_res.map(|_| ())
    }
}

/// Reads the current desktop pixel color at screen coordinates `(x, y)`.
pub fn screen_pixel_color(x: i32, y: i32) -> Option<(u8, u8, u8)> {
    unsafe {
        let dc = GetDC(None);
        if dc.is_invalid() {
            return None;
        }
        let value = GetPixel(dc, x, y);
        let _ = ReleaseDC(None, dc);
        let raw = value.0;
        if raw == u32::MAX {
            return None;
        }
        Some((raw as u8, (raw >> 8) as u8, (raw >> 16) as u8))
    }
}

unsafe fn create_topdown_dib(hdc: HDC, w: i32, h: i32, bgra_src: &[u8]) -> Result<HBITMAP> {
    unsafe {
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

        let mut bits_ptr: *mut core::ffi::c_void = core::ptr::null_mut();
        let hbmp = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)?;
        if bits_ptr.is_null() {
            let _ = DeleteObject(hbmp.into());
            return Err(Error::from_thread());
        }
        core::ptr::copy_nonoverlapping(bgra_src.as_ptr(), bits_ptr.cast::<u8>(), bgra_src.len());
        Ok(hbmp)
    }
}

unsafe extern "system" fn enum_monitor_cb(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _lprc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    unsafe {
        let ctx = &mut *(lparam.0 as *mut (i32, i32, Vec<DisplayInfo>));
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmonitor, &mut mi.monitorInfo as *mut _ as *mut _).as_bool() {
            let r = mi.monitorInfo.rcMonitor;
            let is_primary = (mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
            ctx.2.push(DisplayInfo {
                rel_rect: RECT {
                    left: r.left - ctx.0,
                    top: r.top - ctx.1,
                    right: r.right - ctx.0,
                    bottom: r.bottom - ctx.1,
                },
                screen_rect: r,
                is_primary,
            });
        }
        BOOL(1)
    }
}

fn enumerate_displays(vx: i32, vy: i32) -> Vec<DisplayInfo> {
    unsafe {
        let mut ctx: (i32, i32, Vec<DisplayInfo>) = (vx, vy, Vec::new());
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_monitor_cb),
            LPARAM(&mut ctx as *mut _ as isize),
        );
        ctx.2
    }
}

pub fn capture_frozen_displays() -> Result<FrozenCapture> {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);

        if vw <= 0 || vh <= 0 {
            return Err(Error::from_thread());
        }

        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err(Error::from_thread());
        }

        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            let _ = ReleaseDC(None, screen_dc);
            return Err(Error::from_thread());
        }

        let capture_bmp = CreateCompatibleBitmap(screen_dc, vw, vh);
        if capture_bmp.is_invalid() {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return Err(Error::from_thread());
        }

        let old_obj = SelectObject(mem_dc, capture_bmp.into());
        let blt_ok = BitBlt(mem_dc, 0, 0, vw, vh, Some(screen_dc), vx, vy, SRCCOPY);

        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: vw,
            biHeight: -vh,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        let pixel_count = (vw as usize) * (vh as usize);
        let mut bgra = vec![0u8; pixel_count * 4];
        let lines = GetDIBits(
            mem_dc,
            capture_bmp,
            0,
            vh as u32,
            Some(bgra.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        );

        let _ = SelectObject(mem_dc, old_obj);
        let _ = DeleteObject(capture_bmp.into());
        let _ = DeleteDC(mem_dc);

        if blt_ok.is_err() || lines == 0 {
            let _ = ReleaseDC(None, screen_dc);
            return Err(Error::from_thread());
        }

        let mut dimmed_bgra = bgra.clone();
        for chunk in dimmed_bgra.chunks_exact_mut(4) {
            chunk[0] = ((chunk[0] as u16 * 148) >> 8) as u8;
            chunk[1] = ((chunk[1] as u16 * 148) >> 8) as u8;
            chunk[2] = ((chunk[2] as u16 * 148) >> 8) as u8;
            chunk[3] = 255;
        }

        let bright_hbitmap = create_topdown_dib(screen_dc, vw, vh, &bgra);
        let dimmed_hbitmap = create_topdown_dib(screen_dc, vw, vh, &dimmed_bgra);
        let _ = ReleaseDC(None, screen_dc);

        let bright_hbitmap = bright_hbitmap?;
        let dimmed_hbitmap = match dimmed_hbitmap {
            Ok(bmp) => bmp,
            Err(e) => {
                let _ = DeleteObject(bright_hbitmap.into());
                return Err(e);
            }
        };

        for chunk in bgra.chunks_exact_mut(4) {
            chunk.swap(0, 2);
            chunk[3] = 255;
        }

        let rgba = match ImageBuffer::<Rgba<u8>, _>::from_raw(vw as u32, vh as u32, bgra) {
            Some(img) => img,
            None => {
                let _ = DeleteObject(bright_hbitmap.into());
                let _ = DeleteObject(dimmed_hbitmap.into());
                return Err(Error::from_thread());
            }
        };

        let displays = enumerate_displays(vx, vy);
        Ok(FrozenCapture {
            vx,
            vy,
            vw,
            vh,
            rgba,
            bright_hbitmap,
            dimmed_hbitmap,
            displays,
        })
    }
}

fn point_in_polygon(px: f32, py: f32, poly: &[POINT]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let xi = poly[i].x as f32;
        let yi = poly[i].y as f32;
        let xj = poly[j].x as f32;
        let yj = poly[j].y as f32;

        let intersects = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / ((yj - yi).abs().max(1e-5)) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub fn crop_rect_image(src: &RgbaImage, r: RECT, vw: i32, vh: i32) -> Option<RgbaImage> {
    let left = r.left.min(r.right).clamp(0, vw);
    let right = r.left.max(r.right).clamp(0, vw);
    let top = r.top.min(r.bottom).clamp(0, vh);
    let bottom = r.top.max(r.bottom).clamp(0, vh);

    let w = (right - left) as u32;
    let h = (bottom - top) as u32;
    if w == 0 || h == 0 {
        return None;
    }

    let mut out = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let px = src.get_pixel(left as u32 + x, top as u32 + y);
            out.put_pixel(x, y, *px);
        }
    }
    Some(out)
}

pub fn crop_freehand_image(src: &RgbaImage, poly: &[POINT], vw: i32, vh: i32) -> Option<RgbaImage> {
    if poly.len() < 3 {
        return None;
    }
    let min_x = poly.iter().map(|p| p.x).min()?.clamp(0, vw);
    let max_x = poly.iter().map(|p| p.x).max()?.clamp(0, vw);
    let min_y = poly.iter().map(|p| p.y).min()?.clamp(0, vh);
    let max_y = poly.iter().map(|p| p.y).max()?.clamp(0, vh);

    let w = (max_x - min_x) as u32;
    let h = (max_y - min_y) as u32;
    if w == 0 || h == 0 {
        return None;
    }

    let mut out = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let gx = min_x + x as i32;
            let gy = min_y + y as i32;
            if point_in_polygon(gx as f32 + 0.5, gy as f32 + 0.5, poly) {
                out.put_pixel(x, y, *src.get_pixel(gx as u32, gy as u32));
            } else {
                out.put_pixel(x, y, Rgba([0, 0, 0, 0]));
            }
        }
    }
    Some(out)
}