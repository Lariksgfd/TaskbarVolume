use std::time::{Duration, Instant};

pub const HIT_CACHE_TTL: Duration = Duration::from_millis(500);
const MAX_BUTTON_WIDTH: i32 = 600;
const MAX_BUTTON_HEIGHT: i32 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    Button,
    MenuItem,
    ListItem,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiaRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl UiaRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn width(self) -> i32 {
        self.right - self.left
    }

    pub const fn height(self) -> i32 {
        self.bottom - self.top
    }

    pub const fn center_x(self) -> i32 {
        self.left + self.width() / 2
    }

    pub const fn center_y(self) -> i32 {
        self.top + self.height() / 2
    }

    pub const fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiaNodeCandidate {
    pub automation_id: String,
    pub name: String,
    pub class_name: String,
    pub control_kind: ControlKind,
    pub rect: UiaRect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskbarAppButton {
    pub automation_id: String,
    pub name: String,
    pub class_name: String,
    pub rect: UiaRect,
}

/// Анализирует цепочку UIA-узлов от листа под курсором вверх к предкам (до ~8–10 уровней)
/// и возвращает кнопку приложения на панели задач, исключая системные элементы и пустое место.
pub fn classify_node_chain(chain: &[UiaNodeCandidate]) -> Option<TaskbarAppButton> {
    for (idx, node) in chain.iter().enumerate() {
        if is_hard_excluded_node(node) {
            return None;
        }
        if is_container_only(node) {
            continue;
        }
        if !has_valid_button_bounds(node.rect) {
            continue;
        }

        let class_lower = node.class_name.to_ascii_lowercase();
        let id_lower = node.automation_id.to_ascii_lowercase();

        let is_win11_task_button = class_lower.contains("tasklistbutton");
        let is_appid_button = id_lower.starts_with("appid:");
        let is_classic_task_button =
            matches!(
                node.control_kind,
                ControlKind::Button | ControlKind::MenuItem | ControlKind::ListItem
            ) && has_tasklist_ancestor(&chain[idx + 1..])
                && (!node.name.trim().is_empty() || !node.automation_id.trim().is_empty());

        if is_win11_task_button || is_appid_button || is_classic_task_button {
            return Some(TaskbarAppButton {
                automation_id: node.automation_id.clone(),
                name: node.name.clone(),
                class_name: node.class_name.clone(),
                rect: node.rect,
            });
        }
    }

    None
}

fn has_tasklist_ancestor(ancestors: &[UiaNodeCandidate]) -> bool {
    ancestors.iter().take(3).any(|anc| {
        let class_lower = anc.class_name.to_ascii_lowercase();
        class_lower.contains("mstasklistwclass") || class_lower.contains("tasklist")
    })
}

fn has_valid_button_bounds(rect: UiaRect) -> bool {
    let w = rect.width();
    let h = rect.height();
    w > 0 && h > 0 && w <= MAX_BUTTON_WIDTH && h <= MAX_BUTTON_HEIGHT
}

fn is_container_only(node: &UiaNodeCandidate) -> bool {
    let class_lower = node.class_name.to_ascii_lowercase();
    matches!(
        class_lower.as_str(),
        "shell_traywnd"
            | "shell_secondarytraywnd"
            | "mstasklistwclass"
            | "mstaskswarmwclass"
            | "rebarwindow32"
            | "desktopwindowxamlsource"
    ) || class_lower.contains("taskbarframe")
        || class_lower.contains("tasklistautomationpeer")
}

fn is_hard_excluded_node(node: &UiaNodeCandidate) -> bool {
    let id_lower = node.automation_id.to_ascii_lowercase();
    let class_lower = node.class_name.to_ascii_lowercase();

    // Кнопки приложений Win11 всегда имеют Appid: или TaskListButton,
    // но системные элементы не должны проскакивать.
    const EXCLUDED_IDS: &[&str] = &[
        "startbutton",
        "searchbutton",
        "taskviewbutton",
        "widgetsbutton",
        "chatbutton",
        "copilotbutton",
        "systemtrayicon",
        "showdesktopbutton",
        "overflowbutton",
        "actioncenter",
        "notificationcenter",
        "clockbutton",
        "inputindicator",
        "volumebutton",
        "networkbutton",
        "batterybutton",
        "systemtray",
    ];

    const CONTAINS_EXCLUDED_IDS: &[&str] = &[
        "overflowbutton",
        "taskbaroverflow",
        "tasklistoverflow",
        "showdesktop",
        "startbutton",
        "searchbutton",
        "taskviewbutton",
        "widgetsbutton",
        "copilotbutton",
        "systemtrayicon",
        "clockbutton",
        "actioncenter",
        "notificationcenter",
        "inputindicator",
        "volumebutton",
        "networkbutton",
        "batterybutton",
    ];

    if EXCLUDED_IDS
        .iter()
        .any(|pat| id_lower == *pat || id_lower.starts_with(pat))
        || CONTAINS_EXCLUDED_IDS
            .iter()
            .any(|pat| id_lower.contains(pat))
    {
        return true;
    }

    const EXCLUDED_CLASSES: &[&str] = &[
        "systemtray",
        "traynotifywnd",
        "notifyicon",
        "trayclockwclass",
        "clockbutton",
        "startbutton",
        "searchbox",
        "experiencetogglebutton",
        "showdesktop",
        "overflowbutton",
        "inputindicator",
        "notificationcenter",
        "tooltip",
    ];

    EXCLUDED_CLASSES
        .iter()
        .any(|pat| class_lower.contains(pat))
}

#[derive(Debug, Default)]
pub struct ButtonHitCache {
    entry: Option<(TaskbarAppButton, Instant)>,
}

impl ButtonHitCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lookup(&self, x: i32, y: i32, now: Instant) -> Option<TaskbarAppButton> {
        let (btn, cached_at) = self.entry.as_ref()?;
        if now.saturating_duration_since(*cached_at) <= HIT_CACHE_TTL && btn.rect.contains(x, y) {
            Some(btn.clone())
        } else {
            None
        }
    }

    pub fn store(&mut self, button: TaskbarAppButton, now: Instant) {
        self.entry = Some((button, now));
    }

    pub fn clear(&mut self) {
        self.entry = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, name: &str, class: &str, kind: ControlKind, rect: UiaRect) -> UiaNodeCandidate {
        UiaNodeCandidate {
            automation_id: id.to_string(),
            name: name.to_string(),
            class_name: class.to_string(),
            control_kind: kind,
            rect,
        }
    }

    #[test]
    fn recognizes_win11_task_list_button_from_child_element() {
        let chain = vec![
            node(
                "",
                "",
                "Image",
                ControlKind::Other,
                UiaRect::new(504, 1036, 528, 1060),
            ),
            node(
                "Appid: Chrome",
                "Google Chrome - 2 окна в работе",
                "Taskbar.TaskListButtonAutomationPeer",
                ControlKind::Button,
                UiaRect::new(496, 1032, 540, 1080),
            ),
            node(
                "",
                "",
                "Taskbar.TaskbarFrameAutomationPeer",
                ControlKind::Other,
                UiaRect::new(0, 1032, 1920, 1080),
            ),
        ];

        let btn = classify_node_chain(&chain).unwrap();
        assert_eq!(btn.automation_id, "Appid: Chrome");
        assert_eq!(btn.name, "Google Chrome - 2 окна в работе");
        assert_eq!(btn.rect, UiaRect::new(496, 1032, 540, 1080));
    }

    #[test]
    fn recognizes_win11_labeled_button_and_classic_mstasklist() {
        let labeled = vec![node(
            "Appid: Discord",
            "Discord",
            "Taskbar.TaskListLabeledButtonAutomationPeer",
            ControlKind::Button,
            UiaRect::new(600, 1032, 740, 1080),
        )];
        assert_eq!(
            classify_node_chain(&labeled).unwrap().automation_id,
            "Appid: Discord"
        );

        let classic = vec![
            node(
                "",
                "Mozilla Firefox",
                "Button",
                ControlKind::Button,
                UiaRect::new(300, 1040, 348, 1080),
            ),
            node(
                "",
                "Running applications",
                "MSTaskListWClass",
                ControlKind::Other,
                UiaRect::new(100, 1040, 1600, 1080),
            ),
        ];
        assert_eq!(classify_node_chain(&classic).unwrap().name, "Mozilla Firefox");
    }

    #[test]
    fn excludes_start_search_widgets_tray_clock_and_empty_space() {
        let start = vec![node(
            "StartButton",
            "Пуск",
            "Taskbar.ExperienceToggleButtonAutomationPeer",
            ControlKind::Button,
            UiaRect::new(400, 1032, 444, 1080),
        )];
        assert!(classify_node_chain(&start).is_none());

        let tray = vec![
            node(
                "",
                "Динамики: 50%",
                "SystemTray.NormalChevronAutomationPeer",
                ControlKind::Button,
                UiaRect::new(1780, 1032, 1810, 1080),
            ),
            node(
                "SystemTrayIcon",
                "",
                "SystemTray.SystemTrayFrame",
                ControlKind::Other,
                UiaRect::new(1700, 1032, 1920, 1080),
            ),
        ];
        assert!(classify_node_chain(&tray).is_none());

        let overflow = vec![node(
            "Taskbar.OverflowButton",
            "Показать скрытые значки",
            "Taskbar.TaskListButtonAutomationPeer",
            ControlKind::Button,
            UiaRect::new(1600, 1032, 1640, 1080),
        )];
        assert!(classify_node_chain(&overflow).is_none());

        let overflow_list = vec![node(
            "TaskListOverflowButton",
            "Переполнение",
            "Button",
            ControlKind::Button,
            UiaRect::new(1600, 1032, 1640, 1080),
        )];
        assert!(classify_node_chain(&overflow_list).is_none());

        let empty_space = vec![
            node(
                "",
                "",
                "Taskbar.TaskbarFrameAutomationPeer",
                ControlKind::Other,
                UiaRect::new(0, 1032, 1920, 1080),
            ),
            node(
                "",
                "",
                "Shell_TrayWnd",
                ControlKind::Other,
                UiaRect::new(0, 1032, 1920, 1080),
            ),
        ];
        assert!(classify_node_chain(&empty_space).is_none());
    }

    #[test]
    fn hit_cache_respects_bounds_and_ttl() {
        let mut cache = ButtonHitCache::new();
        let now = Instant::now();
        let button = TaskbarAppButton {
            automation_id: "Appid: Chrome".to_string(),
            name: "Google Chrome".to_string(),
            class_name: "Taskbar.TaskListButtonAutomationPeer".to_string(),
            rect: UiaRect::new(100, 1032, 144, 1080),
        };
        cache.store(button.clone(), now);

        assert_eq!(cache.lookup(120, 1050, now + Duration::from_millis(100)), Some(button));
        assert!(cache.lookup(150, 1050, now + Duration::from_millis(100)).is_none());
        assert!(cache.lookup(120, 1050, now + Duration::from_millis(600)).is_none());
    }
}
