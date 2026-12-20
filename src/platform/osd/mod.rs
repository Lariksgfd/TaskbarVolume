//! Неактивируемая всплывающая мини-панелька OSD над кнопкой панели задач.

pub mod render;
pub mod theme;

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr;

use thiserror::Error;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_BORDER_COLOR, DWMWA_CLOAKED,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_PITCH, DeleteObject, EndPaint, FW_MEDIUM, HBRUSH, HFONT, HGDIOBJ,
    InvalidateRect, OUT_DEFAULT_PRECIS, PAINTSTRUCT, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, GWLP_USERDATA, GetClientRect,
    GetWindowLongPtrW, GetWindowRect, HTTRANSPARENT, HWND_TOPMOST, IDC_ARROW, IsWindowVisible,
    KillTimer, LWA_ALPHA, LoadCursorW, MA_NOACTIVATE, RegisterClassW, SW_HIDE, SW_SHOWNA,
    SWP_NOACTIVATE, SWP_NOSIZE, SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WM_DWMCOLORIZATIONCOLORCHANGED, WM_ERASEBKGND, WM_MOUSEACTIVATE,
    WM_NCHITTEST, WM_PAINT, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::config::{Config, ThemeMode};
use crate::core::layout::{MonitorRect, OsdMetrics, OsdPlacement, compute_osd_placement};
use crate::core::taskbar_item::UiaRect;

use self::render::{GdiPlus, OsdContent, PaintParams};
use self::theme::Theme;

const OSD_CLASS: PCWSTR = w!("TaskbarVolumeOsd");
const OSD_TITLE: PCWSTR = w!("TaskbarVolumeOsd");
const TIMER_HIDE: usize = 1;
const TIMER_PREVIEW_CHECK: usize = 2;
const PREVIEW_CHECK_INTERVAL_MS: u32 = 60;
const OSD_ALPHA: u8 = 245;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OsdShowRequest {
    pub button_rect: UiaRect,
    pub monitor_rect: MonitorRect,
    pub dpi: u32,
    pub content: OsdContent,
}

#[derive(Debug, Error)]
pub enum OsdError {
    #[error("OSD: {0}")]
    Windows(#[from] windows::core::Error),
    #[error("OSD GDI+: {0}")]
    GdiPlus(#[from] render::GdiPlusError),
}

struct OsdState {
    theme_mode: ThemeMode,
    accent: String,
    timeout_ms: u32,
    dpi: u32,
    content: OsdContent,
    visible: bool,
    has_dwm_border: bool,
    theme: Theme,
    metrics: OsdMetrics,
    last_button_rect: UiaRect,
    last_monitor_rect: MonitorRect,
    last_placement: OsdPlacement,
    bg: HBRUSH,
    frame: HBRUSH,
    font: HFONT,
}

impl OsdState {
    fn new(config: &Config) -> Self {
        let mut st = Self {
            theme_mode: config.theme,
            accent: config.accent.clone(),
            timeout_ms: config.osd_timeout_ms,
            dpi: 96,
            content: OsdContent::Volume(0),
            visible: false,
            has_dwm_border: false,
            theme: Theme::load(config.theme, &config.accent),
            metrics: OsdMetrics::for_dpi(96),
            last_button_rect: UiaRect::new(0, 0, 0, 0),
            last_monitor_rect: MonitorRect::new(0, 0, 1920, 1080),
            last_placement: OsdPlacement {
                x: 0,
                y: 0,
                width: 158,
                height: 34,
            },
            bg: HBRUSH(ptr::null_mut()),
            frame: HBRUSH(ptr::null_mut()),
            font: HFONT(ptr::null_mut()),
        };
        st.rebuild_resources(96);
        st
    }

    fn rebuild_resources(&mut self, dpi: u32) {
        self.dpi = dpi;
        self.metrics = OsdMetrics::for_dpi(dpi);
        self.theme = Theme::load(self.theme_mode, &self.accent);
        self.delete_gdi();

        self.bg = unsafe { CreateSolidBrush(self.theme.bg) };
        self.frame = unsafe { CreateSolidBrush(self.theme.frame) };
        self.font = unsafe {
            CreateFontW(
                self.metrics.font_height,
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
                CLEARTYPE_QUALITY,
                u32::from(DEFAULT_PITCH.0),
                w!("Segoe UI"),
            )
        };
    }

    fn prepare_show(&mut self, req: OsdShowRequest) -> (OsdPlacement, COLORREF, u32) {
        if req.dpi != self.dpi || self.font.0.is_null() {
            self.rebuild_resources(req.dpi);
        }
        self.content = req.content;
        self.visible = true;
        self.last_button_rect = req.button_rect;
        self.last_monitor_rect = req.monitor_rect;

        let width = match req.content {
            OsdContent::Volume(_) => self.metrics.width_volume,
            OsdContent::NoSound => self.metrics.width_no_sound,
        };
        let preview_rect = find_visible_taskbar_preview(req.monitor_rect);
        let placement = compute_osd_placement(
            req.button_rect,
            preview_rect,
            req.monitor_rect,
            width,
            self.metrics.height,
            &self.metrics,
        );
        self.last_placement = placement;
        (placement, self.theme.frame, self.timeout_ms)
    }

    fn recheck_preview_placement(&mut self) -> Option<OsdPlacement> {
        if !self.visible {
            return None;
        }
        let preview_rect = find_visible_taskbar_preview(self.last_monitor_rect);
        let placement = compute_osd_placement(
            self.last_button_rect,
            preview_rect,
            self.last_monitor_rect,
            self.last_placement.width,
            self.last_placement.height,
            &self.metrics,
        );
        if placement.x != self.last_placement.x || placement.y != self.last_placement.y {
            self.last_placement = placement;
            Some(placement)
        } else {
            None
        }
    }

    fn refresh_theme(&mut self) -> (COLORREF, bool) {
        self.rebuild_resources(self.dpi);
        (self.theme.frame, self.visible)
    }

    fn paint(&self, hwnd: HWND, hdc: windows::Win32::Graphics::Gdi::HDC) {
        let mut rect = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut rect) }.is_err() {
            return;
        }
        let params = PaintParams {
            width: rect.right - rect.left,
            height: rect.bottom - rect.top,
            content: self.content,
            theme: &self.theme,
            metrics: &self.metrics,
            font: self.font,
            bg: self.bg,
            frame: self.frame,
            draw_fallback_frame: !self.has_dwm_border,
        };
        render::paint(hdc, &params);
    }

