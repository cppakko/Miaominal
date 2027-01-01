use anyhow::{Context, Result};
use base64::Engine as _;
use miaominal_agent::engine::TranscriptSink;
use miaominal_agent::transcript::{
    Item, item_to_record, items_from_legacy_records, items_from_records,
};
use miaominal_secrets::CredentialStore;
use miaominal_storage::chat_store::{
    ChatItemRecord, ChatMessageRecord, ChatSessionRecord, ChatStore, LoadedChatItem,
};

const CHAT_KEY_ACCOUNT: &str = "chat-db-key";
const CHAT_DB_FILE_NAME: &str = "chat_history.db";

/// Persists agent engine items for one conversation.
pub struct ChatTranscriptSink {
    service: std::sync::Mutex<ChatService>,
    session_id: String,
}

impl TranscriptSink for ChatTranscriptSink {
    fn replace_question(
        &self,
        item_id: &str,
        expected_tail: &str,
        replacement: &Item,
    ) -> std::result::Result<(), String> {
        let service = self
            .service
            .lock()
            .map_err(|_| "chat store lock poisoned")?;
        service
            .store
            .replace_question(
                &self.session_id,
                item_id,
                expected_tail,
                &item_to_record(replacement, 0),
                &service.key,
            )
            .map_err(|error| format!("{error:#}"))
    }

    fn append(&self, items: &[Item]) -> std::result::Result<(), String> {
        let service = self
            .service
            .lock()
            .map_err(|_| "chat store lock poisoned".to_string())?;
        service
            .append_transcript(&self.session_id, items)
            .map_err(|error| format!("{error:#}"))
    }
}

pub struct ChatService {
    store: ChatStore,
    key: [u8; 32],
    path: std::path::PathBuf,
}

impl ChatService {
    pub fn open_default() -> Result<Self> {
        Self::open(&CredentialStore::new_keyring(
            miaominal_secrets::APP_CREDENTIAL_SERVICE,
        ))
    }

    pub fn open(credentials: &CredentialStore) -> Result<Self> {
        let db_path = miaominal_paths::config_file(CHAT_DB_FILE_NAME)?;
        let key = load_or_create_key(credentials, &db_path)?;
        let store = ChatStore::open(&db_path)?;
        Ok(Self {
            store,
            key,
            path: db_path,
        })
    }

    /// Open a second connection to the same database (for use from the
    /// agent session task, which needs `Send + Sync` access).
    pub fn reopen(&self) -> Result<Self> {
        self.background_connection()()
    }

