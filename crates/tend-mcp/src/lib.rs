//! A small MCP (Model Context Protocol) server over stdio that lets Claude
//! read and edit tend's tasks and calendar.
//!
//! It speaks JSON-RPC 2.0, one message per line, and implements the parts of
//! MCP a tools-only server needs: `initialize`, `ping`, `tools/list` and
//! `tools/call`. Only profiles with "Let Claude see this profile" turned on
//! are visible; everything else is invisible to Claude, not just read-only.

pub mod assistant;
mod tools;

use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde_json::{json, Value};

pub use tools::Server;

const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// tend's data folder: `--data-dir <path>`, else `TEND_DATA_DIR`, else the
/// app's own folder (the same one the desktop app uses).
pub fn data_dir_from_args() -> PathBuf {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--data-dir") {
        if let Some(p) = args.get(i + 1) {
            return PathBuf::from(p);
        }
    }
    if let Ok(p) = std::env::var("TEND_DATA_DIR") {
        return PathBuf::from(p);
    }
    default_data_dir()
}

pub fn default_data_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("app.tend.planner")
}

fn reply(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

impl Server {
    /// Handle one JSON-RPC message. Notifications get no answer.
    pub fn handle(&self, msg: &Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let id = match id {
            Some(id) if !id.is_null() => id,
            _ => return None, // notification, e.g. notifications/initialized
        };
        Some(match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
                let version = if PROTOCOLS.contains(&asked) { asked } else { PROTOCOLS[0] };
                reply(
                    id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": { "tools": { "listChanged": false } },
                        "serverInfo": { "name": "tend", "title": "tend planner", "version": env!("CARGO_PKG_VERSION") },
                        "instructions": "tend is the user's local planner: tasks (with lists, tags, priorities, subtasks, repeats) and a calendar, split into profiles. Use list_profiles first if unsure which profile to use; tools default to the profile open in the app. Dates are local wall-clock: YYYY-MM-DD or YYYY-MM-DDTHH:MM. Repeats use iCalendar RRULE text such as FREQ=WEEKLY;BYDAY=MO."
                    }),
                )
            }
            "ping" => reply(id, json!({})),
            "tools/list" => reply(id, json!({ "tools": tools::definitions() })),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                match self.call(name, &args) {
                    Ok(v) => reply(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap() }],
                            "structuredContent": { "result": v },
                            "isError": false
                        }),
                    ),
                    // Tool errors go back to Claude as results so it can correct itself.
                    Err(e) => reply(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": e }],
                            "isError": true
                        }),
                    ),
                }
            }
            _ => error(id, -32601, &format!("method not found: {method}")),
        })
    }
}

/// Serve MCP on stdin/stdout until stdin closes.
pub fn run_stdio(data_dir: PathBuf) -> std::io::Result<()> {
    let server = Server::new(data_dir);
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let answers: Vec<Value> = batch.iter().filter_map(|m| server.handle(m)).collect();
                (!answers.is_empty()).then_some(Value::Array(answers))
            }
            Ok(msg) => server.handle(&msg),
            Err(e) => Some(error(Value::Null, -32700, &format!("parse error: {e}"))),
        };
        if let Some(a) = answer {
            writeln!(out, "{a}")?;
            out.flush()?;
        }
    }
    Ok(())
}
