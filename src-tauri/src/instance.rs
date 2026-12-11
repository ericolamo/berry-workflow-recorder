//! One running copy of the app.
//!
//! The lock file is not inherited by FFmpeg, so a sidecar cannot keep the app
//! "running" after the window is gone. A second launch asks the live instance
//! to show its window and then exits without a dialog. A lock whose owner is
//! gone is removed.

use fs4::fs_std::FileExt;
use recorder_core::{ffmpeg_file_name, launch_step, LaunchStep};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static CHILDREN: Mutex<Vec<u32>> = Mutex::new(Vec::new());

pub struct InstanceLock {
    _file: File,
    dir: PathBuf,
}

pub enum Startup {
    Primary(InstanceLock),
    ExitQuietly,
}

pub fn acquire(dir: &Path) -> Startup {
    let _ = fs::create_dir_all(dir);
    if let Some(lock) = try_hold(dir) {
        reap_recorded(dir);
        return Startup::Primary(lock);
    }
    let pid = read_pid(dir);
    let alive = pid.is_some_and(pid_alive);
    let window = focus_main_window();
    match launch_step(false, pid, alive, window) {
        LaunchStep::Start => Startup::ExitQuietly,
        LaunchStep::ShowAndExit => {
            signal_show(dir);
            Startup::ExitQuietly
        }
        LaunchStep::ClearStaleAndRetry => {
            kill_matching_sidecars();
            let _ = fs::remove_file(dir.join("instance.pid"));
            let _ = fs::remove_file(dir.join("instance.lock"));
            if let Some(lock) = try_hold(dir) {
                reap_recorded(dir);
                Startup::Primary(lock)
            } else {
                signal_show(dir);
                Startup::ExitQuietly
            }
        }
    }
}

pub fn take_show_request(dir: &Path) -> bool {
    let path = dir.join("show.request");
    if path.is_file() {
        let _ = fs::remove_file(path);
        true
    } else {
        false
    }
}

pub fn track_child(pid: u32) {
    if pid == 0 {
        return;
    }
    let mut kids = CHILDREN.lock().unwrap_or_else(|poison| poison.into_inner());
    if !kids.contains(&pid) {
        kids.push(pid);
    }
    remember_pid(pid);
}

pub fn forget_child(pid: u32) {
    let mut kids = CHILDREN.lock().unwrap_or_else(|poison| poison.into_inner());
    kids.retain(|item| *item != pid);
    rewrite_recorded(&kids);
}

pub fn kill_tracked() {
    let kids = CHILDREN.lock().unwrap_or_else(|poison| poison.into_inner()).clone();
    for pid in kids {
        terminate(pid);
        forget_child(pid);
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        kill_tracked();
        let _ = fs::remove_file(self.dir.join("instance.pid"));
        let _ = fs::remove_file(self.dir.join("encoder.pids"));
    }
}

fn signal_show(dir: &Path) {
    let _ = fs::write(dir.join("show.request"), b"1");
    let _ = focus_main_window();
}

fn try_hold(dir: &Path) -> Option<InstanceLock> {
    let path = dir.join("instance.lock");
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .ok()?;
    dont_inherit(&file);
    file.try_lock_exclusive().ok()?;
    let _ = file.set_len(0);
    let _ = write!(file, "{}", std::process::id());
    let _ = file.sync_all();
    let _ = fs::write(dir.join("instance.pid"), std::process::id().to_string());
    Some(InstanceLock {
        _file: file,
        dir: dir.to_path_buf(),
    })
}

fn read_pid(dir: &Path) -> Option<u32> {
    let text = fs::read_to_string(dir.join("instance.pid")).ok()?;
    let pid = text.trim().parse().ok()?;
    if pid == 0 {
        None
    } else {
        Some(pid)
    }
}

fn remember_pid(pid: u32) {
    let dir = crate::paths::data_dir();
    let path = dir.join("encoder.pids");
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok();
    if let Some(file) = file.as_mut() {
        let _ = writeln!(file, "{pid}");
    }
}

