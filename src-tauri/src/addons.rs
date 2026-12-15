//! Addon commands. Scripts run sandboxed in the window; anything with an
//! effect outside tend's data (internet, notifications) goes through here
//! and is checked against the open profile's grants.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tauri::State;
use tauri_plugin_notification::NotificationExt;
use tend_core::addons::{Addons, Manifest, PERMISSIONS};
use tend_core::ProfileManager;

use crate::AppState;

type R<T> = Result<T, String>;

fn s(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The sample addons that come with tend, installable with one click.
const SAMPLES: &[(&str, &[(&str, &str)])] = &[
    (
        "midnight",
        &[
            ("manifest.json", include_str!("../../addons/midnight/manifest.json")),
            ("theme.css", include_str!("../../addons/midnight/theme.css")),
        ],
    ),
    (
        "day-summary",
        &[
            ("manifest.json", include_str!("../../addons/day-summary/manifest.json")),
            ("main.js", include_str!("../../addons/day-summary/main.js")),
        ],
    ),
    (
        "public-holidays",
        &[
            ("manifest.json", include_str!("../../addons/public-holidays/manifest.json")),
            ("main.js", include_str!("../../addons/public-holidays/main.js")),
        ],
    ),
];

#[derive(Serialize)]
pub struct AddonView {
    manifest: Manifest,
    enabled: bool,
    granted: Vec<String>,
}

#[derive(Serialize)]
pub struct AddonsView {
    installed: Vec<AddonView>,
    samples: Vec<Manifest>,
    /// Permission names and what they mean, for the prompt.
    permissions: BTreeMap<String, String>,
}

fn addons(state: &State<AppState>) -> Addons {
    Addons::new(state.profiles.lock().unwrap().data_dir())
}

/// The permissions `profile` granted addon `id`. Refused unless `profile` is
/// the one open now: a script started for one profile must never act on
/// another, even for a moment during a switch.
fn granted(mgr: &ProfileManager, profile: &str, id: &str) -> R<Vec<String>> {
    let p = mgr.active().map_err(s)?;
    if p.id != profile {
        return Err("the open profile changed, so this addon was stopped".into());
    }
    match p.addons.get(id) {
        Some(g) if g.enabled => Ok(g.permissions.clone()),
        _ => Err(format!("addon {id} is not on in this profile")),
    }
}

fn require(mgr: &ProfileManager, profile: &str, id: &str, perm: &str) -> R<()> {
    if granted(mgr, profile, id)?.iter().any(|p| p == perm) {
        Ok(())
    } else {
        Err(format!("addon {id} doesn't have the \"{perm}\" permission in this profile"))
    }
}

/// The permission each data call needs. Anything not listed is refused.
fn permission_for(method: &str) -> Option<&'static str> {
    Some(match method {
        "tasks.list" | "tasks.dueBetween" | "tasks.lists" => "tasks:read",
        "tasks.create" | "tasks.update" | "tasks.complete" => "tasks:write",
        "events.between" => "events:read",
        "events.create" | "events.update" => "events:write",
        _ => return None,
    })
}

fn arg<T: serde::de::DeserializeOwned>(args: &[Value], i: usize) -> R<T> {
    serde_json::from_value(args.get(i).cloned().unwrap_or(Value::Null)).map_err(|e| format!("argument {}: {e}", i + 1))
}

fn json<T: Serialize>(v: tend_core::Result<T>) -> R<Value> {
    serde_json::to_value(v.map_err(s)?).map_err(s)
}

/// A data call from an addon script (`tend.tasks.*`, `tend.events.*`).
/// The permission is checked here, against the profile the script was
/// started for, on every call; the window's own check only explains refusals.
#[tauri::command]
pub fn addon_call(state: State<AppState>, id: String, profile: String, method: String, args: Vec<Value>) -> R<Value> {
    let perm = permission_for(&method).ok_or_else(|| format!("unknown call: {method}"))?;
    // Same lock order as profile_switch (profiles, then store), held for the
    // whole call so the open profile can't change underneath it.
    let mgr = state.profiles.lock().unwrap();
    require(&mgr, &profile, &id, perm)?;
    let store = state.store.lock().unwrap();
    let out = match method.as_str() {
        "tasks.list" => {
            #[derive(serde::Deserialize, Default)]
            #[serde(default)]
            struct Filter {
                list_id: Option<String>,
                include_completed: bool,
            }
            let f: Option<Filter> = arg(&args, 0)?;
            let f = f.unwrap_or_default();
            json(store.tasks(f.list_id.as_deref(), f.include_completed))
        }
        "tasks.dueBetween" => json(store.tasks_due_between(&arg::<String>(&args, 0)?, &arg::<String>(&args, 1)?)),
        "tasks.lists" => json(store.lists()),
        "tasks.create" => json(store.create_task(arg(&args, 0)?)),
        "tasks.update" => json(store.update_task(&arg::<String>(&args, 0)?, arg(&args, 1)?)),
        "tasks.complete" => json(store.complete_task(&arg::<String>(&args, 0)?)),
        "events.between" => json(store.events_between(&arg::<String>(&args, 0)?, &arg::<String>(&args, 1)?)),
        "events.create" => json(store.create_event(arg(&args, 0)?)),
        "events.update" => json(store.update_event(&arg::<String>(&args, 0)?, arg(&args, 1)?)),
        _ => unreachable!("checked by permission_for"),
    };
    drop(store);
    drop(mgr);
    if perm.ends_with(":write") && out.is_ok() {
        state.changed();
    }
    out
}

