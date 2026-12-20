use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};

use thiserror::Error;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HGDIOBJ,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    GetForegroundWindow, HICON, ICONINFO, MF_CHECKED, MF_SEPARATOR, MF_STRING, PostMessageW,
    SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_LBUTTONUP, WM_NULL,
    WM_RBUTTONUP,
};
use windows::core::w;

use crate::platform::{WM_APP_QUIT, WM_APP_TRAY, WM_APP_TRAY_CMD, autostart};

const TRAY_ID: u32 = 1;
const TIP: &str = "TaskbarVolume";

pub const CMD_OPEN_CONFIG: usize = 1;
pub const CMD_RELOAD_CONFIG: usize = 2;
pub const CMD_TOGGLE_AUTOSTART: usize = 3;
pub const CMD_QUIT: usize = 4;

static MENU_OPEN: AtomicBool = AtomicBool::new(false);

struct MenuOpenGuard;

impl Drop for MenuOpenGuard {
    fn drop(&mut self) {
        MENU_OPEN.store(false, Ordering::Release);
    }
}

#[derive(Debug, Error)]
pub enum TrayError {
    #[error("не удалось создать иконку трея")]
    Icon,
    #[error("Shell_NotifyIcon(NIM_ADD) вернул false")]
    Add,
}

pub struct Tray {
    data: NOTIFYICONDATAW,
    icon: HICON,
}

impl Tray {
    pub fn new(owner: HWND) -> Result<Self, TrayError> {
        let icon = create_tray_icon().ok_or(TrayError::Icon)?;
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: owner,
            uID: TRAY_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: icon,
            ..Default::default()
        };
        copy_tip(&mut data.szTip, TIP);

        if unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.0 == 0 {
            unsafe {
                let _ = DestroyIcon(icon);
            }
            return Err(TrayError::Add);
        }

        log::info!("трей: иконка добавлена");
        Ok(Self { data, icon })
    }

    pub fn recreate(&self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_ADD, &self.data) };
        log::info!("трей: иконка пересоздана после TaskbarCreated");
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
            if !self.icon.is_invalid() {
                let _ = DestroyIcon(self.icon);
            }
        }
        log::info!("трей: иконка удалена");
    }
}

pub fn handle_callback(owner: HWND, lparam: LPARAM) {
    let event = (lparam.0 as usize & 0xFFFF) as u32;
    if event == WM_LBUTTONUP || event == WM_RBUTTONUP {
        show_menu(owner);
    }
}

fn show_menu(owner: HWND) {
    if MENU_OPEN.swap(true, Ordering::AcqRel) {
        return;
    }
    let _guard = MenuOpenGuard;

    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        log::warn!("трей: не удалось создать меню");
        return;
    };

    let autostart_flags = if autostart::is_installed() {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };

    let built = unsafe {
        AppendMenuW(menu, MF_STRING, CMD_OPEN_CONFIG, w!("Открыть конфиг"))
            .and_then(|()| {
                AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_RELOAD_CONFIG,
                    w!("Перезагрузить конфиг"),
                )
            })
            .and_then(|()| AppendMenuW(menu, MF_SEPARATOR, 0, None))
            .and_then(|()| {
                AppendMenuW(menu, autostart_flags, CMD_TOGGLE_AUTOSTART, w!("Автозапуск"))
            })
            .and_then(|()| AppendMenuW(menu, MF_SEPARATOR, 0, None))
            .and_then(|()| AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("Выход")))
    };

    if let Err(err) = built {
        log::warn!("трей: не удалось собрать меню: {err}");
        unsafe {
            let _ = DestroyMenu(menu);
        }
        return;
    }

    let mut point = POINT::default();
    if unsafe { GetCursorPos(&mut point) }.is_err() {
        unsafe {
            let _ = DestroyMenu(menu);
        }
        return;
    }

    unsafe {
        let previous = GetForegroundWindow();
        let _ = SetForegroundWindow(owner);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            Some(0),
            owner,
            None,
        );
        let _ = DestroyMenu(menu);
        if !previous.is_invalid() && previous != owner {
            let _ = SetForegroundWindow(previous);
        }
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));

        let cmd = command.0 as usize;
        if cmd == CMD_QUIT {
            let _ = PostMessageW(Some(owner), WM_APP_QUIT, WPARAM(0), LPARAM(0));
        } else if cmd != 0 {
            let _ = PostMessageW(Some(owner), WM_APP_TRAY_CMD, WPARAM(cmd), LPARAM(0));
        }
    }
}

