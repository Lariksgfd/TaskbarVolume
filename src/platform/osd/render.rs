//! GDI+ отрисовка компактного OSD: прогресс-бар громкости с процентом или "Нет звука".

use std::ptr;

use thiserror::Error;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DT_CENTER, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FillRect, FrameRect, HBRUSH, HDC, HFONT,
    HGDIOBJ, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::Graphics::GdiPlus::{
    FillModeAlternate, GdipAddPathArc, GdipClosePathFigure, GdipCreateFromHDC, GdipCreatePath,
    GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath, GdipFillPath,
    GdipSetSmoothingMode, GdiplusShutdown, GdiplusStartup, GdiplusStartupInput, GpBrush,
    GpGraphics, GpPath, GpSolidFill, SmoothingModeAntiAlias,
};

use crate::core::layout::OsdMetrics;

use super::theme::Theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsdContent {
    Volume(u8),
    NoSound,
}

pub struct GdiPlus {
    token: usize,
}

impl GdiPlus {
    pub fn new() -> Result<Self, GdiPlusError> {
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            DebugEventCallback: 0,
            SuppressBackgroundThread: false.into(),
            SuppressExternalCodecs: false.into(),
        };
        let mut token = 0usize;
        let status = unsafe { GdiplusStartup(&mut token, &input, ptr::null_mut()) };
        if status.0 != 0 {
            return Err(GdiPlusError::Status(status.0));
        }
        Ok(Self { token })
    }
}

impl Drop for GdiPlus {
    fn drop(&mut self) {
        unsafe { GdiplusShutdown(self.token) };
    }
}

#[derive(Debug, Error)]
pub enum GdiPlusError {
    #[error("GDI+ не инициализировался: status {0}")]
    Status(i32),
}

pub struct PaintParams<'a> {
    pub width: i32,
    pub height: i32,
    pub content: OsdContent,
    pub theme: &'a Theme,
    pub metrics: &'a OsdMetrics,
    pub font: HFONT,
    pub bg: HBRUSH,
    pub frame: HBRUSH,
    pub draw_fallback_frame: bool,
}

pub fn paint(hdc: HDC, params: &PaintParams<'_>) {
    if params.width <= 0 || params.height <= 0 {
        return;
    }

    let memory = unsafe { CreateCompatibleDC(Some(hdc)) };
    if memory.0.is_null() {
        return;
    }
    let bitmap = unsafe { CreateCompatibleBitmap(hdc, params.width, params.height) };
    if bitmap.0.is_null() {
        unsafe {
            let _ = DeleteDC(memory);
        }
        return;
    }

    let old_bitmap = unsafe { SelectObject(memory, HGDIOBJ(bitmap.0)) };
    let rect = RECT {
        left: 0,
        top: 0,
        right: params.width,
        bottom: params.height,
    };

    unsafe {
        FillRect(memory, &rect, params.bg);
        if params.draw_fallback_frame {
            FrameRect(memory, &rect, params.frame);
        }
        SetBkMode(memory, TRANSPARENT);
    }

    match params.content {
        OsdContent::Volume(percent) => {
            draw_progress_bar(memory, params, percent.min(100));
            draw_volume_text(memory, params, percent.min(100));
        }
        OsdContent::NoSound => {
            draw_no_sound_text(memory, params);
        }
    }

    unsafe {
        let _ = BitBlt(
            hdc,
            0,
            0,
            params.width,
            params.height,
            Some(memory),
            0,
            0,
            SRCCOPY,
        );
        SelectObject(memory, old_bitmap);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory);
    }
}

fn draw_progress_bar(memory: HDC, params: &PaintParams<'_>, percent: u8) {
    let m = params.metrics;
    let bar_left = m.padding_x;
    let bar_right = (params.width - m.padding_x - m.text_width - m.gap_x).max(bar_left + 16);
    let bar_top = (params.height - m.bar_height) / 2;
    let bar_bottom = bar_top + m.bar_height;

    let mut graphics: *mut GpGraphics = ptr::null_mut();
    if unsafe { GdipCreateFromHDC(memory, &mut graphics) }.0 != 0 {
        return;
    }
    unsafe {
        GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
    }

    rounded_fill(
        graphics,
        bar_left,
        bar_top,
        bar_right,
        bar_bottom,
        m.bar_radius,
        params.theme.track_argb(),
    );

    if percent > 0 {
        let bar_w = bar_right - bar_left;
        let fill_w = compute_fill_width(bar_w, m.bar_height, percent);
        let fill_right = (bar_left + fill_w).min(bar_right);
        rounded_fill(
            graphics,
            bar_left,
            bar_top,
            fill_right,
            bar_bottom,
            m.bar_radius,
            params.theme.accent_argb(),
        );
    }

    unsafe {
        let _ = GdipDeleteGraphics(graphics);
    }
}

