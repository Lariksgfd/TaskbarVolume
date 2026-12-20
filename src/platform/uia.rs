use thiserror::Error;
use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTreeWalker,
    UIA_ButtonControlTypeId, UIA_ListItemControlTypeId, UIA_MenuItemControlTypeId,
};

use crate::core::taskbar_item::{
    ControlKind, TaskbarAppButton, UiaNodeCandidate, UiaRect, classify_node_chain,
};

const MAX_ANCESTOR_DEPTH: usize = 10;

#[derive(Debug, Error)]
pub enum UiaError {
    #[error("COM инициализация не удалась: {0}")]
    ComInit(windows::core::Error),
    #[error("не удалось создать CUIAutomation: {0}")]
    CreateAutomation(windows::core::Error),
}

pub struct ComApartment {
    initialized: bool,
}

impl ComApartment {
    pub fn init_mta() -> Result<Self, UiaError> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() {
            return Err(UiaError::ComInit(windows::core::Error::from(hr)));
        }
        Ok(Self { initialized: true })
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { CoUninitialize() };
        }
    }
}

pub struct UiaInspector {
    automation: IUIAutomation,
    walker: IUIAutomationTreeWalker,
}

impl UiaInspector {
    pub fn new() -> Result<Self, UiaError> {
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
                .map_err(UiaError::CreateAutomation)?;
        let walker = unsafe { automation.RawViewWalker() }.map_err(UiaError::CreateAutomation)?;
        Ok(Self { automation, walker })
    }

    pub fn button_at(&self, x: i32, y: i32) -> Option<TaskbarAppButton> {
        let element = match unsafe { self.automation.ElementFromPoint(POINT { x, y }) } {
            Ok(el) => el,
            Err(err) => {
                log::debug!("UIA ElementFromPoint({x}, {y}) ошибка: {err}");
                return None;
            }
        };

        let mut chain = Vec::with_capacity(MAX_ANCESTOR_DEPTH);
        let mut current: Option<IUIAutomationElement> = Some(element);

        for _ in 0..MAX_ANCESTOR_DEPTH {
            let Some(el) = current.take() else {
                break;
            };
            if let Some(candidate) = read_candidate(&el) {
                chain.push(candidate);
            }
            current = unsafe { self.walker.GetParentElement(&el) }.ok();
        }

        classify_node_chain(&chain)
    }
}

fn read_candidate(el: &IUIAutomationElement) -> Option<UiaNodeCandidate> {
    let automation_id = unsafe { el.CurrentAutomationId() }
        .map(|s| s.to_string())
        .unwrap_or_default();
    let name = unsafe { el.CurrentName() }
        .map(|s| s.to_string())
        .unwrap_or_default();
    let class_name = unsafe { el.CurrentClassName() }
        .map(|s| s.to_string())
        .unwrap_or_default();
    let control_type = unsafe { el.CurrentControlType() }.ok();
    let control_kind = match control_type {
        Some(id) if id == UIA_ButtonControlTypeId => ControlKind::Button,
        Some(id) if id == UIA_MenuItemControlTypeId => ControlKind::MenuItem,
        Some(id) if id == UIA_ListItemControlTypeId => ControlKind::ListItem,
        _ => ControlKind::Other,
    };

    let rect = match unsafe { el.CurrentBoundingRectangle() } {
        Ok(r) => UiaRect::new(r.left, r.top, r.right, r.bottom),
        Err(_) => return None,
    };

    Some(UiaNodeCandidate {
        automation_id,
        name,
        class_name,
        control_kind,
        rect,
    })
}
