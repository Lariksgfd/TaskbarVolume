use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

use thiserror::Error;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, FindWindowExW, FindWindowW, GetWindowRect, HC_ACTION, HHOOK, IsWindowVisible,
    MSLLHOOKSTRUCT, SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE_LL, WM_MOUSEWHEEL,
};
use windows::core::w;

use crate::core::taskbar_item::UiaRect;

const HOOK_BUTTON_TTL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WheelEvent {
    pub x: i32,
    pub y: i32,
    pub delta: i32,
}

#[derive(Debug, Clone, Copy)]
struct KnownButtonRect {
    rect: RECT,
    updated_at: Instant,
}

static HOOK: AtomicIsize = AtomicIsize::new(0);
static WHEEL_SENDER: Mutex<Option<SyncSender<WheelEvent>>> = Mutex::new(None);
static LAST_BUTTON_RECT: Mutex<Option<KnownButtonRect>> = Mutex::new(None);

#[derive(Debug, Error)]
pub enum HookError {
    #[error("не удалось установить WH_MOUSE_LL: {0}")]
    Install(#[from] windows::core::Error),
    #[error("хук уже установлен")]
    AlreadyInstalled,
}

pub struct MouseWheelHook;

impl MouseWheelHook {
    pub fn install(sender: SyncSender<WheelEvent>) -> Result<Self, HookError> {
        if HOOK.load(Ordering::Acquire) != 0 {
            return Err(HookError::AlreadyInstalled);
        }

        if let Ok(mut guard) = WHEEL_SENDER.lock() {
            *guard = Some(sender);
        }

        let module = unsafe { GetModuleHandleW(None) }
            .ok()
            .map(|m| HINSTANCE(m.0));
        let hook = match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), module, 0) } {
            Ok(h) => h,
            Err(err) => {
                if let Ok(mut guard) = WHEEL_SENDER.lock() {
                    *guard = None;
                }
                return Err(HookError::Install(err));
            }
        };

        HOOK.store(hook.0 as isize, Ordering::Release);
        log::info!("хук WH_MOUSE_LL установлен");
        Ok(Self)
    }
}

impl Drop for MouseWheelHook {
    fn drop(&mut self) {
        let raw = HOOK.swap(0, Ordering::AcqRel);
        if raw != 0 {
            unsafe {
                let _ = UnhookWindowsHookEx(HHOOK(raw as *mut c_void));
            }
            log::info!("хук WH_MOUSE_LL снят");
        }
        if let Ok(mut guard) = WHEEL_SENDER.lock() {
            *guard = None;
        }
        clear_known_button_rect();
    }
}

pub fn update_known_button_rect(rect: UiaRect) {
    if let Ok(mut guard) = LAST_BUTTON_RECT.try_lock() {
        *guard = Some(KnownButtonRect {
            rect: RECT {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            },
            updated_at: Instant::now(),
        });
    }
}

pub fn clear_known_button_rect() {
    if let Ok(mut guard) = LAST_BUTTON_RECT.try_lock() {
        *guard = None;
    }
}

fn is_known_button_point(pt: POINT) -> bool {
    let Ok(guard) = LAST_BUTTON_RECT.try_lock() else {
        return false;
    };
    let Some(entry) = *guard else {
        return false;
    };
    entry.updated_at.elapsed() <= HOOK_BUTTON_TTL && rect_contains(entry.rect, pt.x, pt.y)
}

unsafe extern "system" fn low_level_mouse_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Реагируем ТОЛЬКО на WM_MOUSEWHEEL; СКМ и остальные кнопки не трогаем.
    if code == HC_ACTION as i32 && wparam.0 as u32 == WM_MOUSEWHEEL {
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let delta = ((info.mouseData >> 16) as i16) as i32;
        if delta != 0 && is_point_on_taskbar(info.pt) {
            if let Ok(guard) = WHEEL_SENDER.try_lock()
                && let Some(tx) = guard.as_ref()
            {
                let _ = tx.try_send(WheelEvent {
                    x: info.pt.x,
                    y: info.pt.y,
                    delta,
                });
            }
            if is_known_button_point(info.pt) {
                return LRESULT(1);
            }
        }
    }

    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Сверхбыстрая проверка в хуке: находится ли курсор внутри прямоугольника
/// главной (`Shell_TrayWnd`) или дополнительной (`Shell_SecondaryTrayWnd`) панели задач.
fn is_point_on_taskbar(pt: POINT) -> bool {
    if let Ok(primary) = unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }
        && is_hwnd_hit(primary, pt)
    {
        return true;
    }

    let mut after: Option<HWND> = None;
    for _ in 0..16 {
        let Ok(secondary) =
            (unsafe { FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), None) })
        else {
            break;
        };
        if secondary.is_invalid() {
            break;
        }
        if is_hwnd_hit(secondary, pt) {
            return true;
        }
        after = Some(secondary);
    }

    false
}

fn is_hwnd_hit(hwnd: HWND, pt: POINT) -> bool {
    if hwnd.is_invalid() || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return false;
    }
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return false;
    }
    rect_contains(rect, pt.x, pt.y)
}

const fn rect_contains(rect: RECT, x: i32, y: i32) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_contains_checks_half_open_bounds() {
        let r = RECT {
            left: 0,
            top: 1032,
            right: 1920,
            bottom: 1080,
        };
        assert!(rect_contains(r, 0, 1032));
        assert!(rect_contains(r, 1919, 1079));
        assert!(!rect_contains(r, 1920, 1050));
        assert!(!rect_contains(r, 500, 1031));
        assert!(!rect_contains(r, 500, 1080));
    }
}
