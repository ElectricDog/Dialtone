// Draw into the UI thread's temporary bitmap. GDI+ uses device coordinates,
// so account for the offset when repainting just the transport strip.
use super::{GetViewportOrgEx, HDC, POINT, RECT, SetViewportOrgEx, rgb};
use std::{mem::zeroed, ptr::null_mut};
use windows_sys::Win32::Graphics::GdiPlus as gp;
pub struct Graphics(usize);
impl Graphics {
    pub fn start() -> anyhow::Result<Self> {
        unsafe {
            let mut token = 0;
            let input = gp::GdiplusStartupInput {
                GdiplusVersion: 1,
                SuppressExternalCodecs: 1,
                ..zeroed()
            };
            anyhow::ensure!(
                gp::GdiplusStartup(&mut token, &input, null_mut()) == 0,
                "Could not start Windows GDI+"
            );
            Ok(Self(token))
        }
    }
}
impl Drop for Graphics {
    fn drop(&mut self) {
        unsafe {
            gp::GdiplusShutdown(self.0);
        }
    }
}
pub fn draw(dc: HDC, r: RECT, radius: i32, color: u32, img: Option<&dialtone::art::Tile>) -> bool {
    unsafe {
        let mut origin: POINT = zeroed();
        GetViewportOrgEx(dc, &mut origin);
        SetViewportOrgEx(dc, 0, 0, null_mut());
        let mut g = null_mut();
        let mut solid = null_mut();
        let mut texture = null_mut();
        let mut bitmap = null_mut();
        let mut path = null_mut();
        let x = (r.left + origin.x) as f32;
        let y = (r.top + origin.y) as f32;
        let w = (r.right - r.left) as f32;
        let h = (r.bottom - r.top) as f32;
        let d = (radius * 2) as f32;
        let d = d.min(w).min(h);
        let success = (|| {
            if gp::GdipCreateFromHDC(dc, &mut g) != 0 {
                return false;
            }
            gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias8x8);
            gp::GdipSetPixelOffsetMode(g, gp::PixelOffsetModeHalf);
            let brush = if let Some(t) = img {
                if t.w <= 0 || t.h <= 0 || t.pixels.len() != t.w as usize * t.h as usize * 4 {
                    return false;
                }
                if gp::GdipCreateBitmapFromScan0(
                    t.w,
                    t.h,
                    t.w * 4,
                    0x26200a,
                    t.pixels.as_ptr(),
                    &mut bitmap,
                ) != 0
                {
                    return false;
                }
                if gp::GdipCreateTexture(bitmap.cast(), gp::WrapModeClamp, &mut texture) != 0 {
                    return false;
                }
                gp::GdipScaleTextureTransform(
                    texture,
                    w / t.w as f32,
                    h / t.h as f32,
                    gp::MatrixOrderAppend,
                );
                gp::GdipTranslateTextureTransform(texture, x, y, gp::MatrixOrderAppend);
                texture.cast()
            } else {
                if gp::GdipCreateSolidFill(0xff000000 | rgb(color), &mut solid) != 0 {
                    return false;
                }
                solid.cast()
            };
            if d == w && d == h {
                return gp::GdipFillEllipse(g, brush, x, y, w, h) == 0;
            }
            if gp::GdipCreatePath(gp::FillModeWinding, &mut path) != 0 {
                return false;
            }
            for (u, v, a) in [
                (x, y, 180.),
                (x + w - d, y, 270.),
                (x + w - d, y + h - d, 0.),
                (x, y + h - d, 90.),
            ] {
                if gp::GdipAddPathArc(path, u, v, d, d, a, 90.) != 0 {
                    return false;
                }
            }
            gp::GdipClosePathFigure(path);
            gp::GdipFillPath(g, brush, path) == 0
        })();
        if !path.is_null() {
            gp::GdipDeletePath(path);
        }
        if !solid.is_null() {
            gp::GdipDeleteBrush(solid.cast());
        }
        if !texture.is_null() {
            gp::GdipDeleteBrush(texture.cast());
        }
        if !bitmap.is_null() {
            gp::GdipDisposeImage(bitmap.cast());
        }
        if !g.is_null() {
            gp::GdipDeleteGraphics(g);
        }
        SetViewportOrgEx(dc, origin.x, origin.y, null_mut());
        success
    }
}
