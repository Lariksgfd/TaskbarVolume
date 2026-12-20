pub mod audio;
pub mod autostart;
pub mod hook;
pub mod monitors;
pub mod osd;
pub mod single_instance;
pub mod tray;
pub mod uia;

use ::windows::Win32::UI::WindowsAndMessaging::WM_APP;

pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const WM_APP_TRAY_CMD: u32 = WM_APP + 2;
pub const WM_APP_QUIT: u32 = WM_APP + 3;
pub const WM_APP_OSD_UPDATE: u32 = WM_APP + 4;
