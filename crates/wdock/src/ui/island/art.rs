//! The cover: its bitmap, the playing app's icon, and the live window preview
//! shown when the source set no cover.

use std::mem::ManuallyDrop;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_BRUSH_PROPERTIES, ID2D1Bitmap1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::Matrix3x2;

use super::style::{CONTROL, DIM, Formats, with_alpha};
use super::{GLYPH_MUSIC, Island, LOG_TARGET};
use crate::platform::wininfo;
use crate::ui::bar::PaintCx;
use crate::ui::gfx::{rect, rounded};
use crate::ui::text;
use crate::ui::thumbs::Thumbnail;

/// The visible, unminimized top-level window whose title contains the track
/// title (browsers title their window after the playing tab), topmost first.
fn playing_window(title: &str) -> Option<HWND> {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::EnumWindows;
    use windows::core::BOOL;
    struct Search {
        needle: String,
        own: u32,
        found: Option<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        if wininfo::is_visible(hwnd)
            && !wininfo::is_minimized(hwnd)
            && wininfo::process_id(hwnd) != search.own
            && wininfo::title(hwnd).to_lowercase().contains(&search.needle)
        {
            search.found = Some(hwnd);
            return false.into();
        }
        true.into()
    }
    let mut search = Search {
        needle: title.to_lowercase(),
        own: unsafe { windows::Win32::System::Threading::GetCurrentProcessId() },
        found: None,
    };
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut search as *mut Search as isize)) };
    search.found
}

impl Island {
    /// The cover as a bitmap for this window's device context, cached per track.
    fn art_bitmap(&mut self, cx: &PaintCx) -> Option<ID2D1Bitmap1> {
        let media = self.media.as_ref()?;
        if let Some((id, bitmap)) = &self.art
            && *id == media.art_id
        {
            return Some(bitmap.clone());
        }
        let art = media.art.as_ref()?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: ManuallyDrop::new(None),
        };
        let bitmap = unsafe {
            cx.dc.CreateBitmap(D2D_SIZE_U { width: art.width, height: art.height }, Some(art.pixels.as_ptr().cast()), art.width * 4, &props)
        };
        let id = media.art_id;
        match bitmap {
            Ok(bitmap) => {
                self.art = Some((id, bitmap.clone()));
                Some(bitmap)
            }
            Err(err) => {
                log::warn!(target: LOG_TARGET, "album art bitmap: {err}");
                None
            }
        }
    }

    pub(super) fn app_icon_bitmap(&mut self, cx: &PaintCx) -> Option<ID2D1Bitmap1> {
        let media = self.media.as_ref()?;
        if let Some((id, bitmap)) = &self.app_icon && *id == media.art_id {
            return Some(bitmap.clone());
        }
        let icon = media.app_icon.as_ref()?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: ManuallyDrop::new(None),
        };
        let bitmap = unsafe { cx.dc.CreateBitmap(D2D_SIZE_U { width: icon.width, height: icon.height }, Some(icon.pixels.as_ptr().cast()), icon.width * 4, &props) }.ok()?;
        self.app_icon = Some((media.art_id, bitmap.clone()));
        Some(bitmap)
    }

    /// The cover in `dest` with rounded corners, the playing app's icon on a
    /// dim tile, or a music note on one.
    pub(super) fn paint_art(&mut self, cx: &PaintCx, formats: &Formats, dest: D2D_RECT_F, radius: f32, alpha: f32) {
        let bitmap = self.art_bitmap(cx);
        let is_icon = self.media.as_ref().is_some_and(|m| m.art_is_icon);
        if let (Some(bitmap), true) = (&bitmap, is_icon) {
            if let Ok(brush) = cx.gfx.brush(with_alpha(CONTROL, alpha)) {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(dest, radius), &brush) };
            }
            // Inset, drawn as a picture rather than filling the tile.
            let side = (dest.right - dest.left) * 0.62;
            let left = ((dest.left + dest.right - side) / 2.0).round();
            let top = ((dest.top + dest.bottom - side) / 2.0).round();
            unsafe {
                cx.dc.DrawBitmap(
                    bitmap,
                    Some(&rect(left, top, left + side, top + side)),
                    alpha,
                    windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    None,
                    None,
                )
            };
            return;
        }
        if let Some(bitmap) = bitmap {
            let size = unsafe { bitmap.GetPixelSize() }.width as f32;
            let scale = (dest.right - dest.left) / size;
            let props = D2D1_BRUSH_PROPERTIES {
                opacity: alpha,
                transform: Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: dest.left, M32: dest.top },
            };
            if let Ok(brush) = unsafe { cx.dc.CreateBitmapBrush(&bitmap, None, Some(&props)) } {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(dest, radius), &brush) };
                return;
            }
        }
        if let Ok(brush) = cx.gfx.brush(with_alpha(CONTROL, alpha)) {
            unsafe { cx.dc.FillRoundedRectangle(&rounded(dest, radius), &brush) };
        }
        text::draw(cx, GLYPH_MUSIC, &formats.icon_small, dest, with_alpha(DIM, alpha));
    }

    /// Shows the playing window live over the cover tile while the panel is
    /// up and the source set no cover of its own. DWM composes it, so it
    /// costs wdock nothing per frame; it is dropped as soon as the panel goes.
    pub(super) fn sync_thumbnail(&mut self, panel_alpha: f32) {
        let wanted = self.media.as_ref().filter(|m| m.art_is_icon && !m.title.is_empty() && panel_alpha > 0.0);
        let Some(media) = wanted else {
            self.thumb = None;
            return;
        };
        if self.thumb.as_ref().is_none_or(|(title, _)| *title != media.title) {
            let source = playing_window(&media.title);
            let thumb = source.and_then(|source| Thumbnail::register(self.hwnd, source));
            self.thumb = Some((media.title.clone(), thumb));
        }
        if let Some((_, Some(thumb))) = &self.thumb {
            let opacity = (panel_alpha.clamp(0.0, 1.0) * 255.0) as u8;
            if thumb.place(self.panel.art, opacity).is_none() {
                thumb.hide();
            }
        }
    }
}