#[tauri::command]
pub fn addons_list(state: State<AppState>) -> R<AddonsView> {
    let installed = addons(&state).list().map_err(s)?;
    let mgr = state.profiles.lock().unwrap();
    let p = mgr.active().map_err(s)?;
    let samples = SAMPLES
        .iter()
        .filter_map(|(_, files)| serde_json::from_str::<Manifest>(files[0].1).ok())
        .filter(|m| !installed.iter().any(|i| i.id == m.id))
        .collect();
    Ok(AddonsView {
        installed: installed
            .into_iter()
            .map(|m| {
                let g = p.addons.get(&m.id).cloned().unwrap_or_default();
                AddonView { enabled: g.enabled, granted: g.permissions, manifest: m }
            })
            .collect(),
        samples,
        permissions: PERMISSIONS.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    })
}

#[derive(Serialize)]
pub struct AddonCheck {
    manifest: Manifest,
    /// The installed addon this would replace, if any.
    replaces: Option<Manifest>,
}

/// What installing `folder` would do, before asking.
#[tauri::command]
pub fn addon_inspect(state: State<AppState>, folder: String) -> R<AddonCheck> {
    let a = addons(&state);
    let manifest = a.inspect(Path::new(&folder)).map_err(s)?;
    let replaces = a.get(&manifest.id).ok();
    Ok(AddonCheck { manifest, replaces })
}

#[tauri::command]
pub fn addon_install(state: State<AppState>, folder: String) -> R<Manifest> {
    addons(&state).install(Path::new(&folder)).map_err(s)
}

#[tauri::command]
pub fn addon_install_sample(state: State<AppState>, id: String) -> R<Manifest> {
    let (_, files) = SAMPLES.iter().find(|(sid, _)| *sid == id).ok_or("no such sample")?;
    let tmp = std::env::temp_dir().join(format!("tend-sample-{id}-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(s)?;
    for (name, body) in files.iter() {
        std::fs::write(tmp.join(name), body).map_err(s)?;
    }
    let res = addons(&state).install(&tmp).map_err(s);
    let _ = std::fs::remove_dir_all(&tmp);
    res
}

#[tauri::command]
pub fn addon_remove(state: State<AppState>, id: String) -> R<()> {
    addons(&state).remove(&id).map_err(s)?;
    state.profiles.lock().unwrap().forget_addon(&id).map_err(s)
}

/// Turn an addon on or off in the open profile, with the permissions allowed.
#[tauri::command]
pub fn addon_set(state: State<AppState>, id: String, enabled: bool, permissions: Vec<String>) -> R<()> {
    let m = addons(&state).get(&id).map_err(s)?;
    let mut mgr = state.profiles.lock().unwrap();
    let pid = mgr.active().map_err(s)?.id.clone();
    mgr.set_addon(&pid, &m, enabled, &permissions).map_err(s)?;
    Ok(())
}

/// An enabled addon's script or styles.
#[tauri::command]
pub fn addon_file(state: State<AppState>, id: String, profile: String, which: String) -> R<String> {
    granted(&state.profiles.lock().unwrap(), &profile, &id)?;
    let a = addons(&state);
    let m = a.get(&id).map_err(s)?;
    let rel = match which.as_str() {
        "main" => m.main,
        "styles" => m.styles,
        _ => None,
    }
    .ok_or("the addon has no such file")?;
    a.read_file(&id, &rel).map_err(s)
}

#[tauri::command]
pub fn addon_notify(
    app: tauri::AppHandle,
    state: State<AppState>,
    id: String,
    profile: String,
    title: String,
    body: String,
) -> R<()> {
    require(&state.profiles.lock().unwrap(), &profile, &id, "notifications")?;
    app.notification().builder().title(title).body(body).show().map_err(s)
}

#[derive(Serialize)]
pub struct FetchResponse {
    status: u16,
    body: String,
}

const MAX_BODY: u64 = 2 * 1024 * 1024;

/// An HTTP request on an addon's behalf. Needs the "network" permission.
#[tauri::command]
pub async fn addon_fetch(
    state: State<'_, AppState>,
    id: String,
    profile: String,
    url: String,
    method: Option<String>,
    headers: Option<BTreeMap<String, String>>,
    body: Option<String>,
) -> R<FetchResponse> {
    require(&state.profiles.lock().unwrap(), &profile, &id, "network")?;
    tauri::async_runtime::spawn_blocking(move || {
        // Public internet only, never this computer or the local network.
        // (A host name could still be re-pointed between this check and the
        // request; redirects, the easy way around it, are not followed.)
        tend_core::addons::check_fetch_url(&url).map_err(s)?;
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(20)));
        // Desktop trusts the OS certificate store; Android uses the bundled roots.
        #[cfg(desktop)]
        let config = config
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build());
        let agent: ureq::Agent = config.build().into();
        let method = method.unwrap_or_else(|| "GET".into()).to_uppercase();
        let mut req = ureq::http::Request::builder().method(method.as_str()).uri(&url);
        for (k, v) in headers.unwrap_or_default() {
            req = req.header(k, v);
        }
        let req = req.body(body.unwrap_or_default()).map_err(s)?;
        let mut res = agent.run(req).map_err(s)?;
        let status = res.status().as_u16();
        let mut text = String::new();
        res.body_mut().as_reader().take(MAX_BODY).read_to_string(&mut text).map_err(s)?;
        Ok(FetchResponse { status, body: text })
    })
    .await
    .map_err(s)?
}