fn compute_fill_width(bar_width: i32, bar_height: i32, percent: u8) -> i32 {
    if percent == 0 || bar_width <= 0 {
        return 0;
    }
    let proportional = ((f64::from(bar_width) * f64::from(percent.min(100))) / 100.0).round() as i32;
    proportional.max(bar_height.min(bar_width)).min(bar_width)
}

fn draw_volume_text(memory: HDC, params: &PaintParams<'_>, percent: u8) {
    let m = params.metrics;
    let mut text_rect = RECT {
        left: params.width - m.padding_x - m.text_width,
        top: 0,
        right: params.width - m.padding_x,
        bottom: params.height,
    };
    let mut label: Vec<u16> = format!("{percent}%").encode_utf16().collect();
    draw_label(memory, params.font, params.theme.text, &mut label, &mut text_rect, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
}

fn draw_no_sound_text(memory: HDC, params: &PaintParams<'_>) {
    let mut rect = RECT {
        left: params.metrics.padding_x,
        top: 0,
        right: params.width - params.metrics.padding_x,
        bottom: params.height,
    };
    let mut label: Vec<u16> = "Нет звука".encode_utf16().collect();
    draw_label(
        memory,
        params.font,
        params.theme.muted_text,
        &mut label,
        &mut rect,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

fn draw_label(
    memory: HDC,
    font: HFONT,
    color: windows::Win32::Foundation::COLORREF,
    label: &mut [u16],
    rect: &mut RECT,
    flags: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
) {
    let has_font = !font.0.is_null();
    let old_font = if has_font {
        unsafe { SelectObject(memory, HGDIOBJ(font.0)) }
    } else {
        HGDIOBJ(ptr::null_mut())
    };

    unsafe {
        SetTextColor(memory, color);
        DrawTextW(memory, label, rect, flags);
    }

    if has_font {
        unsafe {
            SelectObject(memory, old_font);
        }
    }
}

fn rounded_fill(
    graphics: *mut GpGraphics,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    radius: i32,
    argb: u32,
) {
    let max_radius = ((right - left).min(bottom - top) / 2).max(1);
    let radius = radius.clamp(1, max_radius);
    let diameter = (radius * 2) as f32;
    let left_f = left as f32;
    let top_f = top as f32;
    let right_f = right as f32;
    let bottom_f = bottom as f32;

    let mut path: *mut GpPath = ptr::null_mut();
    if unsafe { GdipCreatePath(FillModeAlternate, &mut path) }.0 != 0 {
        return;
    }

    unsafe {
        GdipAddPathArc(path, left_f, top_f, diameter, diameter, 180.0, 90.0);
        GdipAddPathArc(
            path,
            right_f - diameter,
            top_f,
            diameter,
            diameter,
            270.0,
            90.0,
        );
        GdipAddPathArc(
            path,
            right_f - diameter,
            bottom_f - diameter,
            diameter,
            diameter,
            0.0,
            90.0,
        );
        GdipAddPathArc(
            path,
            left_f,
            bottom_f - diameter,
            diameter,
            diameter,
            90.0,
            90.0,
        );
        GdipClosePathFigure(path);
    }

    let mut brush: *mut GpSolidFill = ptr::null_mut();
    if unsafe { GdipCreateSolidFill(argb, &mut brush) }.0 == 0 {
        unsafe {
            GdipFillPath(graphics, brush.cast::<GpBrush>(), path);
            let _ = GdipDeleteBrush(brush.cast::<GpBrush>());
        }
    }
    unsafe {
        let _ = GdipDeletePath(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_width_is_bounded_and_visible_for_nonzero() {
        assert_eq!(compute_fill_width(100, 8, 0), 0);
        assert_eq!(compute_fill_width(100, 8, 2), 8);
        assert_eq!(compute_fill_width(100, 8, 50), 50);
        assert_eq!(compute_fill_width(100, 8, 100), 100);
    }
}