fn copy_tip(target: &mut [u16; 128], text: &str) {
    let mut index = 0usize;
    for unit in text.encode_utf16().take(target.len() - 1) {
        target[index] = unit;
        index += 1;
    }
    target[index] = 0;
}

/// Программно рисует 32×32 ARGB иконку динамика/эквалайзера без внешних .ico файлов.
fn create_tray_icon() -> Option<HICON> {
    const SIZE: i32 = 32;
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return None;
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIZE,
            biHeight: -SIZE,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits_ptr: *mut c_void = std::ptr::null_mut();
    let color_bmp: HBITMAP =
        match unsafe { CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) } {
            Ok(b) => b,
            Err(_) => {
                unsafe {
                    let _ = DeleteDC(dc);
                }
                return None;
            }
        };

    if !bits_ptr.is_null() {
        let pixels = unsafe {
            std::slice::from_raw_parts_mut(bits_ptr.cast::<u8>(), (SIZE * SIZE * 4) as usize)
        };
        paint_icon_pixels(pixels, SIZE as usize);
    }

    let mask_bytes = vec![0u8; (SIZE as usize * SIZE as usize) / 8];
    let mask_bmp = unsafe { CreateBitmap(SIZE, SIZE, 1, 1, Some(mask_bytes.as_ptr().cast())) };

    let icon = if !mask_bmp.is_invalid() {
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        unsafe { CreateIconIndirect(&info) }.ok()
    } else {
        None
    };

    unsafe {
        if !mask_bmp.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(mask_bmp.0));
        }
        let _ = DeleteObject(HGDIOBJ(color_bmp.0));
        let _ = DeleteDC(dc);
    }

    icon
}

fn paint_icon_pixels(pixels: &mut [u8], size: usize) {
    let s = size as f32;
    for y in 0..size {
        for x in 0..size {
            let idx = (y * size + x) * 4;
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            let panel_dist = rounded_box_sdf(fx - s * 0.5, fy - s * 0.5, 14.0, 14.0, 6.0);
            if panel_dist > 0.7 {
                pixels[idx..idx + 4].copy_from_slice(&[0, 0, 0, 0]);
                continue;
            }

            let panel_alpha = (0.7 - panel_dist).clamp(0.0, 1.0);
            let mut r = 24.0_f32;
            let mut g = 24.0_f32;
            let mut b = 28.0_f32;

            if panel_dist > -1.1 {
                r = 68.0;
                g = 68.0;
                b = 76.0;
            }

            // Три столбика уровня громкости внутри значка
            let bar1 = rounded_box_sdf(fx - 10.0, fy - 19.0, 1.8, 4.0, 1.0);
            let bar2 = rounded_box_sdf(fx - 16.0, fy - 16.0, 1.8, 7.0, 1.0);
            let bar3 = rounded_box_sdf(fx - 22.0, fy - 14.0, 1.8, 9.0, 1.0);

            if bar1 <= 0.0 || bar2 <= 0.0 {
                r = 226.0;
                g = 232.0;
                b = 240.0;
            }
            if bar3 <= 0.0 {
                r = 160.0;
                g = 174.0;
                b = 192.0;
            }

            let a = (panel_alpha * 255.0).round() as u8;
            pixels[idx] = b.round().clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = r.round().clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = a;
        }
    }
}

fn rounded_box_sdf(px: f32, py: f32, half_w: f32, half_h: f32, radius: f32) -> f32 {
    let qx = px.abs() - (half_w - radius);
    let qy = py.abs() - (half_h - radius);
    let out_len = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let in_dist = qx.max(qy).min(0.0);
    out_len + in_dist - radius
}
