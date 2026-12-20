use thiserror::Error;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, SetLastError, WIN32_ERROR,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::{PCWSTR, w};

const MUTEX_NAME: PCWSTR = w!("Local\\TaskbarVolume_SingleInstance_Mutex");

#[derive(Debug, Error)]
pub enum SingleInstanceError {
    #[error("не удалось создать мьютекс: {0}")]
    Mutex(#[from] windows::core::Error),
}

pub enum Acquire {
    Primary(InstanceGuard),
    AlreadyRunning,
}

pub struct InstanceGuard {
    handle: HANDLE,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

pub fn acquire() -> Result<Acquire, SingleInstanceError> {
    unsafe { SetLastError(WIN32_ERROR(0)) };
    let handle =
        unsafe { CreateMutexW(None, true, MUTEX_NAME) }.map_err(SingleInstanceError::Mutex)?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            let _ = CloseHandle(handle);
        }
        return Ok(Acquire::AlreadyRunning);
    }

    Ok(Acquire::Primary(InstanceGuard { handle }))
}
