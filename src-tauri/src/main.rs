// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args().any(|arg| arg == "--mcp-stdio") {
        cortexgraph_lib::run_mcp_stdio();
        return;
    }

    cortexgraph_lib::run()
}
