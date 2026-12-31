//! Resolve metadata without changing the ID used on the wire.
use super::*;
use crate::model::{self, AgentReasoningSupport};
use miaominal_settings::{
    AiModelConfig as Model, AiProtocol, AiProviderConfig as Provider, ReasoningLevel as Level,
};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    User,
    Discovery,
    ProviderCatalog,
    Original,
    Builtin,
    Fallback,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Effort,
    Budget(u64),
    Toggle,
}
#[derive(Debug, Clone, Default)]
pub struct ReasoningCapabilities {
    pub control: Option<Control>,
    pub levels: Vec<Level>,
    pub supports_none: bool,
}
impl ReasoningCapabilities {
    pub fn accepts(&self, level: Level) -> bool {
        if level == Level::Off {
            self.supports_none
        } else {
            self.levels.contains(&level)
        }
    }
}
#[derive(Debug, Clone)]
pub struct ResolvedModel {
    pub id: String,
    pub display_name: String,
    pub context_window: u64,
    pub max_input_tokens: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub vision: bool,
    pub tool_call: Option<bool>,
    pub interleaved: bool,
    pub reasoning: ReasoningCapabilities,
    pub system_prompt: Option<String>,
    pub sources: HashMap<&'static str, Source>,
    pub suggestions: Vec<String>,
}

#[derive(Default)]
struct Match<'a> {
    api: Option<&'a Metadata>,
    original: Option<&'a Metadata>,
    suggestions: Vec<String>,
}
pub struct ModelMatcher<'a>(pub &'a Catalog);
impl<'a> ModelMatcher<'a> {
    fn exact(&self, provider: Option<&str>, id: &str) -> Match<'a> {
        let c = self.0;
        let direct = provider
            .and_then(|p| c.providers.get(p)?.get(id))
            .map(Arc::as_ref);
        let canonical = direct
            .and_then(|m| m.canonical.as_deref())
            .or_else(|| c.canonical.get_key_value(id).map(|(k, _)| k.as_str()))
            .or_else(|| match c.originals.get(id)?.as_slice() {
                [only] => Some(only.as_str()),
                _ => None,
            });
        let original = canonical
            .and_then(|key| c.canonical.get(key))
            .map(Arc::as_ref);
        // Only the original lab can supply additional controls for a canonical
        // match. Never borrow the limits of an arbitrary relay.
        let native = canonical
            .and_then(|key| {
                let (lab, model) = key.split_once('/')?;
                c.providers.get(lab)?.get(model)
            })
            .map(Arc::as_ref);
        let candidates = c.ids.get(id);
        let unique = candidates.and_then(|v| match v.as_slice() {
            [(_, m)] => Some(m.as_ref()),
            _ => None,
        });
        let api = direct
            .or(native)
            .or_else(|| if original.is_none() { unique } else { None });
        let mut suggestions = Vec::new();
        if api.is_none() && original.is_none() {
            if let Some(list) = candidates {
                suggestions.extend(list.iter().map(|(key, _)| format!("{key}/{id}")));
            }
            if let Some(list) = c.originals.get(id) {
                suggestions.extend(list.iter().cloned());
            }
        }
        Match {
            api,
            original,
            suggestions,
        }
    }
    fn find(&self, p: &Provider, id: &str) -> Match<'a> {
        let c = self.0;
        let endpoint = model::effective_base_url(p);
        let provider = match endpoint {
            "https://api.openai.com/v1" => Some("openai"),
            "https://api.anthropic.com" | "https://api.anthropic.com/v1" => Some("anthropic"),
            "https://generativelanguage.googleapis.com/v1beta/openai" => Some("google"),
            "https://api.mistral.ai/v1" => Some("mistral"),
            "https://api.x.ai/v1" => Some("xai"),
            "https://api.together.xyz/v1" => Some("togetherai"),
            "https://api.cohere.ai/compatibility/v1" => Some("cohere"),
            _ => c
                .endpoints
                .get(endpoint)
                .and_then(|keys| match keys.as_slice() {
                    [k] => Some(k.as_str()),
                    _ => None,
                }),
        };
        let mut matched = self.exact(provider, id);
        if matched.api.is_some() || matched.original.is_some() {
            return matched;
        }
        if matched.suggestions.is_empty() {
            if let Some((base, date)) = id
                .len()
                .checked_sub(10)
                .and_then(|i| id.split_at_checked(i))
                && let Some(base) = base.strip_suffix('-')
                && date.as_bytes().get(4) == Some(&b'-')
                && date.as_bytes().get(7) == Some(&b'-')
            {
                let candidate = self.exact(provider, base);
                if candidate
                    .original
                    .or(candidate.api)
                    .and_then(|m| m.release.as_deref())
                    == Some(date)
                {
                    return candidate;
                }
            }
            if let Some(tail) = id.rsplit_once('/').map(|(_, s)| s)
                && let Some(options) = c.originals.get(tail)
            {
                matched.suggestions.extend(options.iter().cloned());
            }
            let lower = id.to_ascii_lowercase();
            for (family, ids) in &c.families {
                if family.len() >= 3 && lower.contains(&family.to_ascii_lowercase()) {
                    matched.suggestions.extend(ids.iter().cloned());
                }
            }
        }
        matched.suggestions.sort();
        matched.suggestions.dedup();
        matched.suggestions.truncate(8);
        matched
    }
}

