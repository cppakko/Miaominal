//! Explicit provider operations. Dropping any future cancels all its HTTP requests.
use super::*;
use crate::catalog::{Metadata, string};
use anyhow::{Result, bail, ensure};
use futures::{StreamExt, stream};
use miaominal_settings::AiProviderConfig as Provider;
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detection {
    OpenAi,
    Anthropic,
    Both,
    Unknown,
    Authentication,
    Network,
}

pub fn endpoint(base: &str, protocol: WireProtocol, route: &str) -> String {
    let base = http::trim_base_url(base);
    if protocol == WireProtocol::Anthropic && !base.ends_with("/v1") {
        format!("{base}/v1/{route}")
    } else {
        format!("{base}/{route}")
    }
}
pub(super) fn authenticate(
    mut request: reqwest::RequestBuilder,
    protocol: WireProtocol,
    key: &str,
) -> reqwest::RequestBuilder {
    let key = key.trim();
    if protocol == WireProtocol::Anthropic {
        request = request.header("anthropic-version", "2023-06-01");
        if !key.is_empty() {
            request = request.header("x-api-key", key);
        }
    } else if !key.is_empty() {
        request = request.bearer_auth(key);
    }
    request
}

fn rows(v: &Value) -> Option<&Vec<Value>> {
    v["data"]
        .as_array()
        .or_else(|| v["models"].as_array())
        .or_else(|| v.as_array())
}
fn parse(v: &Value) -> Result<Vec<(String, Metadata)>> {
    let Some(array) = rows(v) else {
        bail!("Expected a model list")
    };
    Ok(array
        .iter()
        .filter_map(|m| {
            let id = string(m)
                .or_else(|| string(&m["id"]))
                .or_else(|| string(&m["name"]))?;
            Some((id, Metadata::parse(m)))
        })
        .collect())
}
fn redact_echo(value: &mut Value, key: &str) {
    match value {
        Value::String(s) if s == key || (key.len() >= 8 && s.contains(key)) => *value = Value::Null,
        Value::Array(items) => items.iter_mut().for_each(|v| redact_echo(v, key)),
        Value::Object(items) => items.values_mut().for_each(|v| redact_echo(v, key)),
        _ => {}
    }
}
async fn page(
    client: &reqwest::Client,
    base: &str,
    protocol: WireProtocol,
    key: &str,
    after: Option<&str>,
) -> Result<(u16, Value)> {
    ensure!(valid_provider_base_url(base), "Invalid base URL");
    let mut request = authenticate(
        client.get(endpoint(base, protocol, "models")),
        protocol,
        key,
    )
    .timeout(Duration::from_secs(15));
    if let Some(cursor) = after {
        request = request.query(&[(
            if protocol == WireProtocol::Anthropic {
                "after_id"
            } else {
                "after"
            },
            cursor,
        )]);
    }
    let mut response = request.send().await.map_err(|e| e.without_url())?;
    let status = response.status();
    if !status.is_success() {
        return Ok((status.as_u16(), Value::Null));
    }
    let mut data = Vec::new();
    while let Some(part) = response.chunk().await.map_err(|e| e.without_url())? {
        ensure!(
            data.len() + part.len() <= 16 * 1024 * 1024,
            "Model list is too large"
        );
        data.extend_from_slice(&part);
    }
    // Do not import credentials echoed by a broken gateway into a model ID or cache.
    let mut value = serde_json::from_slice(&data).unwrap_or(Value::Null);
    if !key.trim().is_empty() {
        redact_echo(&mut value, key.trim());
    }
    Ok((status.as_u16(), value))
}

