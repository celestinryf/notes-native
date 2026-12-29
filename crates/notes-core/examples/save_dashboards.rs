use std::path::PathBuf;

#[path = "../tests/support/dashboard_library.rs"]
mod dashboard_library;

fn main() {
    let dir = std::env::args_os().nth(1).map(PathBuf::from).expect("usage: save_dashboards <data folder>");
    dashboard_library::save(&dir);
}
