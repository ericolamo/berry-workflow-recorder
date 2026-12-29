use crate::paths;
use chrono::Local;
use std::fs::{self, OpenOptions};
use std::io::Write;

pub fn log(message: &str) {
    let path = paths::log_path();
    if let Some(dir) = path.parent() {
        if fs::create_dir_all(dir).is_err() {
            return;
        }
    }
    let line = format!("{} {message}\n", Local::now().format("%Y-%m-%d %H:%M:%S %:z"));
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > 1024 * 1024 {
            let _ = fs::rename(&path, path.with_extension("log.1"));
        }
    }
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths::log_path())
    {
        let _ = file.write_all(line.as_bytes());
    }
}