    fn delete_gdi(&mut self) {
        if !self.bg.0.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.bg.0));
            }
            self.bg = HBRUSH(ptr::null_mut());
        }
        if !self.frame.0.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.frame.0));
            }
            self.frame = HBRUSH(ptr::null_mut());
        }
        if !self.font.0.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.font.0));
            }
            self.font = HFONT(ptr::null_mut());
        }
    }
}

impl Drop for OsdState {
    fn drop(&mut self) {
        self.delete_gdi();
    }
}

pub struct OsdWindow {
    hwnd: HWND,
    state: Box<RefCell<OsdState>>,
    _gdiplus: GdiPlus,
}

impl OsdWindow {
    pub fn create(config: &Config) -> Result<Self, OsdError> {
        let gdiplus = GdiPlus::new()?;
        let instance = unsafe { GetModuleHandleW(None) }?;
        let hinstance = HINSTANCE(instance.0);
        let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();

        let wc = WNDCLASSW {
            lpfnWndProc: Some(osd_proc),
            hInstance: hinstance,
            hCursor: cursor,
            lpszClassName: OSD_CLASS,
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT,
                OSD_CLASS,
                OSD_TITLE,
                WS_POPUP,
                0,
                0,
                158,
                34,
                None,
                None,
                Some(hinstance),
                None,
            )
        }?;

