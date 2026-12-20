use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, S_OK};
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, AudioSessionStateExpired, IAudioSessionControl2,
    IAudioSessionEnumerator, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, eCommunications, eMultimedia, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::{BOOL, Interface, PWSTR};

use crate::core::matcher::{SessionDescriptor, TaskbarButtonQuery, match_sessions};
use crate::core::taskbar_item::TaskbarAppButton;
use crate::core::volume;

const AUDIO_CACHE_TTL: Duration = Duration::from_millis(2000);
const NO_AUDIO_CACHE_TTL: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdjustOutcome {
    Volume(u8),
    NoAudio,
}

#[derive(Clone)]
struct CachedSession {
    pid: u32,
    volume: ISimpleAudioVolume,
    is_active: bool,
}

enum CachedOutcome {
    Sessions(Vec<CachedSession>),
    NoAudio,
}

struct CachedTarget {
    target_key: String,
    cached_at: Instant,
    outcome: CachedOutcome,
}

struct LiveSession {
    descriptor: SessionDescriptor,
    volume: ISimpleAudioVolume,
    is_active: bool,
}

/// Контроллер WASAPI с кэшем аудиосессий активной кнопки и ленивым `EnumWindows`.
#[derive(Default)]
pub struct AudioController {
    cache: Option<CachedTarget>,
}

impl AudioController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn adjust_app_volume(
        &mut self,
        button: &TaskbarAppButton,
        steps: i32,
        step_percent: u8,
    ) -> AdjustOutcome {
        if steps == 0 {
            return AdjustOutcome::NoAudio;
        }

        let now = Instant::now();
        let target_key = format!("{}|{}", button.automation_id, button.name);

        if let Some(entry) = self.cache.as_ref()
            && entry.target_key == target_key
        {
            let elapsed = now.saturating_duration_since(entry.cached_at);
            match &entry.outcome {
                CachedOutcome::NoAudio if elapsed <= NO_AUDIO_CACHE_TTL => {
                    return AdjustOutcome::NoAudio;
                }
                CachedOutcome::Sessions(cached_sessions) if elapsed <= AUDIO_CACHE_TTL => {
                    if let Some(percent) = apply_to_sessions(cached_sessions, steps, step_percent)
                    {
                        return AdjustOutcome::Volume(percent);
                    }
                    // Все закэшированные сессии умерли — сбрасываем кэш и пересканируем
                }
                _ => {}
            }
        }

        self.cache = None;

        let (mut sessions, mut exe_cache) = collect_sessions();
        if sessions.is_empty() {
            self.store_no_audio(target_key, now);
            return AdjustOutcome::NoAudio;
        }

        let query = TaskbarButtonQuery {
            automation_id: button.automation_id.clone(),
            name: button.name.clone(),
        };

        // 1-й проход: без EnumWindows (хватает для большинства приложений по exe/Appid/DisplayName)
        let descriptors: Vec<SessionDescriptor> =
            sessions.iter().map(|s| s.descriptor.clone()).collect();
        let mut matched_ids = match_sessions(&query, &descriptors);

        // 2-й проход: ленивый EnumWindows только если первый проход не дал совпадений
        if matched_ids.is_empty() {
            enrich_with_window_titles(&mut sessions, &mut exe_cache);
            let enriched: Vec<SessionDescriptor> =
                sessions.iter().map(|s| s.descriptor.clone()).collect();
            matched_ids = match_sessions(&query, &enriched);
        }

        if matched_ids.is_empty() {
            log::debug!(
                "нет аудиосессий для кнопки id='{}' name='{}'",
                button.automation_id,
                button.name
            );
            self.store_no_audio(target_key, now);
            return AdjustOutcome::NoAudio;
        }

        let matched: Vec<CachedSession> = matched_ids
            .iter()
            .filter_map(|&id| {
                sessions.get(id).map(|s| CachedSession {
                    pid: s.descriptor.pid,
                    volume: s.volume.clone(),
                    is_active: s.is_active,
                })
            })
            .collect();

        if let Some(percent) = apply_to_sessions(&matched, steps, step_percent) {
            self.cache = Some(CachedTarget {
                target_key,
                cached_at: now,
                outcome: CachedOutcome::Sessions(matched),
            });
            AdjustOutcome::Volume(percent)
        } else {
            self.store_no_audio(target_key, now);
            AdjustOutcome::NoAudio
        }
    }

    fn store_no_audio(&mut self, target_key: String, now: Instant) {
        self.cache = Some(CachedTarget {
            target_key,
            cached_at: now,
            outcome: CachedOutcome::NoAudio,
        });
    }
}

