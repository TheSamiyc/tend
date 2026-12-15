//! Stand-alone MCP server, mainly for development. The app also runs the
//! same server with `tend --mcp`, so users need nothing extra.
fn main() {
    if let Err(e) = tend_mcp::run_stdio(tend_mcp::data_dir_from_args()) {
        eprintln!("tend-mcp: {e}");
        std::process::exit(1);
    }
}
