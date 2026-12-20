use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use thiserror::Error;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegDeleteValueW,
    RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::core::{PCWSTR, w};

const TASK_NAME: &str = "TaskbarVolume";
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE_NAME: PCWSTR = w!("TaskbarVolume");
const ERROR_FILE_NOT_FOUND: u32 = 2;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutostartMethod {
    TaskScheduler,
    RegistryRun,
}

#[derive(Debug, Error)]
pub enum AutostartError {
    #[error("не удалось получить путь exe: {0}")]
    CurrentExe(#[from] std::io::Error),
    #[error("не удалось открыть ключ реестра автозагрузки: код {0}")]
    RegistryOpen(u32),
    #[error("не удалось записать автозагрузку в реестр: код {0}")]
    RegistryWrite(u32),
    #[error("не удалось удалить автозагрузку из реестра: код {0}")]
    RegistryDelete(u32),
    #[error("не удалось удалить задачу автозагрузки из Планировщика заданий")]
    TaskSchedulerDelete,
}

pub fn install() -> Result<AutostartMethod, AutostartError> {
    let exe = std::env::current_exe()?;
    let quoted = quote_path(&exe);

    if try_schtasks_create(&quoted) {
        let _ = remove_registry_run();
        log::info!("автозагрузка установлена через Task Scheduler: {quoted}");
        return Ok(AutostartMethod::TaskScheduler);
    }

    install_registry_run(&quoted)?;
    log::info!("автозагрузка установлена через HKCU\\Run: {quoted}");
    Ok(AutostartMethod::RegistryRun)
}

pub fn uninstall() -> Result<(), AutostartError> {
    let deleted = try_schtasks_delete();
    if !deleted && is_schtasks_installed() {
        return Err(AutostartError::TaskSchedulerDelete);
    }
    remove_registry_run()?;
    log::info!("автозагрузка удалена");
    Ok(())
}

pub fn is_installed() -> bool {
    is_schtasks_installed() || is_registry_run_installed()
}

pub fn status_label() -> &'static str {
    if is_schtasks_installed() {
        "enabled (Task Scheduler)"
    } else if is_registry_run_installed() {
        "enabled (HKCU\\Run)"
    } else {
        "disabled"
    }
}

pub fn toggle() -> Result<bool, AutostartError> {
    if is_installed() {
        uninstall()?;
        Ok(false)
    } else {
        install()?;
        Ok(true)
    }
}

fn quote_path(path: &Path) -> String {
    format!("\"{}\"", path.to_string_lossy())
}

fn build_schtasks_create_args(quoted_exe: &str) -> [&str; 9] {
    [
        "/Create",
        "/TN",
        TASK_NAME,
        "/RL",
        "HIGHEST",
        "/SC",
        "ONLOGON",
        "/TR",
        quoted_exe,
    ]
}

fn try_schtasks_create(quoted_exe: &str) -> bool {
    let base = build_schtasks_create_args(quoted_exe);
    Command::new("schtasks")
        .args(base)
        .arg("/F")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

fn try_schtasks_delete() -> bool {
    Command::new("schtasks")
        .args(["/Delete", "/TN", TASK_NAME, "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

fn is_schtasks_installed() -> bool {
    Command::new("schtasks")
        .args(["/Query", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

fn install_registry_run(quoted_exe: &str) -> Result<(), AutostartError> {
    let key = open_run_key()?;
    let mut data: Vec<u16> = quoted_exe.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = unsafe {
        std::slice::from_raw_parts(
            data.as_mut_ptr().cast::<u8>(),
            data.len() * std::mem::size_of::<u16>(),
        )
    };
    let status = unsafe { RegSetValueExW(key, VALUE_NAME, None, REG_SZ, Some(bytes)) };
    unsafe {
        let _ = RegCloseKey(key);
    }
    if status != ERROR_SUCCESS {
        return Err(AutostartError::RegistryWrite(status.0));
    }
    Ok(())
}

fn remove_registry_run() -> Result<(), AutostartError> {
    let key = match open_run_key() {
        Ok(k) => k,
        Err(AutostartError::RegistryOpen(code)) if code == ERROR_FILE_NOT_FOUND => return Ok(()),
        Err(err) => return Err(err),
    };
    let status = unsafe { RegDeleteValueW(key, VALUE_NAME) };
    unsafe {
        let _ = RegCloseKey(key);
    }
    if status != ERROR_SUCCESS && status.0 != ERROR_FILE_NOT_FOUND {
        return Err(AutostartError::RegistryDelete(status.0));
    }
    Ok(())
}

fn is_registry_run_installed() -> bool {
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE_NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        )
    };
    status == ERROR_SUCCESS
}

fn open_run_key() -> Result<HKEY, AutostartError> {
    let mut key = HKEY::default();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, Some(0), KEY_SET_VALUE, &mut key) };
    if status != ERROR_SUCCESS {
        return Err(AutostartError::RegistryOpen(status.0));
    }
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_exe_path_and_builds_schtasks_args() {
        let q = quote_path(Path::new(r"C:\Program Files\TaskbarVolume\TaskbarVolume.exe"));
        assert_eq!(q, r#""C:\Program Files\TaskbarVolume\TaskbarVolume.exe""#);

        let args = build_schtasks_create_args(&q);
        assert_eq!(
            args,
            [
                "/Create",
                "/TN",
                "TaskbarVolume",
                "/RL",
                "HIGHEST",
                "/SC",
                "ONLOGON",
                "/TR",
                r#""C:\Program Files\TaskbarVolume\TaskbarVolume.exe""#,
            ]
        );
    }
}
