// Release builds are a GUI app. A console subsystem would open a cmd window
// for the process itself, in addition to any child that forgot CREATE_NO_WINDOW.
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

fn main() {
    ai_workflow_recorder::run();
}