    /// Clone only the connection parameters on the foreground thread.
    pub fn background_connection(&self) -> impl FnOnce() -> Result<Self> + Send + 'static {
        let path = self.path.clone();
        let key = self.key;
        move || {
            Ok(Self {
                store: ChatStore::open(&path)?,
                key,
                path,
            })
        }
    }

    /// Load a conversation as transcript items. Pre-v2 sessions are
    /// migrated once (legacy rows stay in place for rollback); dangling
    /// tool calls left by a crash are repaired and the repairs persisted.
    pub fn load_transcript(&self, session_id: &str) -> Result<Vec<Item>> {
        match self.store.session_schema_version(session_id)? {
            None => Ok(Vec::new()),
            Some(version) if version < 2 => {
                let legacy = self.store.load_session_messages(session_id, &self.key)?;
                let items = items_from_legacy_records(legacy);
                let records: Vec<ChatItemRecord> = items
                    .iter()
                    .enumerate()
                    .map(|(seq, item)| item_to_record(item, seq as i64))
                    .collect();
                self.store.replace_items(session_id, &records, &self.key)?;
                Ok(items)
            }
            Some(_) => {
                let rows = self.store.load_items(session_id, &self.key)?;
                let (items, repairs) = items_from_records(rows);
                if !repairs.is_empty() {
                    self.append_transcript(session_id, &repairs)?;
                }
                Ok(items)
            }
        }
    }

    /// Append committed transcript items in order.
    pub fn append_transcript(&self, session_id: &str, items: &[Item]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        if self.store.session_schema_version(session_id)?.is_none() {
            let now = items.first().map(|item| item.created_at).unwrap_or(0);
            self.store.create_session_v2(session_id, now)?;
        }
        let next = self.store.max_item_seq(session_id)? + 1;
        let records: Vec<ChatItemRecord> = items
            .iter()
            .enumerate()
            .map(|(offset, item)| item_to_record(item, next + offset as i64))
            .collect();
        self.store.append_items(session_id, &records, &self.key)
    }

    /// A thread-safe sink that persists engine items for one session.
    pub fn transcript_sink(&self, session_id: &str) -> Result<ChatTranscriptSink> {
        Ok(ChatTranscriptSink {
            service: std::sync::Mutex::new(self.reopen()?),
            session_id: session_id.to_string(),
        })
    }

    pub fn delete_key(credentials: &CredentialStore) -> Result<()> {
        credentials.delete(CHAT_KEY_ACCOUNT)
    }

    pub fn create_session(&self, id: &str, now: i64) -> Result<()> {
        self.store.create_session(id, now)
    }

    pub fn update_session_title(&self, id: &str, title: &str) -> Result<()> {
        self.store.update_session_title(id, title)
    }

    pub fn list_sessions(&self) -> Result<Vec<ChatSessionRecord>> {
        self.store.list_sessions()
    }

    pub fn insert_message(&self, record: &ChatMessageRecord) -> Result<()> {
        self.store.insert_message(record, &self.key)
    }

    pub fn replace_session_messages(
        &self,
        session_id: &str,
        records: &[ChatMessageRecord],
    ) -> Result<()> {
        self.store
            .replace_session_messages(session_id, records, &self.key)
    }

    pub fn load_session_messages(&self, session_id: &str) -> Result<Vec<ChatMessageRecord>> {
        self.store.load_session_messages(session_id, &self.key)
    }

    pub fn delete_session(&self, id: &str) -> Result<()> {
        self.store.delete_session(id)
    }

    pub fn session_title(&self, id: &str) -> Result<Option<String>> {
        self.store.session_title(id)
    }

    pub fn session_schema_version(&self, id: &str) -> Result<Option<u32>> {
        self.store.session_schema_version(id)
    }

    pub fn create_session_v2(&self, id: &str, now: i64) -> Result<()> {
        self.store.create_session_v2(id, now)
    }

    pub fn append_items(&self, session_id: &str, items: &[ChatItemRecord]) -> Result<()> {
        self.store.append_items(session_id, items, &self.key)
    }

    pub fn replace_items(&self, session_id: &str, items: &[ChatItemRecord]) -> Result<()> {
        self.store.replace_items(session_id, items, &self.key)
    }

    pub fn load_items(&self, session_id: &str) -> Result<Vec<LoadedChatItem>> {
        self.store.load_items(session_id, &self.key)
    }

    pub fn max_item_seq(&self, session_id: &str) -> Result<i64> {
        self.store.max_item_seq(session_id)
    }

    pub fn save_model_selection(
        &self,
        id: &str,
        selection: &miaominal_settings::ModelSelection,
    ) -> Result<()> {
        self.set_session_field(id, "model_selection", serde_json::to_value(selection)?)
    }

    pub fn load_model_selection(
        &self,
        id: &str,
    ) -> Result<Option<miaominal_settings::ModelSelection>> {
        let Some(text) = self.load_session_config(id)? else {
            return Ok(None);
        };
        let value: serde_json::Value = serde_json::from_str(&text)?;
        Ok(value
            .get("model_selection")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?)
    }
    /// Branches use the same encrypted session storage as normal chat. IDs
    /// are global, so remap summaries and manual observations with the items.
    pub fn fork_session(
        &self,
        parent: &str,
        child: &str,
        boundary: &str,
        include: bool,
        now: i64,
    ) -> Result<()> {
        use miaominal_agent::transcript::{ItemKind, new_id};
        let mut items = self.load_transcript(parent)?;
        let at = items
            .iter()
            .position(|i| i.id == boundary)
            .context("branch message no longer available")?;
        let turn = items[at].turn_id.clone();
        if include {
            let end = items[at..].iter().take_while(|i| i.turn_id == turn).count();
            items.truncate(at + end);
        } else {
            items.truncate(items.iter().position(|i| i.turn_id == turn).unwrap_or(at));
        }
        let ids: std::collections::HashMap<_, _> = items
            .iter_mut()
            .map(|i| (std::mem::replace(&mut i.id, new_id()), i.id.clone()))
            .collect();
        for item in &mut items {
            if let ItemKind::Summary {
                first_item_id,
                last_item_id,
                ..
            } = &mut item.kind
            {
                *first_item_id = ids
                    .get(first_item_id)
                    .context("incomplete summary")?
                    .clone();
                *last_item_id = ids.get(last_item_id).context("incomplete summary")?.clone();
            }
            if let Some(link) = item.meta.as_mut().and_then(|m| m.manual_parent.as_mut()) {
                *link = ids.get(link).context("missing manual parent")?.clone();
            }
        }
        let title = self.session_title(parent)?.unwrap_or_default();
        let selection = self.load_model_selection(parent)?;
        self.create_session_v2(child, now)?;
        let result = (|| -> Result<()> {
            self.append_transcript(child, &items)?;
            // Localized branch markers belong to the view, not the editable title.
            self.update_session_title(child, &title)?;
            if let Some(selection) = selection {
                self.save_model_selection(child, &selection)?;
            }
            self.set_session_field(
                child,
                "branch",
                serde_json::json!({"parent":parent,"item":boundary}),
            )?;
            Ok(())
        })();
        if result.is_err() {
            let _ = self.delete_session(child);
        }
        result
    }

    /// Merge desktop-only metadata into the encrypted session configuration.
    pub fn set_session_field(&self, id: &str, key: &str, value: serde_json::Value) -> Result<()> {
        self.store.update_session_config(id, &self.key, |current| {
            let mut config: serde_json::Map<String, serde_json::Value> = current
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default();
            config.insert(key.into(), value);
            Ok(serde_json::to_string(&config)?)
        })
    }

    pub fn save_session_config(&self, session_id: &str, config: &str) -> Result<()> {
        self.store
            .save_session_config(session_id, config, &self.key)
    }

    pub fn load_session_config(&self, session_id: &str) -> Result<Option<String>> {
        self.store.load_session_config(session_id, &self.key)
    }
}

