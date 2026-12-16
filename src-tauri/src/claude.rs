//! Claude inside tend, with the person's own Claude API key.
//!
//! The key lives in the OS credential store (Windows Credential Manager, the
//! Android Keystore); development builds on other systems keep it in a file
//! only this user can read. It never goes to the web view: the page can ask
//! whether a key is saved, save a new one or remove it, never read it.
//!
//! The conversation itself is `tend_mcp::assistant`; this file adds the HTTP
//! call, the key, and the commands.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tauri::State;
use tend_mcp::assistant::{api_error, Conversation, Outcome, API_VERSION, MODELS};

use crate::AppState;

const URL: &str = "https://api.anthropic.com/v1/messages";
const MAX_BODY: u64 = 20 * 1024 * 1024;

/// The open conversation, and which profile it was started in.
#[derive(Default)]
pub(crate) struct ClaudeState {
    convo: Mutex<Option<(String, Conversation)>>,
    /// True while a message is with Claude, so a second one can't overlap it.
    busy: Mutex<bool>,
}

type R<T> = Result<T, String>;

// ---- the key ----

#[cfg(any(windows, target_os = "android"))]
mod store {
    use keyring_core::{CredentialStore, Entry, Error};
    use std::sync::Arc;

    fn entry() -> Result<(Entry, &'static str), String> {
        #[cfg(windows)]
        let (store, name): (Arc<CredentialStore>, _) =
            (windows_native_keyring_store::Store::new().map_err(|e| e.to_string())?, "Windows Credential Manager");
        #[cfg(target_os = "android")]
        let (store, name): (Arc<CredentialStore>, _) =
            (android_native_keyring_store::Store::new().map_err(|e| e.to_string())?, "the Android Keystore");
        Ok((Entry::new_in_store(&store, "tend", "claude-api-key").map_err(|e| e.to_string())?, name))
    }

