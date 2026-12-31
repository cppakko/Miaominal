//! Offline-first models.dev data. Neither settings nor credentials enter the updater.
pub mod resolver;
use anyhow::{Result, ensure};
use miaominal_paths::atomic_write_user_only as write;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, RwLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Metadata {
    pub name: Option<String>,
    pub canonical: Option<String>,
    pub family: Option<String>,
    pub release: Option<String>,
    pub context: Option<u64>,
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub vision: Option<bool>,
    pub tools: Option<bool>,
    pub reasoning: Option<bool>,
    pub interleaved: Option<bool>,
    pub efforts: Option<Vec<String>>,
    pub budget_min: Option<u64>,
    pub toggle: Option<bool>,
}
pub(crate) fn string(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
impl Metadata {
    pub fn parse(v: &Value) -> Self {
        let n = |value: &Value| value.as_u64().filter(|n| *n > 0);
        let mut m = Self {
            name: string(&v["display_name"]).or_else(|| string(&v["name"])),
            canonical: string(&v["canonical_model_id"]),
            family: string(&v["family"]),
            release: string(&v["release_date"]),
            context: n(&v["limit"]["context"])
                .or_else(|| n(&v["context_window"]))
                .or_else(|| n(&v["context_length"])),
            input: n(&v["limit"]["input"]).or_else(|| n(&v["max_input_tokens"])),
            output: n(&v["limit"]["output"])
                .or_else(|| n(&v["max_output_tokens"]))
                .or_else(|| n(&v["max_tokens"])),
            vision: v["vision"]
                .as_bool()
                .or_else(|| v["capabilities"]["image_input"]["supported"].as_bool())
                .or_else(|| {
                    v["modalities"]["input"]
                        .as_array()
                        .map(|a| a.iter().any(|v| v == "image"))
                }),
            tools: v["tool_call"]
                .as_bool()
                .or_else(|| v["capabilities"]["tool_use"]["supported"].as_bool()),
            reasoning: v["reasoning"].as_bool(),
            interleaved: v["interleaved"]
                .as_bool()
                .or_else(|| v["interleaved"].is_object().then_some(true)),
            ..Default::default()
        };
        if let Some(options) = v["reasoning_options"].as_array() {
            for o in options {
                match o["type"].as_str() {
                    Some("effort") => {
                        m.efforts = o["values"]
                            .as_array()
                            .map(|a| a.iter().filter_map(string).collect::<Vec<_>>())
                            .filter(|list| !list.is_empty());
                    }
                    Some("budget_tokens") => m.budget_min = Some(n(&o["min"]).unwrap_or(1024)),
                    Some("toggle") => m.toggle = Some(true),
                    _ => {}
                }
            }
        }
        let caps = &v["capabilities"];
        if caps["effort"]["supported"] == true {
            let efforts: Vec<String> = ["low", "medium", "high", "xhigh", "max"]
                .into_iter()
                .filter(|k| caps["effort"][*k]["supported"] == true)
                .map(String::from)
                .collect();
            if !efforts.is_empty() {
                m.efforts = Some(efforts);
            }
        }
        if caps["thinking"]["types"]["enabled"]["supported"] == true {
            m.budget_min = Some(1024);
        }
        if caps["thinking"]["types"]["adaptive"]["supported"] == true {
            m.toggle = Some(true);
        }
        m
    }
}
type Record = Arc<Metadata>;
#[derive(Default)]
pub struct Catalog {
    pub providers: HashMap<String, HashMap<String, Record>>,
    pub endpoints: HashMap<String, Vec<String>>,
    pub canonical: HashMap<String, Record>,
    pub ids: HashMap<String, Vec<(String, Record)>>,
    pub families: HashMap<String, Vec<String>>,
    pub originals: HashMap<String, Vec<String>>,
}
const SOURCES: [(&str, &str, &[u8]); 2] = [
    (
        "providers.json",
        "https://models.dev/api.json",
        include_bytes!("api.json.gz"),
    ),
    (
        "models.json",
        "https://models.dev/models.json",
        include_bytes!("models.json.gz"),
    ),
];
const MAX: usize = 48 * 1024 * 1024;
fn parse(bytes: &[u8], index: usize, c: &mut Catalog) -> Result<()> {
    ensure!(bytes.len() <= MAX, "catalog too large");
    let value: Value = serde_json::from_slice(bytes)?;
    let root = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("expected object"))?;
    let mut parsed = Catalog::default();
    let mut count = 0;
    for (key, v) in root {
        if index == 0 {
            let Some(models) = v["models"].as_object() else {
                continue;
            };
            let mut provider_models = HashMap::new();
            for model in models.values() {
                let Some(id) = string(&model["id"]) else {
                    continue;
                };
                let meta = Arc::new(Metadata::parse(model));
                provider_models.insert(id.clone(), meta.clone());
                parsed.ids.entry(id).or_default().push((key.clone(), meta));
                count += 1;
            }
            if !provider_models.is_empty() {
                if let Some(url) = string(&v["api"]) {
                    parsed
                        .endpoints
                        .entry(url.trim_end_matches('/').into())
                        .or_default()
                        .push(key.clone());
                }
                parsed.providers.insert(key.clone(), provider_models);
            }
        } else {
            let Some(id) = string(&v["id"]) else { continue };
            let id = if key.contains('/') { key.clone() } else { id };
            let meta = Arc::new(Metadata::parse(v));
            if let Some(f) = &meta.family {
                parsed
                    .families
                    .entry(f.clone())
                    .or_default()
                    .push(id.clone());
            }
            parsed
                .originals
                .entry(id.split_once('/').map(|(_, s)| s).unwrap_or(&id).into())
                .or_default()
                .push(id.clone());
            parsed.canonical.insert(id, meta);
            count += 1;
        }
    }
    ensure!(count > 0, "no valid models");
    for (provider, models) in parsed.providers {
        c.providers.entry(provider).or_default().extend(models);
    }
    for (endpoint, providers) in parsed.endpoints {
        c.endpoints.entry(endpoint).or_default().extend(providers);
    }
    c.canonical.extend(parsed.canonical);
    for (id, entries) in parsed.ids {
        c.ids.entry(id).or_default().extend(entries);
    }
    for (family, ids) in parsed.families {
        c.families.entry(family).or_default().extend(ids);
    }
    for (orig, ids) in parsed.originals {
        c.originals.entry(orig).or_default().extend(ids);
    }
    Ok(())
}
fn load(dir: Option<&Path>) -> Catalog {
    let mut c = Catalog::default();
    for (i, (name, _, builtin)) in SOURCES.iter().enumerate() {
        if let Some(dir) = dir
            && [dir.join(name), dir.join(format!("{name}.bak"))]
                .iter()
                .any(|file| {
                    fs::metadata(file).is_ok_and(|m| m.len() <= MAX as u64)
                        && fs::read(file).is_ok_and(|data| parse(&data, i, &mut c).is_ok())
                })
        {
            continue;
        }
        let mut data = Vec::new();
        if flate2::read::GzDecoder::new(*builtin)
            .read_to_end(&mut data)
            .is_ok()
        {
            let _ = parse(&data, i, &mut c);
        }
    }
    c
}
static SNAPSHOT: OnceLock<RwLock<Arc<Catalog>>> = OnceLock::new();
fn slot() -> &'static RwLock<Arc<Catalog>> {
    SNAPSHOT.get_or_init(|| RwLock::new(Arc::new(load(directory().as_deref()))))
}
pub fn snapshot() -> Arc<Catalog> {
    slot().read().unwrap_or_else(|e| e.into_inner()).clone()
}
fn directory() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let runtime = miaominal_paths::initialization_outcome().ok()?;
    Some(
        runtime
            .cache_dir()
            .map(PathBuf::from)
            .unwrap_or_else(|| runtime.active_data_dir().join("cache"))
            .join("models"),
    )
}
fn install(dir: &Path, i: usize, bytes: &[u8]) -> Result<()> {
    parse(bytes, i, &mut Catalog::default())?;
    let name = SOURCES[i].0;
    let file = dir.join(name);
    if fs::metadata(&file).is_ok_and(|m| m.len() <= MAX as u64)
        && let Ok(previous) = fs::read(&file)
        && parse(&previous, i, &mut Catalog::default()).is_ok()
    {
        write(dir.join(format!("{name}.bak")), previous)?;
    }
    write(file, bytes)
}
#[derive(Default, Clone, Copy, Serialize, Deserialize)]
struct Schedule {
    next: u64,
    failures: u32,
}
impl Schedule {
    fn record(&mut self, now: u64, ok: bool) {
        self.failures = if ok {
            0
        } else {
            self.failures.saturating_add(1).min(10)
        };
        self.next = now + if ok { 86400 } else { 60 << (self.failures - 1) };
    }
}
async fn refresh(client: &reqwest::Client, dir: &Path, index: usize) -> Result<()> {
    let mut response = client
        .get(SOURCES[index].1)
        .send()
        .await?
        .error_for_status()?;
    let mut data = Vec::new();
    while let Some(part) = response.chunk().await? {
        ensure!(data.len() + part.len() <= MAX, "catalog too large");
        data.extend_from_slice(&part);
    }
    let path = dir.to_owned();
    tokio::task::spawn_blocking(move || install(&path, index, &data)).await??;
    Ok(())
}
pub fn start(runtime: &tokio::runtime::Handle) {
    static STARTED: OnceLock<()> = OnceLock::new();
    let Some(dir) = directory() else { return };
    if STARTED.set(()).is_err() {
        return;
    }
    runtime.spawn(async move {
        let _ = tokio::task::spawn_blocking(snapshot).await;
        let Ok(client) = reqwest::Client::builder()
            .timeout(Duration::from_secs(45))
            .redirect(reqwest::redirect::Policy::none())
            .build()
        else {
            return;
        };
        let _ = fs::create_dir_all(&dir);
        let file = dir.join("metadata.json");
        let mut schedules: [Schedule; 2] = fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        loop {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            for (index, schedule) in schedules.iter_mut().enumerate() {
                if schedule.next > now && schedule.next <= now + 86400 {
                    continue;
                }
                let ok = refresh(&client, &dir, index).await.is_ok();
                let completed = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                schedule.record(completed, ok);
                if ok {
                    let path = dir.clone();
                    if let Ok(c) = tokio::task::spawn_blocking(move || load(Some(&path))).await {
                        *slot().write().unwrap_or_else(|e| e.into_inner()) = Arc::new(c);
                    }
                }
            }
            if let Ok(bytes) = serde_json::to_vec(&schedules) {
                let metadata_file = file.clone();
                let _ = tokio::task::spawn_blocking(move || write(&metadata_file, bytes)).await;
            }
            let after = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let delay = schedules
                .iter()
                .map(|s| s.next.saturating_sub(after))
                .min()
                .unwrap_or(60)
                .max(1);
            tokio::time::sleep(Duration::from_secs(delay)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_catalog_and_isolated_recovery() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let offline = load(Some(dir));
        assert_eq!(offline.providers["openai"]["gpt-5.4"].input, Some(922000));
        assert_eq!(offline.canonical["openai/gpt-5.4"].context, Some(1050000));
        let valid = br#"{"p":{"models":{"A":{"id":"A","limit":{"output":300}},"B":null}}}"#;
        install(dir, 0, valid).unwrap();
        install(dir, 0, valid).unwrap();
        assert!(install(dir, 0, b"{}").is_err());
        fs::write(dir.join("providers.json"), "broken").unwrap();
        let c = load(Some(dir));
        assert_eq!(c.providers["p"]["A"].output, Some(300));
        assert!(!c.canonical.is_empty());
    }
    #[test]
    fn retries_independently() {
        let mut s = Schedule::default();
        s.record(0, false);
        assert_eq!(s.next, 60);
        s.record(60, false);
        assert_eq!(s.next, 180);
        s.record(180, true);
        assert_eq!(s.next, 86580);
    }
    #[test]
    fn failed_parse_does_not_pollute_endpoints_and_empty_efforts_are_ignored() {
        let mut c = Catalog::default();
        assert!(
            parse(
                br#"{"bad":{"api":"https://example.com/v1","models":{}}}"#,
                0,
                &mut c
            )
            .is_err()
        );
        assert!(c.endpoints.is_empty());
        let meta = Metadata::parse(&serde_json::json!({
            "capabilities": { "effort": { "supported": true } },
            "reasoning_options": [{ "type": "effort", "values": [] }]
        }));
        assert_eq!(meta.efforts, None);
    }
}