pub async fn detect_protocol(p: &Provider, key: &str) -> Result<Detection> {
    let base = effective_base_url(p);
    ensure!(valid_provider_base_url(base), "Invalid base URL");
    let client = http::build_client()?;
    let (a, b) = tokio::join!(
        page(&client, base, WireProtocol::OpenAiChat, key, None),
        page(&client, base, WireProtocol::Anthropic, key, None)
    );
    let open = a.as_ref().is_ok_and(|(_, v)| {
        rows(v).is_some_and(|r| {
            v["object"] == "list"
                || r.iter()
                    .any(|m| m["object"] == "model" || m["owned_by"].is_string())
        })
    });
    let anthropic = b.as_ref().is_ok_and(|(_, v)| {
        rows(v).is_some_and(|r| {
            v.get("first_id").is_some()
                || r.iter()
                    .any(|m| m["type"] == "model" && m["display_name"].is_string())
        })
    });
    Ok(match (open, anthropic) {
        (true, true) => Detection::Both,
        (true, false) => Detection::OpenAi,
        (false, true) => Detection::Anthropic,
        _ if [&a, &b]
            .iter()
            .any(|v| v.as_ref().is_ok_and(|(_, v)| rows(v).is_some())) =>
        {
            Detection::Unknown
        }
        _ if matches!(a, Ok((401 | 403, _))) || matches!(b, Ok((401 | 403, _))) => {
            Detection::Authentication
        }
        _ if a.is_err() || b.is_err() => Detection::Network,
        _ => Detection::Unknown,
    })
}
#[derive(Debug)]
pub struct Discovered {
    pub ids: Vec<String>,
    pub records: HashMap<String, Metadata>,
}
pub async fn fetch_models(p: &Provider, key: &str) -> Result<Discovered> {
    let base = effective_base_url(p);
    let client = http::build_client()?;
    let mut records = HashMap::new();
    let mut ids = Vec::new();
    let mut cursors = HashSet::new();
    let mut after = None;
    for _ in 0..100 {
        let (status, v) = page(&client, base, p.protocol, key, after.as_deref()).await?;
        ensure!((200..300).contains(&status), "HTTP {status}");
        let list = parse(&v)?;
        let next = string(&v["last_id"]).or_else(|| list.last().map(|(id, _)| id.clone()));
        for (id, record) in list {
            if !records.contains_key(&id) {
                ids.push(id.clone());
                records.insert(id, record);
            }
        }
        ensure!(ids.len() <= 50000, "Too many models");
        if v["has_more"] != true {
            return Ok(Discovered { ids, records });
        }
        let Some(next) = next else {
            bail!("Missing model cursor")
        };
        ensure!(cursors.insert(next.clone()), "Repeated model cursor");
        after = Some(next);
    }
    bail!("Too many pages")
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestStatus {
    Waiting,
    Running,
    Success(u128),
    Failed(String),
    Cancelled,
}
pub async fn test_model(p: &Provider, key: &str, id: &str) -> Result<u128> {
    let mut selected = p.clone();
    ensure!(selected.select_model(id), "Model missing");
    selected.reasoning_effort = Default::default();
    let mut profile = ModelProfile::from_provider(&selected, key.to_owned())?;
    let probe_limit = if profile
        .resolved
        .as_ref()
        .is_some_and(|r| r.reasoning.control.is_some())
    {
        64
    } else {
        16
    };
    profile.max_tokens = Some(profile.max_tokens.unwrap_or(probe_limit).min(probe_limit));
    let client = client_for(profile)?;
    let start = Instant::now();
    let first_response = async {
        let request = ModelRequest {
            system: String::new(),
            messages: vec![WireMessage::User(vec![UserPart::Text("ping".into())])],
            tools: Vec::new(),
        };
        let mut stream = client.stream(request).await?;
        while let Some(event) = stream.next().await {
            match event? {
                ModelEvent::TextDelta(s) | ModelEvent::ReasoningDelta(s) if !s.is_empty() => {
                    return Ok(start.elapsed().as_millis());
                }
                _ => {}
            }
        }
        bail!("No model content in response")
    };
    tokio::time::timeout(Duration::from_secs(15), first_response)
        .await
        .map_err(|_| anyhow::anyhow!("Timed out after 15s"))?
}
pub async fn test_all_models(
    p: &Provider,
    key: &str,
    ids: Vec<String>,
    progress: impl Fn(String, TestStatus) + Sync,
) {
    let progress = &progress;
    stream::iter(ids)
        .map(|id| async move {
            progress(id.clone(), TestStatus::Running);
            let status = match test_model(p, key, &id).await {
                Ok(ms) => TestStatus::Success(ms),
                Err(e) => TestStatus::Failed(e.to_string()),
            };
            progress(id, status);
        })
        .buffer_unordered(3)
        .collect::<Vec<_>>()
        .await;
}
#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    async fn mock(replies: Vec<&'static str>) -> (Provider, tokio::task::JoinHandle<Vec<String>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut p = Provider::new(AiProviderKind::Custom);
        p.base_url = format!("http://{}/openai/v1", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let mut requests = vec![];
            for reply in replies {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut data = vec![0; 16384];
                let mut n = 0;
                loop {
                    let read = socket.read(&mut data[n..]).await.unwrap();
                    assert_ne!(read, 0);
                    n += read;
                    let request = String::from_utf8_lossy(&data[..n]);
                    if let Some((headers, body)) = request.split_once("\r\n\r\n") {
                        let len = headers
                            .lines()
                            .filter_map(|line| line.split_once(':'))
                            .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                            .map(|(_, v)| v.trim().parse::<usize>().unwrap())
                            .unwrap_or(0);
                        if body.len() >= len {
                            requests.push(request.into_owned());
                            break;
                        }
                    }
                }
                socket
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                            reply.len(),
                            reply
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();
            }
            requests
        });
        (p, task)
    }
    #[tokio::test]
    async fn mixed_pages_and_auth() {
        for protocol in [WireProtocol::OpenAiChat, WireProtocol::Anthropic] {
            let (mut p, task) = mock(vec![
                r#"{"data":[{"id":"A","vision":false},"",null],"has_more":true}"#,
                r#"{"models":["A",{"name":"Q/B"}]}"#,
            ])
            .await;
            p.protocol = protocol;
            let list = fetch_models(&p, "dummy").await.unwrap();
            assert_eq!(list.ids, ["A", "Q/B"]);
            assert_eq!(list.records["A"].vision, Some(false));
            let requests = task.await.unwrap();
            let second = requests[1].to_lowercase();
            assert!(second.contains(if protocol == WireProtocol::Anthropic {
                "after_id=a"
            } else {
                "after=a"
            }));
            assert!(second.contains(if protocol == WireProtocol::Anthropic {
                "x-api-key: dummy"
            } else {
                "authorization: bearer dummy"
            }));
        }
    }
    #[tokio::test]
    async fn ambiguous_success_is_not_detection() {
        let (p, task) = mock(vec![r#"["a"]"#, r#"{"data":["a"]}"#]).await;
        assert_eq!(detect_protocol(&p, "").await.unwrap(), Detection::Unknown);
        assert!(task.await.unwrap().iter().all(|s| s.starts_with("GET ")));
    }
    #[tokio::test]
    async fn anthropic_detection_discovery_and_real_messages_transport() {
        let listing = r#"{"first_id":"Case/One","data":[{"id":"Case/One","display_name":"Alias","type":"model","max_input_tokens":90000,"max_tokens":8000,"capabilities":{"image_input":{"supported":true}}}]}"#;
        let (mut p,task)=mock(vec![listing,listing,listing,"data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"pong\"}}\n\n"]).await;
        let key = "dummy-key";
        assert_eq!(
            detect_protocol(&p, key).await.unwrap(),
            Detection::Anthropic
        );
        p.set_protocol(WireProtocol::Anthropic);
        let list = fetch_models(&p, key).await.unwrap();
        crate::catalog::resolver::remember(&p, list.records);
        p.models.push(miaominal_settings::AiModelConfig {
            id: list.ids[0].clone(),
            system_prompt: Some("private-instructions".into()),
            ..Default::default()
        });
        let model = crate::catalog::resolver::resolve_model(&p, &p.models[0]);
        assert!(model.vision);
        assert_eq!(model.max_input_tokens, Some(90000));
        assert_eq!(model.max_output_tokens, Some(8000));
        test_model(&p, key, &model.id).await.unwrap();
        let requests = task.await.unwrap();
        assert!(
            requests[..3]
                .iter()
                .all(|r| r.starts_with("GET /openai/v1/models "))
        );
        let (headers, body) = requests[3].split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("POST /openai/v1/messages "));
        assert!(headers.to_lowercase().contains("x-api-key: dummy-key"));
        let payload: Value = serde_json::from_str(body).unwrap();
        assert_eq!(payload["model"], "Case/One");
        assert_eq!(payload["max_tokens"], 16);
        assert!(payload.get("system").is_none() && payload.get("tools").is_none());
    }
    #[tokio::test]
    async fn strict_batch_bound_and_cancellation() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut p = Provider::new(AiProviderKind::Custom);
        p.base_url = format!("http://{}", listener.local_addr().unwrap());
        p.models = (0..5)
            .map(|i| miaominal_settings::AiModelConfig {
                id: format!("m{i}"),
                ..Default::default()
            })
            .collect();
        let task = tokio::spawn(async move {
            let ids = p.model_ids().map(String::from).collect();
            test_all_models(&p, "", ids, |_, _| {}).await;
        });
        let mut sockets = Vec::new();
        for _ in 0..3 {
            let (socket, _) = tokio::time::timeout(Duration::from_secs(8), listener.accept())
                .await
                .unwrap()
                .unwrap();
            sockets.push(socket);
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err()
        );
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        for mut socket in sockets {
            let mut data = Vec::new();
            let _ = tokio::time::timeout(Duration::from_secs(2), socket.read_to_end(&mut data))
                .await
                .expect("client closed after cancellation");
        }
    }
    #[tokio::test]
    async fn discovery_preserves_case_drops_echoes_and_rejects_stale_pages() {
        let (p, task) = mock(vec![r#"["A","a","fake-secret","A",{}]"#]).await;
        assert_eq!(
            fetch_models(&p, "fake-secret").await.unwrap().ids,
            ["A", "a"]
        );
        task.await.unwrap();
        let (p, task) = mock(vec![r#"{"data":["a"],"has_more":true}"#; 2]).await;
        assert!(
            fetch_models(&p, "")
                .await
                .unwrap_err()
                .to_string()
                .contains("Repeated")
        );
        task.await.unwrap();
    }
    #[tokio::test]
    async fn test_needs_content() {
        let (mut p, task) = mock(vec![
            "data: [DONE]\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"pong\"}}]}\n\n",
        ])
        .await;
        p.model = "a".into();
        assert!(test_model(&p, "", "a").await.is_err());
        assert!(test_model(&p, "", "a").await.is_ok());
        let requests = task.await.unwrap();
        assert!(
            requests
                .iter()
                .all(|r| r.starts_with("POST /openai/v1/chat/completions")
                    && !r.contains("\"tools\""))
        );
    }
}