fn apply_to_sessions(sessions: &[CachedSession], steps: i32, step_percent: u8) -> Option<u8> {
    if sessions.is_empty() {
        return None;
    }

    // Берём базовый уровень с активной сессии (или с самой громкой среди совпавших)
    let mut base_scalar = 0.0_f32;
    let mut base_muted = false;
    let mut found_active = false;
    let mut max_scalar = -1.0_f32;
    let mut any_readable = false;

    for sess in sessions {
        let Ok(cur) = (unsafe { sess.volume.GetMasterVolume() }) else {
            log::debug!("GetMasterVolume ошибка для pid={}: пропуск сессии", sess.pid);
            continue;
        };
        let muted = unsafe { sess.volume.GetMute() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        any_readable = true;
        if sess.is_active && !found_active {
            base_scalar = cur;
            base_muted = muted;
            found_active = true;
        } else if !found_active && cur > max_scalar {
            max_scalar = cur;
            base_scalar = cur;
            base_muted = muted;
        }
    }

    if !any_readable {
        return None;
    }

    let change = volume::adjust_volume(base_scalar, base_muted, steps, step_percent);
    let mut any_applied = false;

    for sess in sessions {
        let Ok(cur) = (unsafe { sess.volume.GetMasterVolume() }) else {
            continue;
        };
        let was_muted = unsafe { sess.volume.GetMute() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let cur_pct = (cur.clamp(0.0, 1.0) * 100.0).round() as i32;

        if was_muted
            && (change.unmute || (cur_pct == 0 && change.percent > 0))
            && let Err(err) = unsafe { sess.volume.SetMute(false, std::ptr::null()) }
        {
            log::debug!("SetMute(false) ошибка для pid={}: {err}", sess.pid);
        }

        if let Err(err) = unsafe { sess.volume.SetMasterVolume(change.scalar, std::ptr::null()) } {
            log::warn!("SetMasterVolume ошибка для pid={}: {err}", sess.pid);
        } else {
            any_applied = true;
        }
    }

    any_applied.then_some(change.percent)
}

fn collect_sessions() -> (Vec<LiveSession>, HashMap<u32, String>) {
    let mut exe_cache: HashMap<u32, String> = HashMap::new();
    let enumerator: IMMDeviceEnumerator =
        match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
            Ok(e) => e,
            Err(err) => {
                log::warn!("CoCreateInstance(MMDeviceEnumerator) ошибка: {err}");
                return (Vec::new(), exe_cache);
            }
        };

    let mut devices: Vec<IMMDevice> = Vec::new();
    let mut seen_device_ids: HashSet<String> = HashSet::new();

    for role in [eMultimedia, eCommunications] {
        let Ok(device) = (unsafe { enumerator.GetDefaultAudioEndpoint(eRender, role) }) else {
            continue;
        };
        let dev_id = read_device_id(&device);
        if !dev_id.is_empty() && !seen_device_ids.insert(dev_id) {
            continue;
        }
        devices.push(device);
    }

    if devices.is_empty() {
        log::debug!("нет доступных устройств вывода (eMultimedia/eCommunications)");
        return (Vec::new(), exe_cache);
    }

    let mut sessions = Vec::new();
    for device in &devices {
        collect_device_sessions(device, &mut exe_cache, &mut sessions);
    }

    (sessions, exe_cache)
}

fn enrich_with_window_titles(
    sessions: &mut [LiveSession],
    exe_cache: &mut HashMap<u32, String>,
) {
    let target_pids: HashSet<u32> = sessions.iter().map(|s| s.descriptor.pid).collect();
    let target_exes: HashSet<String> = sessions
        .iter()
        .filter(|s| !s.descriptor.exe_path.is_empty())
        .map(|s| s.descriptor.exe_path.to_lowercase())
        .collect();

    let (titles_by_pid, titles_by_exe) =
        collect_visible_window_titles(&target_pids, &target_exes, exe_cache);

    for sess in sessions {
        let mut window_titles = titles_by_pid
            .get(&sess.descriptor.pid)
            .cloned()
            .unwrap_or_default();
        if !sess.descriptor.exe_path.is_empty()
            && let Some(shared) = titles_by_exe.get(&sess.descriptor.exe_path.to_lowercase())
        {
            for title in shared {
                if !window_titles.iter().any(|existing| existing == title) {
                    window_titles.push(title.clone());
                }
            }
        }
        sess.descriptor.window_titles = window_titles;
    }
}

fn collect_device_sessions(
    device: &IMMDevice,
    exe_cache: &mut HashMap<u32, String>,
    result: &mut Vec<LiveSession>,
) {
    let manager: IAudioSessionManager2 = match unsafe { device.Activate(CLSCTX_ALL, None) } {
        Ok(m) => m,
        Err(err) => {
            log::warn!("device.Activate(IAudioSessionManager2) ошибка: {err}");
            return;
        }
    };

    let session_enum: IAudioSessionEnumerator = match unsafe { manager.GetSessionEnumerator() } {
        Ok(e) => e,
        Err(err) => {
            log::warn!("GetSessionEnumerator ошибка: {err}");
            return;
        }
    };

    let count = match unsafe { session_enum.GetCount() } {
        Ok(c) => c,
        Err(err) => {
            log::warn!("GetCount ошибка: {err}");
            return;
        }
    };

    for idx in 0..count {
        let Ok(control) = (unsafe { session_enum.GetSession(idx) }) else {
            continue;
        };
        let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
            continue;
        };
        let Ok(volume) = control.cast::<ISimpleAudioVolume>() else {
            continue;
        };

        if unsafe { control2.IsSystemSoundsSession() } == S_OK {
            continue;
        }

        let Ok(state) = (unsafe { control2.GetState() }) else {
            continue;
        };
        if state == AudioSessionStateExpired {
            continue;
        }

        let pid = unsafe { control2.GetProcessId() }.unwrap_or(0);
        if pid == 0 {
            continue;
        }

        let exe_path = exe_cache
            .entry(pid)
            .or_insert_with(|| query_process_exe_path(pid))
            .clone();
        let (exe_name, exe_stem) = split_exe_name_and_stem(&exe_path);
        let display_name = read_display_name(&control2);

        let id = result.len();
        result.push(LiveSession {
            descriptor: SessionDescriptor {
                id,
                pid,
                exe_path,
                exe_name,
                exe_stem,
                display_name,
                window_titles: Vec::new(),
            },
            volume,
            is_active: state == AudioSessionStateActive,
        });
    }
}

