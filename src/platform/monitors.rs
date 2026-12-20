use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI};

use crate::core::layout::MonitorRect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorDetails {
    pub monitor_rect: MonitorRect,
    pub dpi: u32,
}

pub fn monitor_at_point(x: i32, y: i32) -> MonitorDetails {
    let hmon = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    if !hmon.0.is_null()
        && let Some(details) = read_monitor_details(hmon)
    {
        return details;
    }

    let dpi = system_dpi();
    MonitorDetails {
        monitor_rect: MonitorRect::new(0, 0, 1920, 1080),
        dpi,
    }
}

fn read_monitor_details(hmonitor: HMONITOR) -> Option<MonitorDetails> {
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(hmonitor, &mut mi) }.0 == 0 {
        return None;
    }

    Some(MonitorDetails {
        monitor_rect: MonitorRect::new(
            mi.rcMonitor.left,
            mi.rcMonitor.top,
            mi.rcMonitor.right,
            mi.rcMonitor.bottom,
        ),
        dpi: monitor_dpi(hmonitor),
    })
}

fn monitor_dpi(hmonitor: HMONITOR) -> u32 {
    let mut dpi_x = 0u32;
    let mut dpi_y = 0u32;
    if unsafe { GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }.is_ok()
        && dpi_x > 0
    {
        return dpi_x;
    }
    system_dpi()
}

fn system_dpi() -> u32 {
    let sys = unsafe { GetDpiForSystem() };
    if sys > 0 { sys } else { 96 }
}
