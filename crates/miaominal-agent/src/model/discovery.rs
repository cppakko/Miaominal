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
async fn page(
    base: &str,
    protocol: WireProtocol,
    key: &str,
    after: Option<&str>,
) -> Result<(u16, Value)> {
    ensure!(valid_provider_base_url(base), "Invalid base URL");
    let mut request = authenticate(
        http::build_client()?.get(endpoint(base, protocol, "models")),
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
    Ok((
        status.as_u16(),
        serde_json::from_slice(&data).unwrap_or(Value::Null),
    ))
}

pub async fn detect_protocol(p: &Provider, key: &str) -> Result<Detection> {
    ensure!(valid_provider_base_url(&p.base_url), "Invalid base URL");
    let (a, b) = tokio::join!(
        page(&p.base_url, WireProtocol::OpenAiChat, key, None),
        page(&p.base_url, WireProtocol::Anthropic, key, None)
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
    let mut records = HashMap::new();
    let mut ids = Vec::new();
    let mut cursors = HashSet::new();
    let mut after = None;
    for _ in 0..100 {
        let (status, v) = page(&p.base_url, p.protocol, key, after.as_deref()).await?;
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
    selected.max_tokens = Some(8);
    selected.reasoning_effort = Default::default();
    let client = client_for(ModelProfile::from_provider(&selected, key.to_owned())?)?;
    let start = Instant::now();
    tokio::time::timeout(Duration::from_secs(15),async{
 let mut stream=client.stream(ModelRequest{system:String::new(),messages:vec![WireMessage::User(vec![UserPart::Text("ping".into())])],tools:vec![]}).await?;
 while let Some(event)=stream.next().await {
 if matches!(event?,ModelEvent::TextDelta(ref s)|ModelEvent::ReasoningDelta(ref s) if !s.is_empty()){return Ok(start.elapsed().as_millis())}
 }
 bail!("No model content in response")
 }).await.map_err(|_|anyhow::anyhow!("Timed out after 15s"))?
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
                let n = socket.read(&mut data).await.unwrap();
                requests.push(String::from_utf8_lossy(&data[..n]).into_owned());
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
