//! Free space on the volume that holds a folder. A failed query does not block recording.

use std::path::Path;

pub fn free_bytes(path: &Path) -> Option<u64> {
    let probe = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()?.to_path_buf()
    };
    #[cfg(unix)]
    {
        let text = probe.to_string_lossy();
        let c = std::ffi::CString::new(text.as_ref()).ok()?;
        let mut buf = [0u8; 512];
        let rc = unsafe { statvfs(c.as_ptr(), buf.as_mut_ptr()) };
        if rc != 0 {
            return None;
        }
        // POSIX layout on 64-bit: f_frsize at 8, f_bavail at 32.
        let frsize = u64::from_ne_bytes(buf[8..16].try_into().ok()?);
        let available = u64::from_ne_bytes(buf[32..40].try_into().ok()?);
        if frsize == 0 {
            return None;
        }
        return Some(available.saturating_mul(frsize));
    }
    #[cfg(windows)]
    {
        let wide: Vec<u16> = probe
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut free = 0u64;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            None
        } else {
            Some(free)
        }
    }
}

#[cfg(unix)]
extern "C" {
    fn statvfs(path: *const i8, buf: *mut u8) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetDiskFreeSpaceExW(
        directory: *const u16,
        free_to_caller: *mut u64,
        total: *mut u64,
        total_free: *mut u64,
    ) -> i32;
}
