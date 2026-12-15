//! Addon commands. Scripts run sandboxed in the window; anything with an
//! effect outside tend's data (internet, notifications) goes through here
//! and is checked against the open profile's grants.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use tauri::State;
use tauri_plugin_notification::NotificationExt;
use tend_core::addons::{Addons, Manifest, PERMISSIONS};

use crate::AppState;

type R<T> = Result<T, String>;

fn s(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The sample addons that come with tend, installable with one click.
const SAMPLES: &[(&str, &[(&str, &str)])] = &[
    ("midnight", &[
        ("manifest.json", include_str!("../../addons/midnight/manifest.json")),
        ("theme.css", include_str!("../../addons/midnight/theme.css")),
    ]),
    ("day-summary", &[
        ("manifest.json", include_str!("../../addons/day-summary/manifest.json")),
        ("main.js", include_str!("../../addons/day-summary/main.js")),
    ]),
    ("public-holidays", &[
        ("manifest.json", include_str!("../../addons/public-holidays/manifest.json")),
        ("main.js", include_str!("../../addons/public-holidays/main.js")),
    ]),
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

/// The open profile's grant for an addon, if it's on.
fn granted(state: &State<AppState>, id: &str) -> R<Vec<String>> {
    let mgr = state.profiles.lock().unwrap();
    let p = mgr.active().map_err(s)?;
    match p.addons.get(id) {
        Some(g) if g.enabled => Ok(g.permissions.clone()),
        _ => Err(format!("addon {id} is not on in this profile")),
    }
}

fn require(state: &State<AppState>, id: &str, perm: &str) -> R<()> {
    if granted(state, id)?.iter().any(|p| p == perm) {
        Ok(())
    } else {
        Err(format!("addon {id} doesn't have the \"{perm}\" permission in this profile"))
    }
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
pub fn addon_file(state: State<AppState>, id: String, which: String) -> R<String> {
    granted(&state, &id)?;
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
pub fn addon_notify(app: tauri::AppHandle, state: State<AppState>, id: String, title: String, body: String) -> R<()> {
    require(&state, &id, "notifications")?;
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
    url: String,
    method: Option<String>,
    headers: Option<BTreeMap<String, String>>,
    body: Option<String>,
) -> R<FetchResponse> {
    require(&state, &id, "network")?;
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("only http and https addresses are allowed".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(20)));
        // Desktop trusts the OS certificate store; Android uses the bundled roots.
        #[cfg(desktop)]
        let config = config.tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        );
        let agent: ureq::Agent = config
            .build()
            .into();
        let method = method.unwrap_or_else(|| "GET".into()).to_uppercase();
        let mut req = ureq::http::Request::builder().method(method.as_str()).uri(&url);
        for (k, v) in headers.unwrap_or_default() {
            req = req.header(k, v);
        }
        let req = req.body(body.unwrap_or_default()).map_err(s)?;
        let mut res = agent.run(req).map_err(s)?;
        let status = res.status().as_u16();
        let mut text = String::new();
        res.body_mut()
            .as_reader()
            .take(MAX_BODY)
            .read_to_string(&mut text)
            .map_err(s)?;
        Ok(FetchResponse { status, body: text })
    })
    .await
    .map_err(s)?
}
