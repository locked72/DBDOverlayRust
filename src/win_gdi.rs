//! Small zero-cost RAII wrappers for Win32 GDI handles (`HDC`, `HBITMAP`, `HGDIOBJ`)
//! so early returns or panics can never leak per-process GDI objects.

use core::ffi::c_void;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ,
};

/// Owns the screen device context from `GetDC(NULL)` and calls `ReleaseDC` on drop.
pub(crate) struct ScreenDc(HDC);

impl ScreenDc {
    pub(crate) fn acquire() -> Option<Self> {
        let hdc = unsafe { GetDC(HWND(std::ptr::null_mut())) };
        (!hdc.is_invalid()).then_some(Self(hdc))
    }

    #[inline]
    pub(crate) fn raw(&self) -> HDC {
        self.0
    }
}

impl Drop for ScreenDc {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                ReleaseDC(HWND(std::ptr::null_mut()), self.0);
            }
        }
    }
}

/// Owns a memory device context from `CreateCompatibleDC` and calls `DeleteDC` on drop.
pub(crate) struct MemDc(HDC);

impl MemDc {
    pub(crate) fn create_compatible(screen: &ScreenDc) -> Option<Self> {
        let hdc = unsafe { CreateCompatibleDC(screen.raw()) };
        (!hdc.is_invalid()).then_some(Self(hdc))
    }

    #[inline]
    pub(crate) fn raw(&self) -> HDC {
        self.0
    }
}

impl Drop for MemDc {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

/// Owns an `HBITMAP` and calls `DeleteObject` on drop.
pub(crate) struct OwnedBitmap(HBITMAP);

impl OwnedBitmap {
    pub(crate) fn create_compatible(screen: &ScreenDc, w: i32, h: i32) -> Option<Self> {
        let hbm = unsafe { CreateCompatibleBitmap(screen.raw(), w, h) };
        (!hbm.is_invalid()).then_some(Self(hbm))
    }

    #[inline]
    pub(crate) fn raw(&self) -> HBITMAP {
        self.0
    }
}

impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteObject(self.0);
            }
        }
    }
}

/// Temporarily selects a GDI object into a memory DC and restores the previous object on drop.
pub(crate) struct SelectedObj {
    dc: HDC,
    old: HGDIOBJ,
}

impl SelectedObj {
    pub(crate) fn select_bitmap(dc: &MemDc, bmp: &OwnedBitmap) -> Self {
        let old = unsafe { SelectObject(dc.raw(), bmp.raw()) };
        Self { dc: dc.raw(), old }
    }
}

impl Drop for SelectedObj {
    fn drop(&mut self) {
        if !self.dc.is_invalid() && !self.old.is_invalid() {
            unsafe {
                SelectObject(self.dc, self.old);
            }
        }
    }
}

/// Persistent top-down 32-bit BGRA DIB section selected into its own compatible `MemDc`.
/// Guarantees exact Win32 teardown order (`SelectObject(old)` -> `DeleteObject(hbm)` -> `DeleteDC(dc)`).
pub(crate) struct CachedDib {
    dc: HDC,
    hbm: HBITMAP,
    old_hbm: HGDIOBJ,
    bits: *mut c_void,
    w: i32,
    h: i32,
}

impl CachedDib {
    pub(crate) fn create(screen: &ScreenDc, w: i32, h: i32) -> Option<Self> {
        if w <= 0 || h <= 0 {
            return None;
        }
        let mem = MemDc::create_compatible(screen)?;
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h; // top-down DIB
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits_ptr: *mut c_void = std::ptr::null_mut();
        let hbm = unsafe { CreateDIBSection(mem.raw(), &bi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) }.ok()?;
        if hbm.is_invalid() || bits_ptr.is_null() {
            if !hbm.is_invalid() {
                unsafe {
                    let _ = DeleteObject(hbm);
                }
            }
            return None;
        }
        let dc = mem.raw();
        std::mem::forget(mem); // Ownership transferred to `CachedDib`
        let old_hbm = unsafe { SelectObject(dc, hbm) };
        Some(Self {
            dc,
            hbm,
            old_hbm,
            bits: bits_ptr,
            w,
            h,
        })
    }

    #[inline]
    pub(crate) fn dc(&self) -> HDC {
        self.dc
    }

    #[inline]
    pub(crate) fn width(&self) -> i32 {
        self.w
    }

    #[inline]
    pub(crate) fn height(&self) -> i32 {
        self.h
    }

    /// Mutable 32-bit BGRA pixel slice (`w * h` pixels).
    #[inline]
    pub(crate) fn pixels_u32_mut(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits as *mut u32, (self.w * self.h) as usize) }
    }
}

impl Drop for CachedDib {
    fn drop(&mut self) {
        unsafe {
            if !self.dc.is_invalid() && !self.old_hbm.is_invalid() {
                SelectObject(self.dc, self.old_hbm);
                self.old_hbm = HGDIOBJ::default();
            }
            if !self.hbm.is_invalid() {
                let _ = DeleteObject(self.hbm);
                self.hbm = HBITMAP::default();
            }
            if !self.dc.is_invalid() {
                let _ = DeleteDC(self.dc);
                self.dc = HDC::default();
            }
        }
        self.bits = std::ptr::null_mut();
        self.w = 0;
        self.h = 0;
    }
}