        if let Err(err) =
            unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), OSD_ALPHA, LWA_ALPHA) }
        {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(OsdError::Windows(err));
        }

        let corner = DWMWCP_ROUND;
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner as *const DWM_WINDOW_CORNER_PREFERENCE as *const c_void,
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            )
        };

        let mut raw_state = OsdState::new(config);
        raw_state.has_dwm_border = apply_dwm_border(hwnd, raw_state.theme.frame);
        let state = Box::new(RefCell::new(raw_state));
        unsafe {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                (&*state as *const RefCell<OsdState>).cast::<c_void>() as isize,
            );
        }

        Ok(Self {
            hwnd,
            state,
            _gdiplus: gdiplus,
        })
    }

    pub fn reload_config(&mut self, config: &Config) {
        let (border, visible) = {
            let mut st = self.state.borrow_mut();
            st.theme_mode = config.theme;
            st.accent = config.accent.clone();
            st.timeout_ms = config.osd_timeout_ms;
            st.refresh_theme()
        };
        apply_dwm_border(self.hwnd, border);
        if visible {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
                let _ = UpdateWindow(self.hwnd);
            }
        }
    }

    pub fn show(&mut self, req: OsdShowRequest) {
        let (placement, border, timeout_ms) = {
            let mut st = self.state.borrow_mut();
            st.prepare_show(req)
        };

        apply_dwm_border(self.hwnd, border);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                placement.x,
                placement.y,
                placement.width,
                placement.height,
                SWP_NOACTIVATE,
            );
            let _ = ShowWindow(self.hwnd, SW_SHOWNA);
            let _ = InvalidateRect(Some(self.hwnd), None, false);
            let _ = UpdateWindow(self.hwnd);
            let _ = KillTimer(Some(self.hwnd), TIMER_HIDE);
            let _ = KillTimer(Some(self.hwnd), TIMER_PREVIEW_CHECK);
            let _ = SetTimer(Some(self.hwnd), TIMER_HIDE, timeout_ms, None);
            let _ = SetTimer(
                Some(self.hwnd),
                TIMER_PREVIEW_CHECK,
                PREVIEW_CHECK_INTERVAL_MS,
                None,
            );
        }
    }

    pub fn hide_now(&mut self) {
        {
            let mut st = self.state.borrow_mut();
            st.visible = false;
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_HIDE);
            let _ = KillTimer(Some(self.hwnd), TIMER_PREVIEW_CHECK);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Drop for OsdWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_HIDE);
            let _ = KillTimer(Some(self.hwnd), TIMER_PREVIEW_CHECK);
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// Ищет видимое окно предпросмотра панели задач (`TaskListThumbnailWnd`) на указанном мониторе.
pub fn find_visible_taskbar_preview(monitor: MonitorRect) -> Option<UiaRect> {
    let mut after: Option<HWND> = None;
    for _ in 0..16 {
        let Ok(hwnd) = (unsafe { FindWindowExW(None, after, w!("TaskListThumbnailWnd"), None) })
        else {
            break;
        };
        if hwnd.is_invalid() {
            break;
        }
        after = Some(hwnd);

        if !unsafe { IsWindowVisible(hwnd) }.as_bool() || is_dwm_cloaked(hwnd) {
            continue;
        }

        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
            continue;
        }
        if rect.right <= rect.left || rect.bottom <= rect.top {
            continue;
        }

        let intersects_monitor = rect.right > monitor.left
            && rect.left < monitor.right
            && rect.bottom > monitor.top
            && rect.top < monitor.bottom;
        if intersects_monitor {
            return Some(UiaRect::new(rect.left, rect.top, rect.right, rect.bottom));
        }
    }
    None
}

fn is_dwm_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let res = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    res.is_ok() && cloaked != 0
}

fn apply_dwm_border(hwnd: HWND, color: COLORREF) -> bool {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &color as *const COLORREF as *const c_void,
            std::mem::size_of::<COLORREF>() as u32,
        )
    }
    .is_ok()
}

fn is_theme_setting(name: Option<&str>) -> bool {
    match name {
        None => true,
        Some(value) => value.eq_ignore_ascii_case("ImmersiveColorSet"),
    }
}

fn setting_change_name(lparam: LPARAM) -> Option<String> {
    if lparam.0 == 0 {
        return None;
    }
    let pointer = lparam.0 as *const u16;
    let mut len = 0usize;
    while len < 256 {
        let unit = unsafe { *pointer.add(len) };
        if unit == 0 {
            break;
        }
        len += 1;
    }
    let units = unsafe { std::slice::from_raw_parts(pointer, len) };
    Some(String::from_utf16_lossy(units))
}

unsafe extern "system" fn osd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<OsdState>;
    if raw.is_null() {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    let cell = unsafe { &*raw };

    match message {
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
            if let Ok(state) = cell.try_borrow() {
                state.paint(hwnd, hdc);
            }
            unsafe {
                let _ = EndPaint(hwnd, &paint);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => {
            if wparam.0 == TIMER_HIDE {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    state.visible = false;
                }
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_HIDE);
                    let _ = KillTimer(Some(hwnd), TIMER_PREVIEW_CHECK);
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            } else if wparam.0 == TIMER_PREVIEW_CHECK
                && let Ok(mut state) = cell.try_borrow_mut()
                && let Some(placement) = state.recheck_preview_placement()
            {
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        placement.x,
                        placement.y,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOSIZE,
                    );
                }
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_SETTINGCHANGE => {
            if is_theme_setting(setting_change_name(lparam).as_deref())
                && let Ok(mut state) = cell.try_borrow_mut()
            {
                let (border, visible) = state.refresh_theme();
                apply_dwm_border(hwnd, border);
                if visible {
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                        let _ = UpdateWindow(hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        WM_DWMCOLORIZATIONCOLORCHANGED => {
            if let Ok(mut state) = cell.try_borrow_mut() {
                let (border, visible) = state.refresh_theme();
                apply_dwm_border(hwnd, border);
                if visible {
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                        let _ = UpdateWindow(hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}
