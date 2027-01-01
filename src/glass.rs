//! What the windows of the app have in common: round corners, and text that looks good on any background.

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus::{
    FillModeAlternate, GdipAddPathArc, GdipClosePathFigure, GdipCreateLineBrush, GdipCreatePath, GdipDeleteBrush, GdipDeletePath, GdipFillPath, GpGraphics,
    GpPath, PointF, WrapModeTileFlipXY,
};

/// Windows 11 makes the corners round. The ones before it don't.
pub fn round(window: HWND) {
    let _ = unsafe { DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND as *const _ as _, 4) };
}

/// Draws text with the smooth shapes of ClearType, but without its colored edges.
/// The color goes from one at the left to another at the right.
pub fn text(dc: HDC, font: HFONT, text: &mut [u16], area: RECT, (left, right): (u32, u32), format: DRAW_TEXT_FORMAT) {
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    if width <= 0 || height <= 0 {
        return;
    }
    let header = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: width, biHeight: -height, biPlanes: 1, biBitCount: 32, ..Default::default() };
    let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
    unsafe {
        let own = CreateCompatibleDC(Some(dc));
        let mut pixels = std::ptr::null_mut();
        if let Ok(bitmap) = CreateDIBSection(Some(own), &info, DIB_RGB_COLORS, &mut pixels, None, 0) {
            let old = (SelectObject(own, bitmap.into()), SelectObject(own, font.into()));
            // White on black first. How bright a pixel gets is how much of the text it has.
            SetBkMode(own, TRANSPARENT);
            SetTextColor(own, COLORREF(0xFFFFFF));
            DrawTextW(own, text, &mut RECT { right: width, bottom: height, ..Default::default() }, format);
            let _ = GdiFlush();
            for (n, pixel) in std::slice::from_raw_parts_mut(pixels as *mut u32, (width * height) as usize).iter_mut().enumerate() {
                *pixel = covered(*pixel, mix(left, right, n as i32 % width, width));
            }
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
            let _ = GdiAlphaBlend(dc, area.left, area.top, width, height, own, 0, 0, width, height, blend);
            SelectObject(own, old.1);
            SelectObject(own, old.0);
            let _ = DeleteObject(bitmap.into());
        }
        let _ = DeleteDC(own);
    }
}

/// The color at a column between two colors.
fn mix(left: u32, right: u32, x: i32, width: i32) -> u32 {
    [16, 8, 0].iter().fold(0, |all, n| {
        let [a, b] = [left, right].map(|c| (c >> n & 0xFF) as i32);
        all | ((a + (b - a) * x / width) as u32) << n
    })
}

/// The text color, as solid as a white on black pixel is bright.
fn covered(pixel: u32, rgb: u32) -> u32 {
    let part = |color: u32, n: u32| color >> n & 0xFF;
    let solid = (part(pixel, 0) + part(pixel, 8) + part(pixel, 16)) / 3;
    [16, 8, 0].iter().fold(solid << 24, |all, n| all | part(rgb, *n) * solid / 255 << n)
}

pub unsafe fn rounded(x: f32, y: f32, width: f32, height: f32, radius: f32) -> *mut GpPath {
    let mut path = std::ptr::null_mut();
    unsafe {
        GdipCreatePath(FillModeAlternate, &mut path);
        let (d, r, b) = (radius * 2.0, x + width, y + height);
        for (x, y, start) in [(x, y, 180.0), (r - d, y, 270.0), (r - d, b - d, 0.0), (x, b - d, 90.0)] {
            GdipAddPathArc(path, x, y, d, d, start, 90.0);
        }
        GdipClosePathFigure(path);
    }
    path
}

pub unsafe fn fill(graphics: *mut GpGraphics, [x, y, w, h]: [f32; 4], round: f32, (from, to): (u32, u32), across: bool) {
    unsafe {
        let mut brush = std::ptr::null_mut();
        let (a, b) = if across { ((x - 1.0, y), (x + w + 1.0, y)) } else { ((x, y - 1.0), (x, y + h + 1.0)) };
        GdipCreateLineBrush(&PointF { X: a.0, Y: a.1 }, &PointF { X: b.0, Y: b.1 }, from, to, WrapModeTileFlipXY, &mut brush);
        let path = rounded(x, y, w, h, round);
        GdipFillPath(graphics, brush as _, path);
        GdipDeletePath(path);
        GdipDeleteBrush(brush as _);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_has_no_colored_edges() {
        assert_eq!(covered(0x000000, 0xE8E8EA), 0);
        assert_eq!(covered(0xFFFFFF, 0xF0702C), 0xFFF0702C);
        assert_eq!(covered(0xFF6600, 0xFFFFFF), 0x77777777);
        assert_eq!(mix(0xFFC04D, 0xE8401C, 0, 10), 0xFFC04D);
        assert_eq!(mix(0x000000, 0x6432C8, 5, 10), 0x321964);
    }
}
