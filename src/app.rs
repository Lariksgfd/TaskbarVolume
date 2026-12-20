use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::JoinHandle;
use std::time::Instant;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW,
    GetWindowLongPtrW, MSG, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SW_SHOWNORMAL, SetWindowLongPtrW, TranslateMessage, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::config::Config;
use crate::core::taskbar_item::ButtonHitCache;
use crate::core::volume::WheelAccumulator;
use crate::platform::audio::{AdjustOutcome, AudioController};
use crate::platform::hook::{self, MouseWheelHook, WheelEvent};
use crate::platform::monitors;
use crate::platform::osd::render::OsdContent;
use crate::platform::osd::{OsdShowRequest, OsdWindow};
use crate::platform::tray::{
    self, CMD_OPEN_CONFIG, CMD_RELOAD_CONFIG, CMD_TOGGLE_AUTOSTART, Tray,
};
use crate::platform::uia::{ComApartment, UiaInspector};
use crate::platform::{
    WM_APP_OSD_UPDATE, WM_APP_QUIT, WM_APP_TRAY, WM_APP_TRAY_CMD, autostart,
};

const CONTROLLER_CLASS: PCWSTR = w!("TaskbarVolumeController");
const CONTROLLER_TITLE: PCWSTR = w!("TaskbarVolumeController");

static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

struct AppState {
    config_path: PathBuf,
    config: Config,
    step_atomic: Arc<AtomicU8>,
    osd: OsdWindow,
    osd_rx: Receiver<OsdShowRequest>,
    tray: Option<Tray>,
}

impl AppState {
    fn handle_osd_update(&mut self) {
        let mut latest = None;
        while let Ok(req) = self.osd_rx.try_recv() {
            latest = Some(req);
        }
        if let Some(req) = latest {
            self.osd.show(req);
        }
    }

    fn handle_tray_cmd(&mut self, cmd: usize) {
        match cmd {
            CMD_OPEN_CONFIG => {
                if let Err(err) = Config::ensure_exists(&self.config_path) {
                    log::error!("не удалось создать конфиг: {err}");
                    return;
                }
                open_config_in_editor(&self.config_path);
            }
            CMD_RELOAD_CONFIG => {
                self.config = Config::load(&self.config_path);
                self.step_atomic.store(self.config.step, Ordering::Release);
                self.osd.reload_config(&self.config);
                log::info!("конфиг перезагружен (step={})", self.config.step);
            }
            CMD_TOGGLE_AUTOSTART => match autostart::toggle() {
                Ok(enabled) => {
                    self.config.autostart_synced = enabled;
                    let _ = self.config.save(&self.config_path);
                }
                Err(err) => {
                    log::error!("ошибка переключения автозапуска: {err}");
                }
            },
            _ => {}
        }
    }
}

pub fn run(config_path: PathBuf, show_tray: bool) -> i32 {
    let config = Config::load(&config_path);
    let step_atomic = Arc::new(AtomicU8::new(config.step));

    let instance = match unsafe { GetModuleHandleW(None) } {
        Ok(m) => HINSTANCE(m.0),
        Err(err) => {
            log::error!("GetModuleHandleW ошибка: {err}");
            return 1;
        }
    };

    let taskbar_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    TASKBAR_CREATED_MSG.store(taskbar_msg, Ordering::Release);

    let wc = WNDCLASSW {
        lpfnWndProc: Some(controller_proc),
        hInstance: instance,
        lpszClassName: CONTROLLER_CLASS,
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    let controller_hwnd = match unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CONTROLLER_CLASS,
            CONTROLLER_TITLE,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
    } {
        Ok(h) => h,
        Err(err) => {
            log::error!("не удалось создать окно-контроллер: {err}");
            return 1;
        }
    };

    let osd = match OsdWindow::create(&config) {
        Ok(w) => w,
        Err(err) => {
            log::error!("не удалось создать окно OSD: {err}");
            unsafe {
                let _ = DestroyWindow(controller_hwnd);
            }
            return 1;
        }
    };

    let tray = if show_tray {
        match Tray::new(controller_hwnd) {
            Ok(t) => Some(t),
            Err(err) => {
                log::warn!("не удалось создать иконку в трее: {err}");
                None
            }
        }
    } else {
        None
    };

    let (wheel_tx, wheel_rx) = mpsc::sync_channel::<WheelEvent>(64);
    let (osd_tx, osd_rx) = mpsc::sync_channel::<OsdShowRequest>(32);

    let worker = spawn_worker(
        controller_hwnd.0 as isize,
        wheel_rx,
        osd_tx,
        Arc::clone(&step_atomic),
    );

    let hook = match MouseWheelHook::install(wheel_tx) {
        Ok(h) => h,
        Err(err) => {
            log::error!("не удалось установить глобальный хук: {err}");
            drop(tray);
            drop(osd);
            let _ = worker.join();
            unsafe {
                let _ = DestroyWindow(controller_hwnd);
            }
            return 1;
        }
    };

    let state = Box::new(RefCell::new(AppState {
        config_path,
        config,
        step_atomic,
        osd,
        osd_rx,
        tray,
    }));

    unsafe {
        SetWindowLongPtrW(
            controller_hwnd,
            GWLP_USERDATA,
            (&*state as *const RefCell<AppState>).cast::<c_void>() as isize,
        );
    }

    log::info!("TaskbarVolume запущен");

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    drop(hook);
    let _ = worker.join();

    unsafe {
        SetWindowLongPtrW(controller_hwnd, GWLP_USERDATA, 0);
    }
    if let Ok(mut st) = state.try_borrow_mut() {
        st.osd.hide_now();
    }
    drop(state);
    unsafe {
        let _ = DestroyWindow(controller_hwnd);
    }

    log::info!("TaskbarVolume завершил работу");
    0
}

