use std::ffi::OsStr;
use std::fmt;

use windows::Win32::Storage::FileSystem::{FILE_TYPE_CHAR, GetFileType, WriteFile};
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE, WriteConsoleW,
};

pub const BINARY_NAME: &str = "TaskbarVolume";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Run { show_tray: bool },
    Version,
    Help,
    InstallAutostart,
    UninstallAutostart,
    AutostartStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    arg: String,
}

impl CliError {
    pub fn arg(&self) -> &str {
        &self.arg
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "неизвестный аргумент: {}", self.arg)
    }
}

impl std::error::Error for CliError {}

pub fn parse_args<I, S>(args: I) -> Result<Action, CliError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut args = args.into_iter();
    let _program = args.next();

    let Some(first) = args.next() else {
        return Ok(Action::Run { show_tray: false });
    };

    let first_val = first.as_ref().to_string_lossy();
    let single_action = match first_val.to_ascii_lowercase().as_str() {
        "--version" | "-v" => Some(Action::Version),
        "--help" | "-h" | "/?" => Some(Action::Help),
        "--install-autostart" => Some(Action::InstallAutostart),
        "--uninstall-autostart" => Some(Action::UninstallAutostart),
        "--autostart-status" => Some(Action::AutostartStatus),
        _ => None,
    };

    if let Some(action) = single_action {
        if let Some(extra) = args.next() {
            return Err(CliError {
                arg: extra.as_ref().to_string_lossy().into_owned(),
            });
        }
        return Ok(action);
    }

    let mut show_tray = false;
    for raw in std::iter::once(first).chain(args) {
        let val = raw.as_ref().to_string_lossy();
        match val.to_ascii_lowercase().as_str() {
            "--tray" if !show_tray => show_tray = true,
            _ => {
                return Err(CliError {
                    arg: val.into_owned(),
                });
            }
        }
    }

    Ok(Action::Run { show_tray })
}

pub fn parse_process_args() -> Result<Action, CliError> {
    parse_args(std::env::args_os())
}

pub fn usage() -> String {
    format!(
        "{BINARY_NAME} {VERSION} — громкость приложений колесом мыши над панелью задач.\n\n\
         Использование:\n  \
         {BINARY_NAME}                       запустить в фоне (без иконки в трее)\n  \
         {BINARY_NAME} --tray                показать иконку в системном трее\n  \
         {BINARY_NAME} --install-autostart   включить автозапуск\n  \
         {BINARY_NAME} --uninstall-autostart убрать автозапуск\n  \
         {BINARY_NAME} --autostart-status    проверить статус автозапуска\n  \
         {BINARY_NAME} --version             показать версию\n  \
         {BINARY_NAME} --help                показать справку"
    )
}

pub fn print_line(text: &str) {
    let handle = match unsafe { GetStdHandle(STD_OUTPUT_HANDLE) } {
        Ok(handle) if !handle.is_invalid() => handle,
        _ => {
            if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_err() {
                println!("{text}");
                return;
            }
            match unsafe { GetStdHandle(STD_OUTPUT_HANDLE) } {
                Ok(handle) if !handle.is_invalid() => handle,
                _ => {
                    println!("{text}");
                    return;
                }
            }
        }
    };

    if unsafe { GetFileType(handle) } == FILE_TYPE_CHAR {
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        let mut buffer: Vec<u16> = text.encode_utf16().collect();
        buffer.push(u16::from(b'\n'));
        let mut written = 0u32;
        if unsafe { WriteConsoleW(handle, &buffer, Some(&mut written), None) }.is_ok()
            && written > 0
        {
            return;
        }
    }

    let mut utf8 = text.as_bytes().to_vec();
    utf8.push(b'\n');
    let mut written = 0u32;
    unsafe {
        let _ = WriteFile(handle, Some(&utf8), Some(&mut written), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_expected_cli_flags() {
        assert_eq!(
            parse_args(["TaskbarVolume.exe"]).unwrap(),
            Action::Run { show_tray: false }
        );
        assert_eq!(
            parse_args(["TaskbarVolume.exe", "--tray"]).unwrap(),
            Action::Run { show_tray: true }
        );
        assert_eq!(
            parse_args(["TaskbarVolume.exe", "--install-autostart"]).unwrap(),
            Action::InstallAutostart
        );
        assert_eq!(
            parse_args(["TaskbarVolume.exe", "--uninstall-autostart"]).unwrap(),
            Action::UninstallAutostart
        );
        assert_eq!(
            parse_args(["TaskbarVolume.exe", "--autostart-status"]).unwrap(),
            Action::AutostartStatus
        );
        assert_eq!(
            parse_args(["TaskbarVolume.exe", "--version"]).unwrap(),
            Action::Version
        );
        assert_eq!(
            parse_args(["TaskbarVolume.exe", "-v"]).unwrap(),
            Action::Version
        );
        assert_eq!(
            parse_args(["TaskbarVolume.exe", "--help"]).unwrap(),
            Action::Help
        );
    }

    #[test]
    fn rejects_unknown_and_extra_flags() {
        assert_eq!(
            parse_args(["TaskbarVolume.exe", "--wat"]).unwrap_err().arg(),
            "--wat"
        );
        assert_eq!(
            parse_args(["TaskbarVolume.exe", "--version", "--tray"])
                .unwrap_err()
                .arg(),
            "--tray"
        );
        assert_eq!(
            parse_args(["TaskbarVolume.exe", "--tray", "--tray"])
                .unwrap_err()
                .arg(),
            "--tray"
        );
    }
}
