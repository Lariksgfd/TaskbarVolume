//! Графитовая тёмная/светлая тема для мини-панельки OSD.

use windows::Win32::Foundation::{COLORREF, ERROR_SUCCESS};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::{PCWSTR, w};

use crate::config::ThemeMode;

const DEFAULT_ACCENT_DARK: COLORREF = COLORREF(0x00DF_D8D8); // #D8D8DF
const DEFAULT_ACCENT_LIGHT: COLORREF = COLORREF(0x0042_3A3A); // #3A3A42

/// Цвета OSD в формате GDI `COLORREF` (`0x00BBGGRR`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub light: bool,
    pub bg: COLORREF,
    pub frame: COLORREF,
    pub text: COLORREF,
    pub muted_text: COLORREF,
    pub track: COLORREF,
    pub accent: COLORREF,
}

impl Theme {
    /// Читает тему из реестра (при `ThemeMode::Auto`) и применяет опциональный акцент `#RRGGBB`.
    pub fn load(mode: ThemeMode, accent_override: &str) -> Self {
        let light = match mode {
            ThemeMode::Auto => {
                read_dword(
                    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                    w!("AppsUseLightTheme"),
                )
                .unwrap_or(0)
                    != 0
            }
            ThemeMode::Light => true,
            ThemeMode::Dark => false,
        };

        let default_accent = if light {
            DEFAULT_ACCENT_LIGHT
        } else {
            DEFAULT_ACCENT_DARK
        };
        let accent = parse_hex_color(accent_override).unwrap_or(default_accent);

        Self::from_parts(light, accent)
    }

    pub fn from_parts(light: bool, accent: COLORREF) -> Self {
        if light {
            Self {
                light,
                bg: COLORREF(0x00F7_F5F5),         // #F5F5F7
                frame: COLORREF(0x00DA_D4D4),      // #D4D4DA
                text: COLORREF(0x001C_1A1A),       // #1A1A1C
                muted_text: COLORREF(0x0076_6E6E), // #6E6E76
                track: COLORREF(0x00E6_E0E0),      // #E0E0E6
                accent,
            }
        } else {
            Self {
                light,
                bg: COLORREF(0x001E_1E1E),         // #1E1E1E
                frame: COLORREF(0x0038_3434),      // #343438
                text: COLORREF(0x00F5_F2F2),       // #F2F2F5
                muted_text: COLORREF(0x00A2_9A9A), // #9A9AA2
                track: COLORREF(0x0034_2E2E),      // #2E2E34
                accent,
            }
        }
    }

    pub fn track_argb(self) -> u32 {
        colorref_to_argb(self.track, 0xFF)
    }

    pub fn accent_argb(self) -> u32 {
        colorref_to_argb(self.accent, 0xFF)
    }
}

pub const fn colorref_to_argb(color: COLORREF, alpha: u8) -> u32 {
    let value = color.0;
    let r = value & 0xFF;
    let g = (value >> 8) & 0xFF;
    let b = (value >> 16) & 0xFF;
    ((alpha as u32) << 24) | (r << 16) | (g << 8) | b
}

/// Разбирает `#RRGGBB` в `COLORREF` (`0x00BBGGRR`).
pub fn parse_hex_color(text: &str) -> Option<COLORREF> {
    let hex = text.trim().strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    let r = (value >> 16) & 0xFF;
    let g = (value >> 8) & 0xFF;
    let b = value & 0xFF;
    Some(COLORREF(r | (g << 8) | (b << 16)))
}

fn read_dword(subkey: PCWSTR, value: PCWSTR) -> Option<u32> {
    let mut data = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey,
            value,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut data as *mut u32).cast()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then_some(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_color_and_rejects_invalid() {
        assert_eq!(parse_hex_color("#00A0FF"), Some(COLORREF(0x00FF_A000)));
        assert_eq!(parse_hex_color(" #FFFFFF "), Some(COLORREF(0x00FF_FFFF)));
        assert_eq!(parse_hex_color(""), None);
        assert_eq!(parse_hex_color("00A0FF"), None);
        assert_eq!(parse_hex_color("#12345"), None);
        assert_eq!(parse_hex_color("#GGGGGG"), None);
    }

    #[test]
    fn converts_colorref_to_argb() {
        assert_eq!(colorref_to_argb(COLORREF(0x00D4_7800), 0xFF), 0xFF00_78D4);
    }

    #[test]
    fn dark_and_light_graphite_palettes_match_spec() {
        let dark = Theme::load(ThemeMode::Dark, "");
        assert!(!dark.light);
        assert_eq!(dark.bg, COLORREF(0x001E_1E1E));
        assert_eq!(dark.accent, DEFAULT_ACCENT_DARK);

        let light = Theme::load(ThemeMode::Light, "");
        assert!(light.light);
        assert_eq!(light.bg, COLORREF(0x00F7_F5F5));
        assert_eq!(light.accent, DEFAULT_ACCENT_LIGHT);
    }

    #[test]
    fn accent_override_replaces_default_graphite_fill() {
        let custom = Theme::load(ThemeMode::Dark, "#60A5FA");
        assert_eq!(custom.accent, COLORREF(0x00FA_A560));
        assert_eq!(custom.accent_argb(), 0xFF60_A5FA);
    }
}
