//! The assistant inside tend, with the person's own keys for the AI services
//! they choose: Claude, ChatGPT (OpenAI), OpenRouter, or an OpenAI-compatible
//! server of their own.
//!
//! **Connections.** Each saved connection is a service, a name and a model,
//! kept in `<data>/ai.json` on this device only (it is not in any profile, so
//! sync never carries it). One connection is in use; switching is one tap and
//! never asks for a key again.
//!
//! **Keys** live in the OS credential store (Windows Credential Manager, the
//! Android Keystore), one entry per connection; development builds on other
//! systems keep them in files only this user can read. A key never goes to
//! the web view: the page can ask whether one is saved, save a new one or
//! remove it, never read it.
//!
//! The conversation itself is `tend_mcp::assistant`; this file adds the HTTP
//! call, the connections, the keys, and the commands.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::State;
use tend_mcp::assistant::{
    api_error, clean_base_url, clean_model, parse_models, Conversation, Outcome, Provider, API_VERSION,
};

use crate::AppState;

const MAX_BODY: u64 = 20 * 1024 * 1024;

/// The open conversation: which profile and connection it started with.
struct Open {
    profile: String,
    connection: String,
    convo: Conversation,
}

#[derive(Default)]
pub(crate) struct AiState {
    convo: Mutex<Option<Open>>,
    /// True while a message is with the model, so a second one can't overlap it.
    busy: Mutex<bool>,
    /// Held while `ai.json` is read and written.
    file: Mutex<()>,
}

type R<T> = Result<T, String>;

// ---- keys ----

#[cfg(any(windows, target_os = "android"))]
mod store {
    use keyring_core::{CredentialStore, Entry, Error};
    use std::sync::Arc;

    fn entry(account: &str) -> Result<(Entry, &'static str), String> {
        #[cfg(windows)]
        let (store, name): (Arc<CredentialStore>, _) =
            (windows_native_keyring_store::Store::new().map_err(|e| e.to_string())?, "Windows Credential Manager");
        #[cfg(target_os = "android")]
        let (store, name): (Arc<CredentialStore>, _) =
            (android_native_keyring_store::Store::new().map_err(|e| e.to_string())?, "the Android Keystore");
        Ok((Entry::new_in_store(&store, "tend", account).map_err(|e| e.to_string())?, name))
    }