fn read_device_id(device: &IMMDevice) -> String {
    let Ok(ptr) = (unsafe { device.GetId() }) else {
        return String::new();
    };
    let text = unsafe { pwstr_to_string(ptr) };
    unsafe { CoTaskMemFree(Some(ptr.0.cast())) };
    text
}

fn read_display_name(control2: &IAudioSessionControl2) -> String {
    let Ok(ptr) = (unsafe { control2.GetDisplayName() }) else {
        return String::new();
    };
    let text = unsafe { pwstr_to_string(ptr) };
    unsafe { CoTaskMemFree(Some(ptr.0.cast())) };
    text
}

unsafe fn pwstr_to_string(ptr: PWSTR) -> String {
    if ptr.0.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while len < 1024 {
        let ch = unsafe { *ptr.0.add(len) };
        if ch == 0 {
            break;
        }
        len += 1;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr.0, len) };
    String::from_utf16_lossy(slice)
}

fn query_process_exe_path(pid: u32) -> String {
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };

    let mut buffer = [0u16; 512];
    let mut len = buffer.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(handle);
    }

    if ok && len > 0 {
        String::from_utf16_lossy(&buffer[..len as usize])
    } else {
        String::new()
    }
}

fn split_exe_name_and_stem(exe_path: &str) -> (String, String) {
    if exe_path.is_empty() {
        return (String::new(), String::new());
    }
    let path = Path::new(exe_path);
    let exe_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let exe_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    (exe_name, exe_stem)
}

fn collect_visible_window_titles(
    target_pids: &HashSet<u32>,
    target_exes: &HashSet<String>,
    exe_cache: &mut HashMap<u32, String>,
) -> (HashMap<u32, Vec<String>>, HashMap<String, Vec<String>>) {
    let mut raw_pid_titles: HashMap<u32, Vec<String>> = HashMap::new();
    let ptr = &mut raw_pid_titles as *mut HashMap<u32, Vec<String>>;
    unsafe {
        let _ = EnumWindows(Some(enum_window_title_proc), LPARAM(ptr as isize));
    }

    let mut pid_titles: HashMap<u32, Vec<String>> = HashMap::new();
    let mut exe_titles: HashMap<String, Vec<String>> = HashMap::new();

    for (pid, titles) in raw_pid_titles {
        if target_pids.contains(&pid) {
            pid_titles.insert(pid, titles.clone());
        }
        if target_exes.is_empty() {
            continue;
        }
        let exe = exe_cache
            .entry(pid)
            .or_insert_with(|| query_process_exe_path(pid))
            .to_lowercase();
        if exe.is_empty() || !target_exes.contains(&exe) {
            continue;
        }
        let entry = exe_titles.entry(exe).or_default();
        for title in titles {
            if !entry.iter().any(|existing| existing == &title) {
                entry.push(title);
            }
        }
    }

    (pid_titles, exe_titles)
}

unsafe extern "system" fn enum_window_title_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return BOOL(1);
    }

    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return BOOL(1);
    }

    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return BOOL(1);
    }

    let mut buf = vec![0u16; (len as usize) + 1];
    let read = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if read <= 0 {
        return BOOL(1);
    }

    let title = String::from_utf16_lossy(&buf[..read as usize])
        .trim()
        .to_string();
    if title.is_empty() {
        return BOOL(1);
    }

    let map = unsafe { &mut *(lparam.0 as *mut HashMap<u32, Vec<String>>) };
    let list = map.entry(pid).or_default();
    if !list.iter().any(|existing| existing == &title) {
        list.push(title);
    }

    BOOL(1)
}
