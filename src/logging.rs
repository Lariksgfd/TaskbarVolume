use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once};
use std::time::Instant;

use log::{LevelFilter, Log, Metadata, Record};

const MAX_LOG_SIZE_BYTES: u64 = 512 * 1024;

struct FileLogger {
    file: Mutex<File>,
    start: Instant,
    level: LevelFilter,
}

impl Log for FileLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.level
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let elapsed = self.start.elapsed().as_secs_f64();
        let line = format!(
            "[{elapsed:9.3}] {:<5} {}: {}\n",
            record.level(),
            record.target(),
            record.args()
        );
        if let Ok(mut guard) = self.file.lock() {
            let _ = guard.write_all(line.as_bytes());
            let _ = guard.flush();
        }
    }

    fn flush(&self) {
        if let Ok(mut guard) = self.file.lock() {
            let _ = guard.flush();
        }
    }
}

pub fn default_log_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("TaskbarVolume").join("taskbarvolume.log")
}

pub fn init(level: LevelFilter) -> Result<PathBuf, std::io::Error> {
    init_at(default_log_path(), level)
}

pub fn init_at(path: PathBuf, level: LevelFilter) -> Result<PathBuf, std::io::Error> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let file = open_with_startup_truncate(&path, MAX_LOG_SIZE_BYTES)?;
    let logger = FileLogger {
        file: Mutex::new(file),
        start: Instant::now(),
        level,
    };

    log::set_boxed_logger(Box::new(logger))
        .map_err(|_| std::io::Error::other("logger already initialized"))?;
    log::set_max_level(level);
    install_panic_hook();
    Ok(path)
}

fn open_with_startup_truncate(path: &Path, max_bytes: u64) -> std::io::Result<File> {
    let truncate = match fs::metadata(path) {
        Ok(meta) => meta.len() > max_bytes,
        Err(_) => false,
    };

    if truncate {
        OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)
    } else {
        OpenOptions::new().create(true).append(true).open(path)
    }
}

fn install_panic_hook() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            let location = info
                .location()
                .map(|loc| format!("{}:{}", loc.file(), loc.line()))
                .unwrap_or_else(|| "unknown".to_string());
            let message = info
                .payload()
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
                .unwrap_or("non-string panic payload");
            log::error!("panic at {location}: {message}");
            log::logger().flush();
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_truncate_rewrites_oversized_log() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("taskbar_vol_log_{}_{}", std::process::id(), nanos));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("taskbarvolume.log");

        fs::write(&path, vec![b'a'; 1024]).unwrap();
        let mut f = open_with_startup_truncate(&path, 512).unwrap();
        writeln!(f, "fresh").unwrap();
        drop(f);

        let content = fs::read_to_string(&path).unwrap();
        assert_eq!(content.trim(), "fresh");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_truncate_appends_small_log() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("taskbar_vol_log2_{}_{}", std::process::id(), nanos));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("taskbarvolume.log");

        fs::write(&path, "old\n").unwrap();
        let mut f = open_with_startup_truncate(&path, 512).unwrap();
        writeln!(f, "new").unwrap();
        drop(f);

        let content = fs::read_to_string(&path).unwrap();
        assert_eq!(content, "old\nnew\n");

        let _ = fs::remove_dir_all(&dir);
    }
}