fn load_or_create_key(
    credentials: &CredentialStore,
    db_path: &std::path::Path,
) -> Result<[u8; 32]> {
    if let Some(encoded) = credentials.get(CHAT_KEY_ACCOUNT)? {
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .context("failed to decode chat database key")?;
        let key: [u8; 32] = decoded
            .try_into()
            .map_err(|_| anyhow::anyhow!("chat database key must be 32 bytes"))?;
        return Ok(key);
    }

    if db_path.metadata().is_ok_and(|metadata| metadata.len() > 0) {
        anyhow::bail!(
            "chat database {} exists but its encryption key is unavailable",
            db_path.display()
        );
    }
    let key: [u8; 32] = rand::random();
    let encoded = base64::engine::general_purpose::STANDARD.encode(key);
    credentials
        .set(CHAT_KEY_ACCOUNT, &encoded)
        .context("failed to store chat database key")?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use miaominal_secrets::credential_backend::CredentialBackend;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct MemoryBackend(Arc<Mutex<HashMap<String, String>>>);

    impl CredentialBackend for MemoryBackend {
        fn name(&self) -> &'static str {
            "memory"
        }

        fn get(&self, _service: &str, account: &str) -> Result<Option<String>> {
            Ok(self.0.lock().unwrap().get(account).cloned())
        }

        fn set(&self, _service: &str, account: &str, value: &str) -> Result<()> {
            self.0
                .lock()
                .unwrap()
                .insert(account.to_string(), value.to_string());
            Ok(())
        }

        fn delete(&self, _service: &str, account: &str) -> Result<()> {
            self.0.lock().unwrap().remove(account);
            Ok(())
        }
    }

    fn memory_credentials() -> CredentialStore {
        CredentialStore::with_backend("test", MemoryBackend::default())
    }

    #[test]
    fn missing_key_is_rejected_for_existing_database() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("chat.db");
        std::fs::write(&database, b"existing database").unwrap();

        let error = load_or_create_key(&memory_credentials(), &database)
            .expect_err("existing database without key should be rejected");

        assert!(error.to_string().contains("encryption key is unavailable"));
    }

    #[test]
    fn new_database_gets_a_persisted_key() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("chat.db");
        let credentials = memory_credentials();

        let first = load_or_create_key(&credentials, &database).unwrap();
        let second = load_or_create_key(&credentials, &database).unwrap();

        assert_eq!(first, second);
    }

    #[test]
    fn concurrent_encrypted_recovery_fields_do_not_overwrite_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.db");
        let service = ChatService {
            store: ChatStore::open(&path).unwrap(),
            key: [9; 32],
            path,
        };
        service.create_session_v2("s", 1).unwrap();
        let open = service.background_connection();
        let saving = std::thread::spawn(move || {
            let db = open().unwrap();
            for i in 0..8 {
                db.set_session_field(
                    "s",
                    "pending_text",
                    serde_json::json!([format!("next-{i}")]),
                )
                .unwrap();
            }
        });
        for i in 0..8 {
            service
                .set_session_field("s", "draft", format!("draft-{i}").into())
                .unwrap();
        }
        saving.join().unwrap();
        let mut db = service.reopen().unwrap();
        let fields: serde_json::Value =
            serde_json::from_str(&db.load_session_config("s").unwrap().unwrap()).unwrap();
        assert_eq!(fields["draft"], "draft-7");
        assert_eq!(fields["pending_text"][0], "next-7");
        db.key = [0; 32];
        assert!(db.set_session_field("s", "draft", "bad".into()).is_err());
        assert!(
            service
                .load_session_config("s")
                .unwrap()
                .unwrap()
                .contains("draft-7")
        );
    }

    #[test]
    fn historical_model_and_managed_backup_survive_reopening() {
        use miaominal_agent::transcript::*;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.db");
        let service = ChatService {
            store: ChatStore::open(&path).unwrap(),
            key: [4; 32],
            path,
        };
        let rows = ["a", "b"].map(|id| {
            let mut row = Item::new(
                id,
                ItemKind::AssistantText {
                    text: "msg".into(),
                    completion_id: id.into(),
                },
            );
            row.meta = Some(TurnMetadata {
                model: Some(ModelSnapshot {
                    requested: id.into(),
                    response: Some(format!("actual-{id}")),
                    ..Default::default()
                }),
                tool: Some(ToolExecution {
                    backup: Some(FileBackup {
                        path: "config".into(),
                        original: "old".into(),
                        after_hash: "hash".into(),
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            });
            row
        });
        service.append_transcript("s", &rows).unwrap();
        service
            .set_session_field("s", "pinned", true.into())
            .unwrap();
        let loaded = service.reopen().unwrap().load_transcript("s").unwrap();
        assert_eq!(loaded, rows);
        assert_eq!(
            loaded[0]
                .meta
                .as_ref()
                .unwrap()
                .model
                .as_ref()
                .unwrap()
                .label(),
            "actual-a"
        );
    }

    #[test]
    fn edit_question_is_atomic_and_keeps_the_session_and_existing_branches() {
        use miaominal_agent::transcript::ItemKind;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.db");
        let svc = ChatService {
            store: ChatStore::open(&path).unwrap(),
            key: [4; 32],
            path,
        };
        let question = |text: &str| {
            Item::new(
                text,
                ItemKind::UserMessage {
                    text: text.into(),
                    attachments: vec![],
                    targets: vec!["web".into()],
                    context: None,
                },
            )
        };
        let rows = [question("keep"), question("old"), question("later")];
        svc.append_transcript("parent", &rows).unwrap();
        svc.update_session_title("parent", "Diagnostics").unwrap();
        svc.fork_session("parent", "child", &rows[2].id, true, 2)
            .unwrap();
        let sink = svc.transcript_sink("parent").unwrap();
        let edited = question("replacement");
        let tail = &rows[2].id;
        assert!(
            sink.replace_question(&rows[1].id, &rows[1].id, &edited)
                .is_err()
        );
        assert!(sink.replace_question(&rows[1].id, tail, &rows[0]).is_err());
        assert_eq!(svc.load_transcript("parent").unwrap(), rows);
        sink.replace_question(&rows[1].id, tail, &edited).unwrap();
        let db = svc.reopen().unwrap();
        assert_eq!(
            db.load_transcript("parent").unwrap(),
            [rows[0].clone(), edited]
        );
        assert_eq!(db.max_item_seq("parent").unwrap(), 1);
        assert_eq!(
            db.session_title("parent").unwrap().as_deref(),
            Some("Diagnostics")
        );
        assert_eq!(db.load_transcript("child").unwrap()[1].kind, rows[1].kind);
        assert_eq!(db.list_sessions().unwrap().len(), 2);
        assert!(
            db.store.load_items("parent", &[0; 32]).unwrap()[1]
                .payload
                .is_none()
        );
    }

    #[test]
    fn branch_copies_only_the_selected_prefix() {
        use miaominal_agent::transcript::ItemKind;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.db");
        let svc = ChatService {
            store: ChatStore::open(&path).unwrap(),
            key: [4; 32],
            path,
        };
        let rows = ["a", "b"].map(|turn| {
            Item::new(
                turn,
                ItemKind::UserMessage {
                    text: turn.into(),
                    attachments: vec![],
                    targets: vec!["prod-gateway-01".to_owned()],
                    context: None,
                },
            )
        });
        svc.append_transcript("parent", &rows).unwrap();
        svc.update_session_title("parent", "Service diagnostics")
            .unwrap();
        svc.fork_session("parent", "child", &rows[1].id, false, 2)
            .unwrap();
        let copy = svc.reopen().unwrap().load_transcript("child").unwrap();
        assert_eq!(
            svc.session_title("child").unwrap().as_deref(),
            Some("Service diagnostics")
        );
        let config: serde_json::Value =
            serde_json::from_str(&svc.load_session_config("child").unwrap().unwrap()).unwrap();
        assert_eq!(config["branch"]["parent"], "parent");
        assert_eq!(copy.len(), 1);
        assert_ne!(copy[0].id, rows[0].id);
        assert_eq!(copy[0].kind, rows[0].kind);
        assert_eq!(svc.load_transcript("parent").unwrap().len(), 2);
    }

    #[test]
    fn encrypted_selection_survives_reopening_without_overwriting_other_fields() {
        use miaominal_settings::{ModelSelection, ReasoningLevel};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.db");
        let open = || ChatService {
            store: ChatStore::open(&path).unwrap(),
            key: [3; 32],
            path: path.clone(),
        };
        let service = open();
        for id in ["a", "b"] {
            service.create_session_v2(id, 1).unwrap();
        }
        service
            .save_session_config("a", r#"{"mode":"standard"}"#)
            .unwrap();
        let selected = ModelSelection {
            provider_id: "custom".into(),
            model_id: "private-model".into(),
            reasoning_effort: Some(ReasoningLevel::XHigh),
        };
        service.save_model_selection("a", &selected).unwrap();
        drop(service);
        assert!(
            !std::fs::read(&path)
                .unwrap()
                .windows(13)
                .any(|w| w == b"private-model")
        );
        let service = open();
        assert_eq!(service.load_model_selection("a").unwrap(), Some(selected));
        assert_eq!(service.load_model_selection("b").unwrap(), None);
        assert!(
            service
                .load_session_config("a")
                .unwrap()
                .unwrap()
                .contains("standard")
        );
    }

    #[test]
    fn legacy_sessions_migrate_and_engine_items_append() {
        use miaominal_agent::transcript::ItemKind;
        use miaominal_storage::chat_store::ChatMessageRole;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("chat.db");
        let service = ChatService {
            store: ChatStore::open(&path).unwrap(),
            key: [3u8; 32],
            path: path.clone(),
        };
        service.create_session("old", 1).unwrap();
        for (order, (role, content)) in [
            (ChatMessageRole::User, "hi"),
            (ChatMessageRole::Assistant, "hello"),
        ]
        .into_iter()
        .enumerate()
        {
            service
                .insert_message(&ChatMessageRecord {
                    id: format!("m{order}"),
                    session_id: "old".into(),
                    role,
                    content: content.into(),
                    tool_name: None,
                    tool_summary: None,
                    tool_status: None,
                    sort_order: order as i64,
                    created_at: 1,
                    attachments: None,
                })
                .unwrap();
        }

        let items = service.load_transcript("old").unwrap();
        assert_eq!(items.len(), 2);
        assert!(matches!(items[0].kind, ItemKind::UserMessage { .. }));
        assert_eq!(service.session_schema_version("old").unwrap(), Some(2));

        // Appends through the sink continue the sequence; reload is stable.
        let sink = service.transcript_sink("old").unwrap();
        let reply = Item::new(
            "t",
            ItemKind::AssistantText {
                text: "more".into(),
                completion_id: "c".into(),
            },
        );
        sink.append(std::slice::from_ref(&reply)).unwrap();
        let reloaded = service.load_transcript("old").unwrap();
        assert_eq!(reloaded.len(), 3);
        assert_eq!(reloaded[2], reply);
        assert_eq!(reloaded[..2], items[..]);

        // New sessions are created on first append.
        let first = Item::new(
            "t2",
            ItemKind::AssistantText {
                text: "first".into(),
                completion_id: "c2".into(),
            },
        );
        service
            .append_transcript("new", std::slice::from_ref(&first))
            .unwrap();
        assert_eq!(service.load_transcript("new").unwrap(), vec![first]);
        assert!(service.load_transcript("missing").unwrap().is_empty());
    }
}
