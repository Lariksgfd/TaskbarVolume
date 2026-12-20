use crate::core::taskbar_item::UiaRect;

const BASE_WIDTH_VOLUME: f64 = 158.0;
const BASE_WIDTH_NO_SOUND: f64 = 112.0;
const BASE_HEIGHT: f64 = 34.0;
const BASE_PADDING_X: f64 = 12.0;
const BASE_PADDING_Y: f64 = 9.0;
const BASE_BAR_HEIGHT: f64 = 8.0;
const BASE_BAR_RADIUS: f64 = 4.0;
const BASE_GAP_X: f64 = 10.0;
const BASE_TEXT_WIDTH: f64 = 36.0;
const BASE_FONT_HEIGHT: f64 = 14.0;
const BASE_GAP_Y: f64 = 8.0;
const BASE_SCREEN_MARGIN: f64 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl MonitorRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OsdPlacement {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OsdMetrics {
    pub width_volume: i32,
    pub width_no_sound: i32,
    pub height: i32,
    pub padding_x: i32,
    pub padding_y: i32,
    pub bar_height: i32,
    pub bar_radius: i32,
    pub gap_x: i32,
    pub text_width: i32,
    pub font_height: i32,
    pub gap_y: i32,
    pub screen_margin: i32,
}

impl OsdMetrics {
    pub fn for_dpi(dpi: u32) -> Self {
        let scale = (f64::from(dpi.max(48)) / 96.0).clamp(0.5, 4.0);
        Self {
            width_volume: (BASE_WIDTH_VOLUME * scale).round() as i32,
            width_no_sound: (BASE_WIDTH_NO_SOUND * scale).round() as i32,
            height: (BASE_HEIGHT * scale).round() as i32,
            padding_x: (BASE_PADDING_X * scale).round() as i32,
            padding_y: (BASE_PADDING_Y * scale).round() as i32,
            bar_height: (BASE_BAR_HEIGHT * scale).round().max(4.0) as i32,
            bar_radius: (BASE_BAR_RADIUS * scale).round().max(2.0) as i32,
            gap_x: (BASE_GAP_X * scale).round() as i32,
            text_width: (BASE_TEXT_WIDTH * scale).round() as i32,
            font_height: -((BASE_FONT_HEIGHT * scale).round() as i32),
            gap_y: (BASE_GAP_Y * scale).round() as i32,
            screen_margin: (BASE_SCREEN_MARGIN * scale).round() as i32,
        }
    }
}

/// Вычисляет позицию OSD над кнопкой панели задач (или над окном превью `TaskListThumbnailWnd`):
/// центрируется по X относительно `button` и зажимается внутри `monitor` (`rcMonitor`).
/// Если панель задач сверху экрана (или сверху не хватает места) — размещает под `max(button.bottom, preview.bottom)`.
pub fn compute_osd_placement(
    button: UiaRect,
    preview_rect: Option<UiaRect>,
    monitor: MonitorRect,
    osd_width: i32,
    osd_height: i32,
    metrics: &OsdMetrics,
) -> OsdPlacement {
    let margin = metrics.screen_margin;
    let gap = metrics.gap_y;

    let min_x = monitor.left + margin;
    let max_x = (monitor.right - margin - osd_width).max(min_x);
    let desired_x = button.center_x() - osd_width / 2;
    let x = desired_x.clamp(min_x, max_x);

    let min_y = monitor.top + margin;
    let max_y = (monitor.bottom - margin - osd_height).max(min_y);

    let monitor_mid_y = monitor.top + (monitor.bottom - monitor.top) / 2;
    let is_bottom_taskbar = button.top >= monitor_mid_y;

    let y = if is_bottom_taskbar {
        let anchor_top = preview_rect.map_or(button.top, |p| button.top.min(p.top));
        (anchor_top - gap - osd_height).clamp(min_y, max_y)
    } else {
        let y_above = button.top - gap - osd_height;
        if preview_rect.is_some() || y_above < min_y {
            let anchor_bottom = preview_rect.map_or(button.bottom, |p| button.bottom.max(p.bottom));
            (anchor_bottom + gap).clamp(min_y, max_y)
        } else {
            y_above.min(max_y)
        }
    };

    OsdPlacement {
        x,
        y,
        width: osd_width,
        height: osd_height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_above_bottom_taskbar_button_without_preview() {
        let m = OsdMetrics::for_dpi(96);
        let button = UiaRect::new(500, 1032, 548, 1080); // center_x = 524
        let mon = MonitorRect::new(0, 0, 1920, 1080);
        let pos = compute_osd_placement(button, None, mon, m.width_volume, m.height, &m);

        assert_eq!(pos.width, m.width_volume);
        assert_eq!(pos.height, m.height);
        assert_eq!(pos.x, 524 - m.width_volume / 2);
        assert_eq!(pos.y, 1032 - m.gap_y - m.height);
    }

    #[test]
    fn places_above_tasklist_thumbnail_preview_on_bottom_taskbar() {
        let m = OsdMetrics::for_dpi(96);
        let button = UiaRect::new(500, 1032, 548, 1080);
        let preview = UiaRect::new(420, 860, 628, 1024);
        let mon = MonitorRect::new(0, 0, 1920, 1080);

        let pos = compute_osd_placement(button, Some(preview), mon, m.width_volume, m.height, &m);
        assert_eq!(pos.x, 524 - m.width_volume / 2);
        assert_eq!(pos.y, 860 - m.gap_y - m.height);
    }

    #[test]
    fn places_below_tasklist_thumbnail_preview_on_top_taskbar() {
        let m = OsdMetrics::for_dpi(96);
        let button = UiaRect::new(600, 0, 648, 48);
        let preview = UiaRect::new(520, 56, 728, 220);
        let mon = MonitorRect::new(0, 0, 1920, 1080);

        let pos = compute_osd_placement(button, Some(preview), mon, m.width_volume, m.height, &m);
        assert_eq!(pos.y, 220 + m.gap_y);
    }

    #[test]
    fn clamps_to_left_and_right_monitor_edges() {
        let m = OsdMetrics::for_dpi(96);
        let mon = MonitorRect::new(0, 0, 1920, 1080);

        let left_btn = UiaRect::new(4, 1032, 44, 1080);
        let pos_left = compute_osd_placement(left_btn, None, mon, m.width_volume, m.height, &m);
        assert_eq!(pos_left.x, m.screen_margin);

        let right_btn = UiaRect::new(1870, 1032, 1916, 1080);
        let pos_right = compute_osd_placement(right_btn, None, mon, m.width_volume, m.height, &m);
        assert_eq!(pos_right.x, 1920 - m.screen_margin - m.width_volume);
    }

    #[test]
    fn handles_multi_monitor_negative_and_secondary_coordinates() {
        let m = OsdMetrics::for_dpi(144);
        let left_mon = MonitorRect::new(-1920, 0, 0, 1080);
        let btn_left = UiaRect::new(-1910, 1020, -1860, 1080);
        let pos_left = compute_osd_placement(btn_left, None, left_mon, m.width_volume, m.height, &m);
        assert_eq!(pos_left.x, -1920 + m.screen_margin);
        assert_eq!(pos_left.y, 1020 - m.gap_y - m.height);

        let right_mon = MonitorRect::new(1920, 0, 4480, 1440);
        let btn_right = UiaRect::new(4430, 1380, 4470, 1440);
        let pos_right = compute_osd_placement(btn_right, None, right_mon, m.width_volume, m.height, &m);
        assert_eq!(pos_right.x, 4480 - m.screen_margin - m.width_volume);
    }

    #[test]
    fn flips_below_when_taskbar_is_on_top_edge() {
        let m = OsdMetrics::for_dpi(96);
        let mon = MonitorRect::new(0, 0, 1920, 1080);
        let top_btn = UiaRect::new(600, 0, 648, 48);
        let pos = compute_osd_placement(top_btn, None, mon, m.width_volume, m.height, &m);
        assert_eq!(pos.y, 48 + m.gap_y);
    }

    #[test]
    fn scales_metrics_with_dpi() {
        let d96 = OsdMetrics::for_dpi(96);
        let d192 = OsdMetrics::for_dpi(192);
        assert_eq!(d192.width_volume, d96.width_volume * 2);
        assert_eq!(d192.height, d96.height * 2);
    }
}