fn rewrite_recorded(pids: &[u32]) {
    let path = crate::paths::data_dir().join("encoder.pids");
    let body = pids
        .iter()
        .map(|pid| pid.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let _ = fs::write(path, body);
}

fn reap_recorded(dir: &Path) {
    let Ok(text) = fs::read_to_string(dir.join("encoder.pids")) else {
        return;
    };
    for line in text.lines() {
        if let Ok(pid) = line.trim().parse::<u32>() {
            if pid > 0 && pid != std::process::id() && pid_alive(pid) {
                terminate(pid);
            }
        }
    }
    let _ = fs::remove_file(dir.join("encoder.pids"));
}

fn sidecar_name() -> String {
    ffmpeg_file_name(env!("RECORDER_TARGET_TRIPLE"))
}

fn dont_inherit(file: &File) {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        extern "C" {
            fn fcntl(fd: i32, cmd: i32, arg: i32) -> i32;
        }
        const F_SETFD: i32 = 2;
        const FD_CLOEXEC: i32 = 1;
        unsafe {
            fcntl(file.as_raw_fd(), F_SETFD, FD_CLOEXEC);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        #[link(name = "kernel32")]
        extern "system" {
            fn SetHandleInformation(handle: isize, mask: u32, flags: u32) -> i32;
        }
        const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
        unsafe {
            SetHandleInformation(file.as_raw_handle() as isize, HANDLE_FLAG_INHERIT, 0);
        }
    }
}

fn pid_alive(pid: u32) -> bool {
    if pid == 0 || pid == std::process::id() {
        return pid == std::process::id();
    }
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        let rc = unsafe { kill(pid as i32, 0) };
        if rc == 0 {
            return true;
        }
        return std::io::Error::last_os_error().raw_os_error() == Some(1);
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
            fn GetExitCodeProcess(handle: isize, code: *mut u32) -> i32;
            fn CloseHandle(handle: isize) -> i32;
        }
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        const STILL_ACTIVE: u32 = 259;
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            ok != 0 && code == STILL_ACTIVE
        }
    }
}

fn terminate(pid: u32) {
    if pid == 0 || pid == std::process::id() {
        return;
    }
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        unsafe {
            kill(pid as i32, 9);
        }
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
            fn TerminateProcess(handle: isize, code: u32) -> i32;
            fn CloseHandle(handle: isize) -> i32;
        }
        const PROCESS_TERMINATE: u32 = 0x0001;
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if handle != 0 {
                TerminateProcess(handle, 1);
                CloseHandle(handle);
            }
        }
    }
}

fn focus_main_window() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn FindWindowW(class: *const u16, title: *const u16) -> isize;
            fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
            fn SetForegroundWindow(hwnd: isize) -> i32;
        }
        let title: Vec<u16> = "Berry Workflow Recorder\0".encode_utf16().collect();
        unsafe {
            let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
            if hwnd == 0 {
                return false;
            }
            ShowWindow(hwnd, 9);
            ShowWindow(hwnd, 5);
            SetForegroundWindow(hwnd);
            true
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn kill_matching_sidecars() {
    let name = sidecar_name();
    let me = std::process::id();
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let Ok(entries) = fs::read_dir("/proc") else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            if pid == me {
                continue;
            }
            let comm = fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
            let cmdline = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            let cmd = String::from_utf8_lossy(&cmdline);
            if comm.trim() == name || cmd.contains(&name) {
                terminate(pid);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn proc_listallpids(buffer: *mut i32, size: i32) -> i32;
            fn proc_pidpath(pid: i32, buffer: *mut u8, buffersize: u32) -> i32;
        }
        let mut count = unsafe { proc_listallpids(std::ptr::null_mut(), 0) };
        if count <= 0 {
            return;
        }
        count += 64;
        let mut pids = vec![0i32; count as usize];
        let got = unsafe { proc_listallpids(pids.as_mut_ptr(), count * 4) };
        for pid in pids.into_iter().take(got.max(0) as usize) {
            if pid <= 0 || pid as u32 == me {
                continue;
            }
            let mut buf = [0u8; 1024];
            let n = unsafe { proc_pidpath(pid, buf.as_mut_ptr(), buf.len() as u32) };
            if n <= 0 {
                continue;
            }
            let path = String::from_utf8_lossy(&buf[..n as usize]);
            if path.ends_with(&name) {
                terminate(pid as u32);
            }
        }
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
            fn Process32FirstW(snap: isize, entry: *mut ProcessEntry) -> i32;
            fn Process32NextW(snap: isize, entry: *mut ProcessEntry) -> i32;
            fn CloseHandle(handle: isize) -> i32;
        }
        const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
        const MAX_PATH: usize = 260;
        #[repr(C)]
        struct ProcessEntry {
            size: u32,
            cnt_usage: u32,
            pid: u32,
            _pad: u32,
            default_heap: usize,
            module_id: u32,
            threads: u32,
            parent_pid: u32,
            pri_class_base: i32,
            flags: u32,
            exe_file: [u16; MAX_PATH],
        }
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == -1 || snap == 0 {
                return;
            }
            let mut entry = std::mem::zeroed::<ProcessEntry>();
            entry.size = std::mem::size_of::<ProcessEntry>() as u32;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    if entry.pid != me {
                        let label = String::from_utf16_lossy(&entry.exe_file);
                        let label = label.trim_end_matches('\0');
                        if label.eq_ignore_ascii_case(&name) {
                            terminate(entry.pid);
                        }
                    }
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
    }
}