type Discovery = HashMap<String, Metadata>;
static LOCAL: OnceLock<RwLock<HashMap<String, Discovery>>> = OnceLock::new();
fn local() -> &'static RwLock<HashMap<String, Discovery>> {
    LOCAL.get_or_init(Default::default)
}
fn key(p: &Provider) -> String {
    let hash = Sha256::digest(
        format!(
            "{}\0{:?}\0{}",
            p.id,
            p.protocol,
            model::effective_base_url(p)
        )
        .as_bytes(),
    );
    format!(
        "discovery-{}.json",
        hash.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}
fn load_local(key: &str) -> Discovery {
    if cfg!(test) {
        return HashMap::new();
    }
    directory()
        .and_then(|d| fs::read(d.join(key)).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}
pub fn remember(p: &Provider, models: Discovery) {
    let k = key(p);
    let loaded = if !local()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .contains_key(&k)
    {
        Some(load_local(&k))
    } else {
        None
    };
    let serialized = {
        let mut cache = local().write().unwrap_or_else(|e| e.into_inner());
        let records = cache
            .entry(k.clone())
            .or_insert_with(|| loaded.unwrap_or_default());
        records.extend(models);
        (!cfg!(test))
            .then(|| serde_json::to_vec(records).ok())
            .flatten()
    };
    if let (Some(dir), Some(bytes)) = (directory(), serialized) {
        let _ = fs::create_dir_all(&dir);
        let _ = write(dir.join(k), bytes);
    }
}
pub fn resolve_model(p: &Provider, m: &Model) -> ResolvedModel {
    let k = key(p);
    if !local()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .contains_key(&k)
    {
        let loaded = load_local(&k);
        local()
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .entry(k.clone())
            .or_insert(loaded);
    }
    let data = local()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&k)
        .and_then(|v| v.get(&m.id))
        .cloned();
    resolve(&snapshot(), p, m, data.as_ref())
}
fn resolve(c: &Catalog, p: &Provider, m: &Model, discovered: Option<&Metadata>) -> ResolvedModel {
    use Source::*;
    let matcher = ModelMatcher(c);
    let mut matched = matcher.find(p, &m.id);
    if let Some(canonical) = discovered.and_then(|m| m.canonical.as_deref())
        && c.canonical.contains_key(canonical)
    {
        let lab = matcher.exact(None, canonical);
        matched.original = lab.original;
        matched.api = lab.api;
        matched.suggestions.clear();
    }
    let mut sources = HashMap::new();
    let user = Metadata {
        name: m
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        context: m.context_window,
        output: m.max_tokens,
        vision: m.vision,
        ..Default::default()
    };
    let system_prompt = m
        .system_prompt
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned);
    let lower = m.id.to_ascii_lowercase();
    let legacy = if matched.suggestions.is_empty() {
        Metadata {
            context: Some(model::default_context_window(&lower)).filter(|n| *n != 128000),
            vision: model::supports_vision(p.kind, &lower).then_some(true),
            ..Default::default()
        }
    } else {
        Metadata::default()
    };
    let layers = [
        (User, Some(&user)),
        (Discovery, discovered),
        (ProviderCatalog, matched.api),
        (Original, matched.original),
        (Builtin, Some(&legacy)),
    ];
    macro_rules! field {
        ($key:literal,$f:ident) => {{
            let value = layers
                .iter()
                .find_map(|(src, layer)| layer.and_then(|v| v.$f.clone()).map(|v| (*src, v)));
            sources.insert($key, value.as_ref().map_or(Fallback, |v| v.0));
            value.map(|(_, v)| v)
        }};
    }
    let mut reasoning = ReasoningCapabilities::default();
    let mut source = Fallback;
    for (src, layer) in layers {
        let Some(info) = layer else { continue };
        if info.reasoning == Some(false) {
            source = src;
            break;
        }
        if let Some(efforts) = info.efforts.as_ref().filter(|e| !e.is_empty()) {
            let levels: Vec<Level> = Level::LEVELS
                .into_iter()
                .filter(|l| efforts.iter().any(|v| v == l.value()))
                .collect();
            let supports_none = efforts.iter().any(|s| s == "none") || info.toggle == Some(true);
            if !levels.is_empty() || supports_none {
                reasoning.control = Some(Control::Effort);
                reasoning.levels = levels;
                reasoning.supports_none = supports_none;
            } else {
                continue;
            }
        } else if let Some(min) = info.budget_min {
            reasoning.control = Some(Control::Budget(min));
            reasoning.levels = Level::LEVELS.to_vec();
            reasoning.supports_none = info.toggle == Some(true);
        } else if info.toggle == Some(true) {
            reasoning.control = Some(Control::Toggle);
            reasoning.levels = vec![Level::Medium];
            reasoning.supports_none = true;
        } else {
            continue;
        }
        source = src;
        break;
    }
    if source == Fallback
        && matched.suggestions.is_empty()
        && model::agent_reasoning_support(p.kind, &m.id) == AgentReasoningSupport::Supported
    {
        source = Builtin;
        reasoning.levels = Level::LEVELS[..3].to_vec();
        reasoning.control = Some(
            if p.protocol == AiProtocol::Anthropic && model::uses_thinking_budget(&lower) {
                Control::Budget(1024)
            } else {
                Control::Effort
            },
        );
    }
    if let Some(levels) = &m.reasoning_levels {
        reasoning.levels = levels
            .iter()
            .copied()
            .filter(|l| *l != Level::Off)
            .collect();
        if levels.is_empty() {
            reasoning = Default::default()
        } else {
            reasoning.control.get_or_insert(Control::Effort);
        }
        source = User;
    }
    sources.insert("reasoning", source);
    sources.insert(
        "system_prompt",
        if system_prompt.is_some() {
            User
        } else {
            Fallback
        },
    );
    ResolvedModel {
        id: m.id.clone(),
        display_name: field!("display_name", name).unwrap_or_else(|| m.id.clone()),
        context_window: field!("context_window", context).unwrap_or(128000),
        max_input_tokens: field!("max_input_tokens", input),
        max_output_tokens: field!("max_output_tokens", output),
        vision: field!("vision", vision).unwrap_or(false),
        tool_call: field!("tool_call", tools),
        interleaved: field!("interleaved", interleaved).unwrap_or(false),
        reasoning,
        system_prompt,
        sources,
        suggestions: matched.suggestions,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use miaominal_settings::AiProviderKind;
    #[test]
    fn merge_and_reset() {
        let c = load(None);
        let p = Provider::new(AiProviderKind::Custom);
        let mut m = Model {
            id: "gpt-5.4".into(),
            max_tokens: Some(32000),
            vision: Some(false),
            ..Default::default()
        };
        let info = Metadata {
            context: Some(900000),
            ..Default::default()
        };
        let result = resolve(&c, &p, &m, Some(&info));
        assert_eq!(result.max_output_tokens, Some(32000));
        assert_eq!(result.context_window, 900000);
        assert!(!result.vision);
        assert_eq!(result.reasoning.levels.len(), 4);
        assert!(result.reasoning.supports_none);
        m.vision = None;
        m.max_tokens = None;
        m.id.push_str("-2026-03-05");
        let r = resolve(&c, &p, &m, None);
        assert_eq!(r.id, m.id);
        assert!(r.vision);
        assert_eq!(r.max_output_tokens, Some(128000));
        assert_eq!(r.max_input_tokens, Some(922000));
    }
    #[test]
    fn explicit_canonical_and_ambiguous_channel_preserve_raw_id() {
        let mut c = Catalog::default();
        parse(
            br#"{"lab/a":{"id":"lab/a","limit":{"context":99000},"family":"alpha"}}"#,
            1,
            &mut c,
        )
        .unwrap();
        let p = Provider::custom(AiProtocol::OpenAiChat);
        let m = Model {
            id: "mirror/a".into(),
            ..Default::default()
        };
        let unresolved = resolve(&c, &p, &m, None);
        assert_eq!(unresolved.suggestions, vec!["lab/a"]);
        assert_eq!(unresolved.context_window, 128000);
        let info = Metadata {
            canonical: Some("lab/a".into()),
            ..Default::default()
        };
        let r = resolve(&c, &p, &m, Some(&info));
        assert_eq!(r.context_window, 99000);
        assert_eq!(r.id, "mirror/a");
    }
    #[test]
    fn ambiguous_and_unknown() {
        let mut c = Catalog::default();
        parse(br#"{"a":{"models":{"x":{"id":"x","vision":true}}},"b":{"models":{"x":{"id":"x","vision":false}}}}"#,0,&mut c).unwrap();
        let mut p = Provider::new(AiProviderKind::Custom);
        let mut m = Model {
            id: "x".into(),
            ..Default::default()
        };
        let r = resolve(&c, &p, &m, None);
        assert!(!r.vision);
        assert_eq!(r.suggestions.len(), 2);
        m.id = "As6.3".into();
        let r = resolve(
            &c,
            &p,
            &m,
            Some(&Metadata {
                reasoning: Some(true),
                ..Default::default()
            }),
        );
        assert_eq!(r.context_window, 128000);
        assert!(r.reasoning.levels.is_empty());
        let old = key(&p);
        p.protocol = AiProtocol::Anthropic;
        assert_ne!(old, key(&p));
    }
    #[test]
    fn preset_empty_base_url_matches_default_endpoint_and_toggle_supports_none() {
        let c = load(None);
        let mut empty_base = Provider::new(AiProviderKind::Anthropic);
        let mut explicit_base = empty_base.clone();
        explicit_base.base_url = "https://api.anthropic.com".into();
        assert_eq!(key(&empty_base), key(&explicit_base));

        let model = Model {
            id: "claude-sonnet-4-6".into(),
            display_name: Some("   ".into()),
            system_prompt: Some("  ".into()),
            ..Default::default()
        };
        let resolved = resolve(&c, &empty_base, &model, None);
        assert_eq!(resolved.sources["display_name"], Source::ProviderCatalog);
        assert_eq!(resolved.sources["system_prompt"], Source::Fallback);
        assert_eq!(resolved.system_prompt, None);
        assert!(resolved.reasoning.supports_none);
        assert!(resolved.reasoning.accepts(Level::Off));

        empty_base = Provider::new(AiProviderKind::Gemini);
        let gemini = resolve(
            &c,
            &empty_base,
            &Model {
                id: "gemini-2.5-pro".into(),
                ..Default::default()
            },
            None,
        );
        assert_eq!(gemini.sources["context_window"], Source::ProviderCatalog);
    }
}
