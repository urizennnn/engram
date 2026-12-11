// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Agents launch this same binary as their memory MCP server.
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 4 && args[1] == "mcp-memory" {
        return engram_lib::serve_memory(&args[2], &args[3]);
    }
    if args.len() == 2 && args[1] == "notify-test" {
        return engram_lib::notify_test();
    }
    engram_lib::run()
}
