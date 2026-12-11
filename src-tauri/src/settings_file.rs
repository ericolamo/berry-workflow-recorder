use crate::paths;
use recorder_core::{parse_settings, settings_json, Settings};
use std::fs;

pub fn load() -> Settings {
    let Ok(text) = fs::read_to_string(paths::settings_path()) else {
        return Settings::default();
    };
    parse_settings(&text)
}

pub fn save(settings: &Settings) {
    let dir = paths::data_dir();
    let _ = fs::create_dir_all(&dir);
    let _ = fs::write(paths::settings_path(), settings_json(settings));
}
