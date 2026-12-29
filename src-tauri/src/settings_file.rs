use crate::paths;
use recorder_core::{parse_settings, settings_json, Settings};
use std::fs;
use std::sync::Mutex;

static SETTINGS: Mutex<()> = Mutex::new(());

fn gate() -> std::sync::MutexGuard<'static, ()> {
    SETTINGS.lock().unwrap_or_else(|poison| poison.into_inner())
}

#[cfg(target_os = "macos")]
pub fn exists() -> bool {
    paths::settings_path().is_file()
}

pub fn load() -> Settings {
    let _guard = gate();
    read_disk()
}

pub fn save(settings: &Settings) {
    let _guard = gate();
    write_disk(settings);
}

pub fn update(mut change: impl FnMut(&mut Settings)) -> Settings {
    let _guard = gate();
    let mut settings = read_disk();
    change(&mut settings);
    write_disk(&settings);
    settings
}

fn read_disk() -> Settings {
    let Ok(text) = fs::read_to_string(paths::settings_path()) else {
        return Settings::default();
    };
    parse_settings(&text)
}

fn write_disk(settings: &Settings) {
    let dir = paths::data_dir();
    let _ = fs::create_dir_all(&dir);
    let _ = fs::write(paths::settings_path(), settings_json(settings));
}
