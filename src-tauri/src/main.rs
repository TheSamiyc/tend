// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `tend --mcp` runs the MCP server for Claude on stdin/stdout instead of the app.
    if std::env::args().any(|a| a == "--mcp") {
        if let Err(e) = tend_mcp::run_stdio(tend_mcp::data_dir_from_args()) {
            eprintln!("tend --mcp: {e}");
            std::process::exit(1);
        }
        return;
    }
    tend_lib::run()
}
