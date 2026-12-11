use crate::paths;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    first_run_done: bool,
    latest_recording: Option<PathBuf>,
}

fn load() -> State {
    let Ok(bytes) = fs::read(paths::state_path()) else {
        return State::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn save(state: &State) {
    let dir = paths::data_dir();
    let _ = fs::create_dir_all(&dir);
    if let Ok(body) = serde_json::to_vec_pretty(state) {
        let _ = fs::write(paths::state_path(), body);
    }
}

pub fn mark_first_run_done() {
    let mut state = load();
    state.first_run_done = true;
    save(&state);
}

pub fn latest() -> Option<PathBuf> {
    load().latest_recording.filter(|path| path.is_file())
}

pub fn set_latest(path: &Path) {
    let mut state = load();
    state.latest_recording = Some(path.to_path_buf());
    save(&state);
}

pub fn clear_latest() {
    let mut state = load();
    state.latest_recording = None;
    save(&state);
}