    pub fn name() -> &'static str {
        entry("x").map(|(_, n)| n).unwrap_or("the system's credential store")
    }

    pub fn get(_dir: &std::path::Path, account: &str) -> Result<Option<String>, String> {
        match entry(account)?.0.get_password() {
            Ok(k) => Ok(Some(k)),
            Err(Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn set(_dir: &std::path::Path, account: &str, key: &str) -> Result<(), String> {
        entry(account)?.0.set_password(key).map_err(|e| e.to_string())
    }

    pub fn delete(_dir: &std::path::Path, account: &str) -> Result<(), String> {
        match entry(account)?.0.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(not(any(windows, target_os = "android")))]
mod store {
    //! Development builds (Linux, macOS): a file only this user can read.
    use std::path::{Path, PathBuf};

    fn path(dir: &Path, account: &str) -> PathBuf {
        dir.join(account)
    }

    pub fn name() -> &'static str {
        "a private file in tend's data folder"
    }

    pub fn get(dir: &Path, account: &str) -> Result<Option<String>, String> {
        match std::fs::read_to_string(path(dir, account)) {
            Ok(k) => Ok(Some(k.trim().to_string()).filter(|k| !k.is_empty())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn set(dir: &Path, account: &str, key: &str) -> Result<(), String> {
        use std::io::Write;
        #[cfg(unix)]
        use std::os::unix::fs::OpenOptionsExt;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        opts.mode(0o600);
        let mut f = opts.open(path(dir, account)).map_err(|e| e.to_string())?;
        f.write_all(key.as_bytes()).map_err(|e| e.to_string())
    }

    pub fn delete(dir: &Path, account: &str) -> Result<(), String> {
        match std::fs::remove_file(path(dir, account)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// The connection tend 0.3 made from its single Claude key, which keeps
/// that key's credential entry.
const LEGACY_ID: &str = "claude";
const LEGACY_ACCOUNT: &str = "claude-api-key";

/// The credential entry that holds a connection's key.
fn account(id: &str) -> String {
    if id == LEGACY_ID {
        LEGACY_ACCOUNT.into()
    } else {
        format!("ai-key-{id}")
    }
}

/// A pasted key, cleaned up, or why it can't be one.
fn clean_key(key: &str) -> R<String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Paste an API key first.".into());
    }
    if key.len() > 400 || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("That doesn't look like an API key. Copy it again from the service's website.".into());
    }
    Ok(key.to_string())
}

// ---- connections ----

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Connection {
    pub id: String,
    pub provider: Provider,
    pub name: String,
    pub model: String,
    /// Only for `Custom`: the server's address, e.g. http://localhost:11434/v1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
}

impl Connection {
    fn url(&self, path: &str) -> R<String> {
        let base = match (self.provider.base_url(), &self.base_url) {
            (Some(b), _) => b.to_string(),
            (None, Some(b)) => clean_base_url(b)?,
            (None, None) => {
                return Err("This connection has no server address. Edit it in Settings → AI assistant.".into())
            }
        };
        Ok(format!("{base}{path}"))
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
struct Connections {
    #[serde(default)]
    active: Option<String>,
    #[serde(default)]
    connections: Vec<Connection>,
}

impl Connections {
    fn path(dir: &Path) -> PathBuf {
        dir.join("ai.json")
    }

    /// Reads `ai.json`. The first time, a Claude key saved by tend 0.3
    /// becomes a connection, so it keeps working.
    fn load(dir: &Path) -> R<Self> {
        match std::fs::read_to_string(Self::path(dir)) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| format!("ai.json is damaged: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut c = Self::default();
                if store::get(dir, LEGACY_ACCOUNT)?.is_some() {
                    c.connections.push(Connection {
                        id: LEGACY_ID.into(),
                        provider: Provider::Anthropic,
                        name: "Claude".into(),
                        model: Provider::Anthropic.models()[0].0.into(),
                        base_url: None,
                    });
                    c.active = Some(LEGACY_ID.into());
                    c.save(dir)?;
                }
                Ok(c)
            }
            Err(e) => Err(e.to_string()),
        }
    }

    fn save(&self, dir: &Path) -> R<()> {
        let path = Self::path(dir);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }

    fn get(&self, id: &str) -> R<&Connection> {
        self.connections.iter().find(|c| c.id == id).ok_or_else(|| "That connection no longer exists.".to_string())
    }

    fn active(&self) -> Option<&Connection> {
        self.active.as_deref().and_then(|id| self.get(id).ok()).or(self.connections.first())
    }

    fn new_id(&self) -> String {
        let mut n = chrono::Utc::now().timestamp_millis();
        loop {
            let id = format!("c{n}");
            if !self.connections.iter().any(|c| c.id == id) {
                return id;
            }
            n += 1;
        }
    }
}

/// What the page sends to add or change a connection (never with a key).
#[derive(Debug, Deserialize)]
pub(crate) struct ConnectionInput {
    id: Option<String>,
    provider: Provider,
    name: String,
    model: String,
    base_url: Option<String>,
}

/// Adds or changes a connection, and saves `key` for it when given.
/// Returns its id. A new connection is put in use.
fn save_connection(dir: &Path, c: &mut Connections, input: ConnectionInput, key: Option<&str>) -> R<String> {
    let key = key.map(str::trim).filter(|k| !k.is_empty()).map(clean_key).transpose()?;
    let name = match input.name.trim() {
        "" => input.provider.short_name().to_string(),
        n => n.chars().take(60).collect(),
    };
    let model = clean_model(&input.model)?;
    let base_url = match input.provider {
        Provider::Custom => Some(clean_base_url(input.base_url.as_deref().unwrap_or(""))?),
        _ => None,
    };
    let id = match input.id {
        Some(id) => {
            let old = c.get(&id)?;
            if old.provider != input.provider {
                return Err("A connection stays with its service. Add a new connection for another one.".into());
            }
            id
        }
        None => {
            if key.is_none() && !input.provider.key_optional() {
                return Err(format!("Paste your API key for {}.", input.provider.short_name()));
            }
            c.new_id()
        }
    };
    if let Some(k) = &key {
        store::set(dir, &account(&id), k)?;
    }
    let conn = Connection { id: id.clone(), provider: input.provider, name, model, base_url };
    match c.connections.iter_mut().find(|x| x.id == id) {
        Some(x) => *x = conn,
        None => {
            c.connections.push(conn);
            c.active = Some(id.clone());
        }
    }
    c.save(dir)?;
    Ok(id)
}

fn remove_connection(dir: &Path, c: &mut Connections, id: &str) -> R<()> {
    c.get(id)?;
    store::delete(dir, &account(id))?;
    c.connections.retain(|x| x.id != id);
    if c.active.as_deref() == Some(id) {
        c.active = c.connections.first().map(|x| x.id.clone());
    }
    c.save(dir)
}

// ---- the request ----

/// Sends `body` (or a GET without one) and returns the answer, or a message
/// to show the person.
fn send(provider: Provider, url: &str, key: &str, beta: Option<&str>, body: Option<&Value>) -> R<Value> {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        // A long answer with several tool calls can take minutes.
        .timeout_global(Some(Duration::from_secs(600)));
    #[cfg(desktop)]
    let config =
        config.tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build());
    let agent: ureq::Agent = config.build().into();
    let mut headers: Vec<(&str, String)> = Vec::new();
    match provider {
        Provider::Anthropic => {
            headers.push(("x-api-key", key.into()));
            headers.push(("anthropic-version", API_VERSION.into()));
            if let Some(b) = beta {
                headers.push(("anthropic-beta", b.into()));
            }
        }
        _ if !key.is_empty() => headers.push(("authorization", format!("Bearer {key}"))),
        _ => {}
    }
    if provider == Provider::OpenRouter {
        // OpenRouter's app attribution: names tend, nothing about the person.
        headers.push(("http-referer", "https://github.com/TheSamiyc/tend".into()));
        headers.push(("x-title", "tend".into()));
    }
    let api = provider.api_name();
    let res = match body {
        Some(body) => {
            let mut req = agent.post(url).header("content-type", "application/json");
            for (k, v) in &headers {
                req = req.header(*k, v);
            }
            req.send(serde_json::to_string(body).map_err(|e| e.to_string())?)
        }
        None => {
            let mut req = agent.get(url);
            for (k, v) in &headers {
                req = req.header(*k, v);
            }
            req.call()
        }
    };
    let mut res = res.map_err(|e| match e {
        ureq::Error::Timeout(_) => "The model took too long to answer. Try again.".to_string(),
        ureq::Error::Io(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => {
            format!("Couldn't reach {api}. Check the internet connection.")
        }
        e => format!("Couldn't reach {api}: {e}"),
    })?;
    let status = res.status().as_u16();
    let mut text = String::new();
    res.body_mut().as_reader().take(MAX_BODY).read_to_string(&mut text).map_err(|e| e.to_string())?;
    if status != 200 {
        return Err(api_error(provider, status, &text));
    }
    serde_json::from_str(&text).map_err(|_| format!("{api} sent an answer tend couldn't read."))
}

fn now() -> String {
    chrono::Local::now().format("%A %Y-%m-%d %H:%M (local time)").to_string()
}

// ---- commands ----

#[derive(Serialize)]
pub(crate) struct ConnectionView {
    #[serde(flatten)]
    connection: Connection,
    key_saved: bool,
}

#[derive(Serialize)]
pub(crate) struct ProviderView {
    id: Provider,
    label: &'static str,
    short_name: &'static str,
    api_name: &'static str,
    models: Vec<(String, String)>,
    key_url: Option<&'static str>,
    key_hint: &'static str,
    key_optional: bool,
    /// The person types the server's address.
    needs_base_url: bool,
}

#[derive(Serialize)]
pub(crate) struct AiStatus {
    connections: Vec<ConnectionView>,
    /// The connection in use, if any.
    active: Option<String>,
    /// Where keys are kept, for the settings text.
    key_store: String,
    providers: Vec<ProviderView>,
    /// A conversation is waiting for the person to allow or decline changes.
    waiting: bool,
}

#[tauri::command]
pub(crate) fn ai_status(state: State<AppState>, ai: State<AiState>) -> R<AiStatus> {
    let c = {
        let _file = ai.file.lock().unwrap();
        Connections::load(&state.data_dir)?
    };
    let waiting = ai.convo.lock().unwrap().as_ref().is_some_and(|o| o.convo.waiting());
    let connections = c
        .connections
        .iter()
        .map(|x| {
            Ok(ConnectionView {
                key_saved: store::get(&state.data_dir, &account(&x.id))?.is_some(),
                connection: x.clone(),
            })
        })
        .collect::<R<Vec<_>>>()?;
    Ok(AiStatus {
        active: c.active().map(|x| x.id.clone()),
        connections,
        key_store: store::name().to_string(),
        providers: Provider::ALL
            .iter()
            .map(|&p| ProviderView {
                id: p,
                label: p.label(),
                short_name: p.short_name(),
                api_name: p.api_name(),
                models: p.models().iter().map(|(id, l)| (id.to_string(), l.to_string())).collect(),
                key_url: p.key_url(),
                key_hint: p.key_hint(),
                key_optional: p.key_optional(),
                needs_base_url: p.base_url().is_none(),
            })
            .collect(),
        waiting,
    })
}

#[tauri::command]
pub(crate) fn ai_connection_save(
    state: State<AppState>,
    ai: State<AiState>,
    connection: ConnectionInput,
    key: Option<String>,
) -> R<String> {
    let _file = ai.file.lock().unwrap();
    let mut c = Connections::load(&state.data_dir)?;
    save_connection(&state.data_dir, &mut c, connection, key.as_deref())
}

#[tauri::command]
pub(crate) fn ai_connection_remove(state: State<AppState>, ai: State<AiState>, id: String) -> R<()> {
    let _file = ai.file.lock().unwrap();
    let mut c = Connections::load(&state.data_dir)?;
    remove_connection(&state.data_dir, &mut c, &id)?;
    let mut convo = ai.convo.lock().unwrap();
    if convo.as_ref().is_some_and(|o| o.connection == id) {
        *convo = None;
    }
    Ok(())
}

/// Puts a connection in use. The next message starts a new chat with it.
#[tauri::command]
pub(crate) fn ai_connection_use(state: State<AppState>, ai: State<AiState>, id: String) -> R<()> {
    let _file = ai.file.lock().unwrap();
    let mut c = Connections::load(&state.data_dir)?;
    c.get(&id)?;
    c.active = Some(id);
    c.save(&state.data_dir)
}

/// The models a connection's service offers, for choosing one.
#[tauri::command]
pub(crate) async fn ai_models(
    state: State<'_, AppState>,
    ai: State<'_, AiState>,
    id: String,
) -> R<Vec<(String, String)>> {
    let (conn, key) = {
        let _file = ai.file.lock().unwrap();
        let c = Connections::load(&state.data_dir)?;
        let conn = c.get(&id)?.clone();
        let key = store::get(&state.data_dir, &account(&id))?.unwrap_or_default();
        (conn, key)
    };
    let url = conn.url("/models")?;
    let res = tauri::async_runtime::spawn_blocking(move || {
        send(conn.provider, &url, &key, None, None).map(|v| (conn.provider, v))
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(parse_models(res.0, &res.1))
}

/// Starts over: forgets the conversation (it is never saved to disk).
#[tauri::command]
pub(crate) fn ai_reset(ai: State<AiState>) {
    *ai.convo.lock().unwrap() = None;
}

/// Takes the conversation out (a new one when there is none, or when the
/// profile, connection or model changed), runs `f` on it without holding the
/// lock, and puts it back.
async fn with_convo(
    state: &AppState,
    ai: &AiState,
    f: impl FnOnce(&mut Conversation, &tend_mcp::Server, &mut dyn FnMut(&Value) -> R<Value>) -> R<Outcome> + Send + 'static,
) -> R<Outcome> {
    {
        let mut busy = ai.busy.lock().unwrap();
        if *busy {
            return Err("The assistant is still answering the last message.".into());
        }
        *busy = true;
    }
    let result = async {
        let conn = {
            let _file = ai.file.lock().unwrap();
            Connections::load(&state.data_dir)?
                .active()
                .cloned()
                .ok_or("Add an AI connection in Settings → AI assistant first.")?
        };
        let key = store::get(&state.data_dir, &account(&conn.id))?.unwrap_or_default();
        if key.is_empty() && !conn.provider.key_optional() {
            return Err(format!("Add the API key for \"{}\" in Settings → AI assistant.", conn.name));
        }
        let url = conn.url(conn.provider.endpoint())?;
        let profile = state.profiles.lock().unwrap().active().map_err(|e| e.to_string())?.id.clone();
        let mut convo = match ai.convo.lock().unwrap().take() {
            Some(o)
                if o.profile == profile
                    && o.connection == conn.id
                    && o.convo.provider() == conn.provider
                    && o.convo.model() == conn.model =>
            {
                o.convo
            }
            _ => Conversation::new(conn.provider, &conn.model),
        };
        let dir: PathBuf = state.data_dir.clone();
        let provider = conn.provider;
        let (convo, out) = tauri::async_runtime::spawn_blocking(move || {
            let server = tend_mcp::Server::in_app(dir);
            let beta = convo.beta();
            let mut call = |body: &Value| send(provider, &url, &key, beta, Some(body));
            let out = f(&mut convo, &server, &mut call);
            (convo, out)
        })
        .await
        .map_err(|e| e.to_string())?;
        *ai.convo.lock().unwrap() = Some(Open { profile, connection: conn.id, convo });
        out
    }
    .await;
    *ai.busy.lock().unwrap() = false;
    if let Ok(Outcome::Reply { actions, .. } | Outcome::NeedsApproval { actions, .. }) = &result {
        if actions.iter().any(|a| a.status == "done") {
            // Sync and reminders pick up what the assistant changed.
            state.changed();
        }
    }
    result
}

#[tauri::command]
pub(crate) async fn ai_send(state: State<'_, AppState>, ai: State<'_, AiState>, text: String) -> R<Outcome> {
    let now = now();
    with_convo(&state, &ai, move |c, server, call| c.say(server, &text, &now, call)).await
}

#[tauri::command]
pub(crate) async fn ai_decide(state: State<'_, AppState>, ai: State<'_, AiState>, allowed: Vec<String>) -> R<Outcome> {
    with_convo(&state, &ai, move |c, server, call| c.decide(server, &allowed, call)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(id: Option<&str>, provider: Provider, model: &str) -> ConnectionInput {
        ConnectionInput {
            id: id.map(str::to_string),
            provider,
            name: String::new(),
            model: model.into(),
            base_url: None,
        }
    }

    #[test]
    fn keys_are_checked() {
        assert!(clean_key("  ").is_err());
        assert!(clean_key("sk-ant api").is_err());
        assert_eq!(clean_key(" sk-ant-api03-abc \n").unwrap(), "sk-ant-api03-abc");
        assert_eq!(account(LEGACY_ID), "claude-api-key");
        assert_eq!(account("c17"), "ai-key-c17");
    }

    #[cfg(not(any(windows, target_os = "android")))]
    #[test]
    fn connections_switch_without_asking_for_keys_again() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let mut c = Connections::load(d).unwrap();
        assert_eq!(c, Connections::default());
        assert!(!Connections::path(d).exists(), "nothing written until something is saved");

        // A new connection needs its key; the key goes to the key store, not ai.json.
        let err = save_connection(d, &mut c, input(None, Provider::OpenAi, "gpt-6.2-sol"), None).unwrap_err();
        assert!(err.contains("API key"), "{err}");
        let gpt = save_connection(d, &mut c, input(None, Provider::OpenAi, "gpt-6.2-sol"), Some("sk-openai")).unwrap();
        let or =
            save_connection(d, &mut c, input(None, Provider::OpenRouter, "~openai/gpt-sol-latest"), Some(" sk-or-1 "))
                .unwrap();
        assert_ne!(gpt, or);
        let c2 = Connections::load(d).unwrap();
        assert_eq!(c2.active().unwrap().id, or, "a new connection is put in use");
        assert_eq!(c2.get(&gpt).unwrap().name, "ChatGPT");
        let file = std::fs::read_to_string(Connections::path(d)).unwrap();
        assert!(!file.contains("sk-"), "no key in ai.json: {file}");
        assert_eq!(store::get(d, &account(&or)).unwrap().as_deref(), Some("sk-or-1"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(d.join(account(&gpt))).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "only this user can read the key");
        }

        // Changing the model keeps the key; a connection can't change service.
        let mut edit = input(Some(&gpt), Provider::OpenAi, "gpt-6-luna");
        edit.name = "Cheap GPT".into();
        save_connection(d, &mut c, edit, None).unwrap();
        assert_eq!(store::get(d, &account(&gpt)).unwrap().as_deref(), Some("sk-openai"));
        let c2 = Connections::load(d).unwrap();
        assert_eq!(
            (c2.get(&gpt).unwrap().model.as_str(), c2.get(&gpt).unwrap().name.as_str()),
            ("gpt-6-luna", "Cheap GPT")
        );
        assert_eq!(c2.active.as_deref(), Some(or.as_str()), "editing doesn't switch");
        assert!(save_connection(d, &mut c, input(Some(&gpt), Provider::Anthropic, "claude-opus-5-5"), None).is_err());
        assert!(save_connection(d, &mut c, input(None, Provider::OpenAi, "gpt 6"), Some("k")).is_err());

        // A custom server: address required, key optional, plain http only locally.
        let mut custom = input(None, Provider::Custom, "llama3.3");
        assert!(save_connection(d, &mut c, custom_with(&custom, "http://10.0.0.2:11434/v1"), None).is_err());
        custom.base_url = Some("http://localhost:11434/v1/".into());
        let local = save_connection(d, &mut c, custom, None).unwrap();
        let c2 = Connections::load(d).unwrap();
        assert_eq!(
            c2.get(&local).unwrap().url("/chat/completions").unwrap(),
            "http://localhost:11434/v1/chat/completions"
        );
        assert_eq!(c2.get(&gpt).unwrap().url("/responses").unwrap(), "https://api.openai.com/v1/responses");

        // Removing deletes the key and moves "in use" to another connection.
        remove_connection(d, &mut c, &local).unwrap();
        assert_eq!(store::get(d, &account(&local)).unwrap(), None);
        let c2 = Connections::load(d).unwrap();
        assert_eq!(c2.active().unwrap().id, gpt);
        assert_eq!(c2.connections.len(), 2);
        assert!(remove_connection(d, &mut c, "nope").is_err());
    }

    #[cfg(not(any(windows, target_os = "android")))]
    fn custom_with(i: &ConnectionInput, url: &str) -> ConnectionInput {
        ConnectionInput {
            id: i.id.clone(),
            provider: i.provider,
            name: i.name.clone(),
            model: i.model.clone(),
            base_url: Some(url.into()),
        }
    }

    #[cfg(not(any(windows, target_os = "android")))]
    #[test]
    fn a_claude_key_from_tend_0_3_becomes_a_connection() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        store::set(d, LEGACY_ACCOUNT, "sk-ant-old").unwrap();
        let c = Connections::load(d).unwrap();
        let conn = c.active().unwrap();
        assert_eq!(
            (conn.id.as_str(), conn.provider, conn.model.as_str()),
            (LEGACY_ID, Provider::Anthropic, "claude-opus-5-5")
        );
        assert!(Connections::path(d).exists());
        assert_eq!(store::get(d, &account(&conn.id)).unwrap().as_deref(), Some("sk-ant-old"));
        // Removing it removes the old key too, and it doesn't come back.
        let mut c = c.clone();
        remove_connection(d, &mut c, LEGACY_ID).unwrap();
        assert_eq!(store::get(d, LEGACY_ACCOUNT).unwrap(), None);
        assert!(Connections::load(d).unwrap().connections.is_empty());
    }

    /// A one-request HTTP server on this machine: answers `status` and `body`, returns what it got.
    fn serve_once(status: u16, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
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
    fn requests_carry_each_services_headers_and_errors_read_well() {
        let (url, server) = serve_once(200, r#"{"content":[],"stop_reason":"end_turn"}"#);
        let body = serde_json::json!({"model": "m"});
        let res = send(Provider::Anthropic, &(url + "/messages"), "sk-ant-test", Some("beta-1"), Some(&body)).unwrap();
        assert_eq!(res["stop_reason"], "end_turn");
        let got = server.join().unwrap().to_ascii_lowercase();
        assert!(got.starts_with("post /v1/messages "), "{got}");
        assert!(got.contains("x-api-key: sk-ant-test"), "{got}");
        assert!(got.contains(&format!("anthropic-version: {API_VERSION}")), "{got}");
        assert!(got.contains("anthropic-beta: beta-1"), "{got}");
        assert!(!got.contains("authorization"), "{got}");
        assert!(got.ends_with(r#"{"model":"m"}"#), "{got}");

        let (url, server) = serve_once(200, r#"{"output":[]}"#);
        send(Provider::OpenAi, &(url + "/responses"), "sk-oa", None, Some(&body)).unwrap();
        let got = server.join().unwrap().to_ascii_lowercase();
        assert!(got.contains("authorization: bearer sk-oa"), "{got}");
        assert!(!got.contains("x-api-key") && !got.contains("x-title"), "{got}");

        let (url, server) = serve_once(200, r#"{"data":[{"id":"a/b","name":"A B"}]}"#);
        let res = send(Provider::OpenRouter, &(url + "/models"), "sk-or", None, None).unwrap();
        assert_eq!(parse_models(Provider::OpenRouter, &res), [("a/b".to_string(), "A B".to_string())]);
        let got = server.join().unwrap().to_ascii_lowercase();
        assert!(got.starts_with("get /v1/models "), "{got}");
        assert!(got.contains("authorization: bearer sk-or") && got.contains("x-title: tend"), "{got}");

        // A local server without a key gets no auth header at all.
        let (url, server) = serve_once(200, r#"{"choices":[]}"#);
        send(Provider::Custom, &(url + "/chat/completions"), "", None, Some(&body)).unwrap();
        assert!(!server.join().unwrap().to_ascii_lowercase().contains("authorization"));

        let (url, server) = serve_once(401, r#"{"error":{"message":"Incorrect API key provided"}}"#);
        let err = send(Provider::OpenAi, &url, "bad", None, Some(&body)).unwrap_err();
        server.join().unwrap();
        assert_eq!(err, "The OpenAI API didn't accept the key. Check it in Settings → AI assistant.");
        let err = send(Provider::OpenRouter, "http://127.0.0.1:9/v1", "k", None, Some(&body)).unwrap_err();
        assert!(err.starts_with("Couldn't reach OpenRouter"), "{err}");
    }
}