fn spawn_worker(
    controller_hwnd_raw: isize,
    wheel_rx: Receiver<WheelEvent>,
    osd_tx: SyncSender<OsdShowRequest>,
    step_atomic: Arc<AtomicU8>,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("taskbar-volume-worker".to_string())
        .spawn(move || {
            let _com = match ComApartment::init_mta() {
                Ok(c) => c,
                Err(err) => {
                    log::error!("рабочий поток: {err}");
                    return;
                }
            };

            let uia = match UiaInspector::new() {
                Ok(u) => u,
                Err(err) => {
                    log::error!("рабочий поток: {err}");
                    return;
                }
            };

            let mut cache = ButtonHitCache::new();
            let mut wheel_acc = WheelAccumulator::new();
            let mut audio = AudioController::new();
            let mut pending_event: Option<WheelEvent> = None;

            loop {
                let event = match pending_event.take() {
                    Some(ev) => ev,
                    None => match wheel_rx.recv() {
                        Ok(ev) => ev,
                        Err(_) => break,
                    },
                };

                let now = Instant::now();
                let button = if let Some(cached) = cache.lookup(event.x, event.y, now) {
                    hook::update_known_button_rect(cached.rect);
                    cached
                } else if let Some(found) = uia.button_at(event.x, event.y) {
                    cache.store(found.clone(), now);
                    hook::update_known_button_rect(found.rect);
                    found
                } else {
                    hook::clear_known_button_rect();
                    wheel_acc.reset();
                    continue;
                };

                // Батчинг: суммируем все события колеса, попавшие в ту же кнопку, за один проход
                let mut total_delta = event.delta;
                while let Ok(next) = wheel_rx.try_recv() {
                    if button.rect.contains(next.x, next.y) {
                        total_delta += next.delta;
                    } else {
                        pending_event = Some(next);
                        break;
                    }
                }

                let target_key = format!("{}|{}", button.automation_id, button.name);
                let steps = wheel_acc.push(total_delta, &target_key);
                if steps == 0 {
                    continue;
                }

                let step_percent = step_atomic.load(Ordering::Acquire);
                let outcome = audio.adjust_app_volume(&button, steps, step_percent);
                let content = match outcome {
                    AdjustOutcome::Volume(pct) => OsdContent::Volume(pct),
                    AdjustOutcome::NoAudio => OsdContent::NoSound,
                };

                let mon = monitors::monitor_at_point(
                    button.rect.center_x(),
                    button.rect.center_y(),
                );
                let _ = osd_tx.try_send(OsdShowRequest {
                    button_rect: button.rect,
                    monitor_rect: mon.monitor_rect,
                    dpi: mon.dpi,
                    content,
                });

                let hwnd = HWND(controller_hwnd_raw as *mut c_void);
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_APP_OSD_UPDATE, WPARAM(0), LPARAM(0));
                }
            }
        })
        .expect("не удалось запустить рабочий поток TaskbarVolume")
}

fn open_config_in_editor(path: &std::path::Path) {
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

unsafe extern "system" fn controller_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<AppState>;
    if raw.is_null() {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    let cell = unsafe { &*raw };

    let taskbar_msg = TASKBAR_CREATED_MSG.load(Ordering::Acquire);
    if taskbar_msg != 0 && message == taskbar_msg {
        if let Ok(st) = cell.try_borrow()
            && let Some(tray) = st.tray.as_ref()
        {
            tray.recreate();
        }
        return LRESULT(0);
    }

    match message {
        WM_APP_OSD_UPDATE => {
            if let Ok(mut st) = cell.try_borrow_mut() {
                st.handle_osd_update();
            }
            LRESULT(0)
        }
        WM_APP_TRAY => {
            tray::handle_callback(hwnd, lparam);
            LRESULT(0)
        }
        WM_APP_TRAY_CMD => {
            if let Ok(mut st) = cell.try_borrow_mut() {
                st.handle_tray_cmd(wparam.0);
            }
            LRESULT(0)
        }
        WM_APP_QUIT => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}
