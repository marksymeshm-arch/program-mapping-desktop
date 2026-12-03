// Stops a console window opening behind the app in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    program_mapping_lib::run()
}
