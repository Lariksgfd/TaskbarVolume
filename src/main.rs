#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use log::LevelFilter;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

use taskbar_volume::app;
use taskbar_volume::cli::{self, Action};
use taskbar_volume::config::Config;
use taskbar_volume::logging;
use taskbar_volume::platform::autostart;
use taskbar_volume::platform::single_instance::{self, Acquire};

fn main() {
    let _ = logging::init(LevelFilter::Info);

    let action = match cli::parse_process_args() {
        Ok(act) => act,
        Err(err) => {
            log::error!("{err}");
            cli::print_line(&err.to_string());
            cli::print_line(&cli::usage());
            std::process::exit(1);
        }
    };

    let code = match action {
        Action::Version => {
            let line = format!("{} {}", cli::BINARY_NAME, cli::VERSION);
            cli::print_line(&line);
            0
        }
        Action::Help => {
            cli::print_line(&cli::usage());
            0
        }
        Action::InstallAutostart => match autostart::install() {
            Ok(method) => {
                let label = match method {
                    autostart::AutostartMethod::TaskScheduler => "Task Scheduler",
                    autostart::AutostartMethod::RegistryRun => "HKCU\\Run",
                };
                cli::print_line(&format!("Автозагрузка установлена ({label})"));
                0
            }
            Err(err) => {
                log::error!("ошибка установки автозагрузки: {err}");
                cli::print_line(&format!("Ошибка установки автозагрузки: {err}"));
                1
            }
        },
        Action::UninstallAutostart => match autostart::uninstall() {
            Ok(()) => {
                cli::print_line("Автозагрузка удалена");
                0
            }
            Err(err) => {
                log::error!("ошибка удаления автозагрузки: {err}");
                cli::print_line(&format!("Ошибка удаления автозагрузки: {err}"));
                1
            }
        },
        Action::AutostartStatus => {
            cli::print_line(&format!("Autostart: {}", autostart::status_label()));
            0
        }
        Action::Run { show_tray } => {
            enable_dpi_awareness();
            let _guard = match single_instance::acquire() {
                Ok(Acquire::Primary(guard)) => guard,
                Ok(Acquire::AlreadyRunning) => {
                    log::info!("TaskbarVolume уже запущен — выход");
                    std::process::exit(0);
                }
                Err(err) => {
                    log::error!("ошибка single-instance mutex: {err}");
                    std::process::exit(1);
                }
            };
            app::run(Config::default_path(), show_tray)
        }
    };

    std::process::exit(code);
}

fn enable_dpi_awareness() {
    if let Err(err) =
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
    {
        log::debug!("DPI awareness уже установлен или недоступен: {err}");
    }
}