    pub fn name() -> &'static str {
        entry().map(|(_, n)| n).unwrap_or("the system's credential store")
    }

    pub fn get(_dir: &std::path::Path) -> Result<Option<String>, String> {
        match entry()?.0.get_password() {
            Ok(k) => Ok(Some(k)),
            Err(Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn set(_dir: &std::path::Path, key: &str) -> Result<(), String> {
        entry()?.0.set_password(key).map_err(|e| e.to_string())
    }

    pub fn delete(_dir: &std::path::Path) -> Result<(), String> {
        match entry()?.0.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(not(any(windows, target_os = "android")))]
mod store {
    //! Development builds (Linux, macOS): a file only this user can read.
    use std::path::{Path, PathBuf};

    fn path(dir: &Path) -> PathBuf {
        dir.join("claude-api-key")
    }

    pub fn name() -> &'static str {
        "a private file in tend's data folder"
    }

    pub fn get(dir: &Path) -> Result<Option<String>, String> {
        match std::fs::read_to_string(path(dir)) {
            Ok(k) => Ok(Some(k.trim().to_string()).filter(|k| !k.is_empty())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn set(dir: &Path, key: &str) -> Result<(), String> {
        use std::io::Write;
        #[cfg(unix)]
        use std::os::unix::fs::OpenOptionsExt;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        opts.mode(0o600);
        let mut f = opts.open(path(dir)).map_err(|e| e.to_string())?;
        f.write_all(key.as_bytes()).map_err(|e| e.to_string())
    }

    pub fn delete(dir: &Path) -> Result<(), String> {
        match std::fs::remove_file(path(dir)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// A pasted key, cleaned up, or why it can't be one.
fn clean_key(key: &str) -> R<String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Paste a Claude API key first.".into());
    }
    if key.len() > 400 || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("That doesn't look like a Claude API key. Copy it again from the Claude Console.".into());
    }
    Ok(key.to_string())
}

// ---- the request ----

fn send(url: &str, key: &str, beta: Option<&str>, body: &Value) -> R<Value> {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        // A long answer with several tool calls can take minutes.
        .timeout_global(Some(Duration::from_secs(600)));
    #[cfg(desktop)]
    let config =
        config.tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build());
    let agent: ureq::Agent = config.build().into();
    let mut req = agent
        .post(url)
        .header("x-api-key", key)
        .header("anthropic-version", API_VERSION)
        .header("content-type", "application/json");
    if let Some(b) = beta {
        req = req.header("anthropic-beta", b);
    }
    let mut res = req.send(serde_json::to_string(body).map_err(|e| e.to_string())?).map_err(|e| match e {
        ureq::Error::Timeout(_) => "Claude took too long to answer. Try again.".to_string(),
        ureq::Error::Io(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => {
            "Couldn't reach the Claude API. Check the internet connection.".to_string()
        }
        e => format!("Couldn't reach the Claude API: {e}"),
    })?;
    let status = res.status().as_u16();
    let mut text = String::new();
    res.body_mut().as_reader().take(MAX_BODY).read_to_string(&mut text).map_err(|e| e.to_string())?;
    if status != 200 {
        return Err(api_error(status, &text));
    }
    serde_json::from_str(&text).map_err(|_| "The Claude API sent an answer tend couldn't read.".to_string())
}

fn now() -> String {
    chrono::Local::now().format("%A %Y-%m-%d %H:%M (local time)").to_string()
}

#[derive(Serialize)]
pub(crate) struct ClaudeStatus {
    key_saved: bool,
    /// Where the key is kept, for the settings text.
    key_store: String,
    models: Vec<(String, String)>,
    /// A conversation is waiting for the person to allow or decline changes.
    waiting: bool,
}

fn key(dir: &Path) -> R<String> {
    store::get(dir)?.ok_or_else(|| "Add your Claude API key in Settings → Claude first.".to_string())
}

#[tauri::command]
pub(crate) fn claude_status(state: State<AppState>, claude: State<ClaudeState>) -> R<ClaudeStatus> {
    let waiting = claude.convo.lock().unwrap().as_ref().is_some_and(|(_, c)| c.waiting());
    Ok(ClaudeStatus {
        key_saved: store::get(&state.data_dir)?.is_some(),
        key_store: store::name().to_string(),
        models: MODELS.iter().map(|(id, label)| (id.to_string(), label.to_string())).collect(),
        waiting,
    })
}

#[tauri::command]
pub(crate) fn claude_key_set(state: State<AppState>, key: String) -> R<()> {
    store::set(&state.data_dir, &clean_key(&key)?)
}

#[tauri::command]
pub(crate) fn claude_key_remove(state: State<AppState>, claude: State<ClaudeState>) -> R<()> {
    *claude.convo.lock().unwrap() = None;
    store::delete(&state.data_dir)
}

/// Starts over: forgets the conversation (it is never saved to disk).
#[tauri::command]
pub(crate) fn claude_reset(claude: State<ClaudeState>) {
    *claude.convo.lock().unwrap() = None;
}

/// Takes the conversation out (a new one when there is none, or when the
/// profile changed), runs `f` on it without holding the lock, and puts it back.
async fn with_convo(
    state: &AppState,
    claude: &ClaudeState,
    model: Option<String>,
    f: impl FnOnce(&mut Conversation, &tend_mcp::Server, &mut dyn FnMut(&Value) -> R<Value>) -> R<Outcome> + Send + 'static,
) -> R<Outcome> {
    {
        let mut busy = claude.busy.lock().unwrap();
        if *busy {
            return Err("Claude is still answering the last message.".into());
        }
        *busy = true;
    }
    let result = async {
        let key = key(&state.data_dir)?;
        let profile = state.profiles.lock().unwrap().active().map_err(|e| e.to_string())?.id.clone();
        let mut convo = match claude.convo.lock().unwrap().take() {
            Some((p, c)) if p == profile && model.as_deref().is_none_or(|m| m == c.model()) => c,
            _ => Conversation::new(model.as_deref().unwrap_or(MODELS[0].0)),
        };
        let dir: PathBuf = state.data_dir.clone();
        let (convo, out) = tauri::async_runtime::spawn_blocking(move || {
            let server = tend_mcp::Server::in_app(dir);
            let beta = convo.beta();
            let mut call = |body: &Value| send(URL, &key, beta, body);
            let out = f(&mut convo, &server, &mut call);
            (convo, out)
        })
        .await
        .map_err(|e| e.to_string())?;
        *claude.convo.lock().unwrap() = Some((profile, convo));
        out
    }
    .await;
    *claude.busy.lock().unwrap() = false;
    if let Ok(Outcome::Reply { actions, .. } | Outcome::NeedsApproval { actions, .. }) = &result {
        if actions.iter().any(|a| a.status == "done") {
            // Sync and reminders pick up what Claude changed.
            state.changed();
        }
    }
    result
}

#[tauri::command]
pub(crate) async fn claude_send(
    state: State<'_, AppState>,
    claude: State<'_, ClaudeState>,
    text: String,
    model: Option<String>,
) -> R<Outcome> {
    let now = now();
    with_convo(&state, &claude, model, move |c, server, call| c.say(server, &text, &now, call)).await
}

#[tauri::command]
pub(crate) async fn claude_decide(
    state: State<'_, AppState>,
    claude: State<'_, ClaudeState>,
    allowed: Vec<String>,
) -> R<Outcome> {
    with_convo(&state, &claude, None, move |c, server, call| c.decide(server, &allowed, call)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_checked_and_kept_privately() {
        assert!(clean_key("  ").is_err());
        assert!(clean_key("sk-ant api").is_err());
        assert_eq!(clean_key(" sk-ant-api03-abc \n").unwrap(), "sk-ant-api03-abc");
        #[cfg(not(any(windows, target_os = "android")))]
        {
            let dir = tempfile::tempdir().unwrap();
            assert_eq!(store::get(dir.path()).unwrap(), None);
            store::set(dir.path(), "sk-ant-x").unwrap();
            assert_eq!(store::get(dir.path()).unwrap().as_deref(), Some("sk-ant-x"));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(dir.path().join("claude-api-key")).unwrap().permissions().mode();
                assert_eq!(mode & 0o077, 0, "only this user can read the key");
            }
            store::delete(dir.path()).unwrap();
            assert_eq!(store::get(dir.path()).unwrap(), None);
        }
    }

    /// A one-request HTTP server on this machine: answers `status` and `body`, returns what it got.
    fn serve_once(status: u16, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1/messages", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            let mut len = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
                head.push_str(&line);
            }
            let mut got = vec![0; len];
            reader.read_exact(&mut got).unwrap();
            let mut out = stream;
            write!(out, "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).unwrap();
            head + "\n" + &String::from_utf8(got).unwrap()
        });
        (url, handle)
    }

    #[test]
    fn requests_carry_the_key_version_and_beta_and_errors_read_well() {
        let (url, server) = serve_once(200, r#"{"content":[],"stop_reason":"end_turn"}"#);
        let res =
            send(&url, "sk-ant-test", Some("server-side-fallback-2026-07-01"), &serde_json::json!({"model": "m"}))
                .unwrap();
        assert_eq!(res["stop_reason"], "end_turn");
        let got = server.join().unwrap().to_ascii_lowercase();
        assert!(got.contains("x-api-key: sk-ant-test"), "{got}");
        assert!(got.contains(&format!("anthropic-version: {API_VERSION}")), "{got}");
        assert!(got.contains("anthropic-beta: server-side-fallback-2026-07-01"), "{got}");
        assert!(got.ends_with(r#"{"model":"m"}"#), "{got}");

        let (url, server) = serve_once(
            401,
            r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
        );
        let err = send(&url, "bad", None, &serde_json::json!({})).unwrap_err();
        server.join().unwrap();
        assert!(err.contains("didn't accept the key"), "{err}");
        let err = send("http://127.0.0.1:9/v1/messages", "k", None, &serde_json::json!({})).unwrap_err();
        assert!(err.contains("Couldn't reach"), "{err}");
    }
}
