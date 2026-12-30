//! CLIPRDR delayed rendering. Only the focused UI session holds a strong
//! reference to the current offer. Protocol callbacks never read the OS clipboard.
mod files;
use super::{Failure, Session, connect::Stream, driver::write_frame};
pub use files::{DownloadTarget, Upload};
use ironrdp::{
    cliprdr::{CliprdrClient, backend::CliprdrBackend, pdu::*},
    core::impl_as_any,
    session::ActiveStage,
};
use std::{
    fmt,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::{sync::mpsc, time::Instant};
use zeroize::Zeroizing;

const TEXT_LIMIT: usize = 256 * 1024;
const MAX_SVC_MESSAGE_SIZE: usize = 4 * 1024 * 1024;
const FILE_IDLE: Duration = Duration::from_secs(60);
const TEXT: ClipboardFormatId = ClipboardFormatId::CF_UNICODETEXT;

pub enum ClipboardAction {
    Sync(Option<Zeroizing<String>>),
    Upload(Upload),
    Download,
}

pub enum ClipboardResult {
    Received(Zeroizing<String>),
    CopySelection,
    PasteFiles,
    FileList {
        names: Vec<String>,
        targets: mpsc::Sender<DownloadTarget>,
    },
    Progress {
        written: u64,
        total: Option<u64>,
        rate: u64,
    },
    Finished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardError {
    Unavailable,
    NoText,
    TooLarge,
    InvalidFiles,
    FileTooLarge,
    Exists,
    NoSpace,
    FileIo,
    Timeout,
}

type Outcome = Result<ClipboardResult, ClipboardError>;

#[derive(Clone)]
pub(super) struct Request {
    grant: Weak<ClipboardAction>,
    reply: mpsc::Sender<Outcome>,
}

impl Request {
    fn action(&self) -> Option<Arc<ClipboardAction>> {
        self.grant.upgrade().filter(|_| !self.reply.is_closed())
    }
    fn send(&self, result: Outcome) {
        let _ = self.reply.try_send(result);
    }
}

impl Session {
    pub fn clipboard(&mut self, action: ClipboardAction) -> mpsc::Receiver<Outcome> {
        let (reply, result) = mpsc::channel(4);
        let action = Arc::new(action);
        let request = Request {
            grant: Arc::downgrade(&action),
            reply,
        };
        self.grant = Some(action);
        self.clipboard.send_replace(Some(request));
        result
    }

    pub fn cancel_clipboard(&mut self) {
        self.grant = None;
        self.clipboard.send_replace(None);
    }
}

pub(super) fn channel() -> CliprdrClient {
    CliprdrClient::new(Box::<Clipboard>::default())
}

#[derive(Default)]
struct Clipboard {
    initialize: bool,
    request: Option<Request>,
    start: bool,
    expires: Option<Instant>,
    // ACKs and FormatDataResponse have no correlation ID. A superseded
    // request keeps its wire slot until we discard the stale response.
    awaiting_offer: Option<bool>,
    awaiting_data: Option<bool>,
    accepted: bool,
    requested: Option<ClipboardFormatId>,
    paste: Option<ClipboardFormatId>,
    upload: Option<FileContentsRequest>,
    // Nonzero while that file's end has not yet been requested.
    upload_ends: Vec<u64>,
    huge: bool,
    targets: Option<mpsc::Receiver<DownloadTarget>>,
    selected: bool,
    sample: Option<(Instant, u64)>,
    download: Option<files::Download>,
    fetching: Option<FileContentsRequest>,
    chunk: Option<Vec<u8>>,
    stream_id: u32,
}

impl_as_any!(Clipboard);
impl fmt::Debug for Clipboard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Clipboard")
    }
}

impl Clipboard {
    fn action(&self) -> Option<Arc<ClipboardAction>> {
        self.request.as_ref()?.action()
    }
    fn refresh_upload_deadline(&mut self) {
        let idle = if self.upload_ends.iter().all(|&n| n == 0) {
            Duration::from_secs(3)
        } else {
            FILE_IDLE
        };
        self.expires = Some(Instant::now() + idle);
    }
    fn invalidate(&mut self) {
        if let Some(slot) = &mut self.awaiting_data {
            *slot = false;
        }
        if let Some(slot) = &mut self.awaiting_offer {
            *slot = false;
        }
        self.accepted = false;
        self.paste = None;
        self.targets = None;
        self.selected = false;
        self.sample = None;
        self.download = None;
        self.fetching = None;
        self.chunk = None;
    }
    fn finish(&mut self, result: Outcome) {
        self.invalidate();
        self.start = false;
        self.expires = None;
        self.upload_ends.clear();
        if let Some(request) = self.request.take() {
            request.send(result);
        }
    }
    fn hide(&mut self) {
        // Finder may fully cover the RDP window before delivering the URL.
        // A file offer still needs a local destination and a live UI grant.
        // Switching tabs explicitly revokes that grant, even while hidden.
        if self.download.is_none() || self.action().is_none() {
            self.finish(Err(ClipboardError::Unavailable));
        }
    }
    fn begin(&mut self, request: Option<Request>) {
        self.finish(Err(ClipboardError::Unavailable));
        self.request = request;
        self.start = self.action().is_some();
        if matches!(
            self.action().as_deref(),
            Some(ClipboardAction::Upload(_) | ClipboardAction::Download)
        ) {
            self.expires = Some(Instant::now() + FILE_IDLE);
        }
    }

    fn offer(&mut self, files: &[FileDescriptor]) -> Result<(), ClipboardError> {
        let download = files::Download::new(files, self.huge)?;
        let (targets, rx) = mpsc::channel(files.len());
        self.targets = Some(rx);
        self.download = Some(download);
        self.expires = Some(Instant::now() + FILE_IDLE);
        if let Some(request) = &self.request {
            request.send(Ok(ClipboardResult::FileList {
                names: files.iter().map(|f| f.name.clone()).collect(),
                targets,
            }));
        }
        Ok(())
    }

    async fn wait_for_target(&mut self) {
        let Some(rx) = self
            .targets
            .as_mut()
            .filter(|_| self.fetching.is_none() && !self.selected)
        else {
            return std::future::pending().await;
        };
        let Some(target) = rx.recv().await else {
            self.finish(Ok(ClipboardResult::Finished));
            return;
        };
        let Some(download) = self.download.as_mut() else {
            return;
        };
        if let Err(error) = download.select(target) {
            self.finish(Err(error));
            return;
        }
        self.selected = true;
        self.sample.get_or_insert((Instant::now(), 0));
    }

    async fn advance_download(&mut self) -> Result<Option<FileContentsRequest>, ClipboardError> {
        let mut download = self.download.take().ok_or(ClipboardError::InvalidFiles)?;
        let chunk = self.chunk.take();
        let fetching = self.fetching.take();
        let request = self.request.clone().ok_or(ClipboardError::Unavailable)?;
        self.selected = false;
        self.stream_id = self.stream_id.wrapping_add(1);
        let id = self.stream_id;
        let (download, next) = tokio::task::spawn_blocking(move || {
            if let Some(data) = chunk {
                download.append(&fetching.ok_or(ClipboardError::InvalidFiles)?, &data)?;
            }
            let next = download.next(id, || request.action().is_some())?;
            Ok::<_, ClipboardError>((download, next))
        })
        .await
        .map_err(|_| ClipboardError::FileIo)??;
        if self.action().is_none() {
            return Err(ClipboardError::Unavailable);
        }
        if download.finished() {
            self.finish(Ok(ClipboardResult::Finished));
            return Ok(None);
        }
        if let Some((at, bytes)) = self.sample
            && let Some(request) = &self.request
            && request.reply.capacity() > 1
            && (at.elapsed() >= Duration::from_millis(300)
                || (bytes == 0
                    && download.written == 0
                    && next
                        .as_ref()
                        .is_some_and(|r| r.flags == FileContentsFlags::RANGE)))
        {
            let rate =
                ((download.written - bytes) as f64 / at.elapsed().as_secs_f64().max(0.001)) as u64;
            request.send(Ok(ClipboardResult::Progress {
                written: download.written,
                total: download.total(),
                rate,
            }));
            self.sample = Some((Instant::now(), download.written));
        }
        self.expires = Some(Instant::now() + FILE_IDLE);
        self.download = Some(download);
        self.fetching = next.clone();
        Ok(next)
    }
}

pub(super) async fn destination(stage: &mut ActiveStage) {
    match backend(stage) {
        Some(c) => c.wait_for_target().await,
        None => std::future::pending().await,
    }
}

fn backend(stage: &mut ActiveStage) -> Option<&mut Clipboard> {
    stage
        .get_svc_processor_mut::<CliprdrClient>()?
        .downcast_backend_mut()
}

pub(super) fn deadline(stage: &mut ActiveStage) -> Option<Instant> {
    backend(stage)?.expires
}

pub(super) fn hide(stage: &mut ActiveStage) {
    if let Some(c) = backend(stage) {
        c.hide();
    }
}

pub(super) fn expire(stage: &mut ActiveStage) {
    if let Some(c) = backend(stage) {
        if !c.upload_ends.is_empty() && c.upload_ends.iter().all(|&n| n == 0) {
            c.finish(Ok(ClipboardResult::Finished));
        } else {
            c.finish(Err(ClipboardError::Timeout));
        }
    }
}

pub(super) fn reset(stage: &mut ActiveStage, reason: ClipboardError) {
    if let Some(c) = backend(stage) {
        if matches!(c.action().as_deref(), Some(ClipboardAction::Sync(_))) {
            let active = c.request.take();
            c.begin(active);
        } else {
            c.finish(Err(reason));
        }
    }
}

pub(super) fn start(stage: &mut ActiveStage, request: Option<Request>) {
    if let Some(c) = backend(stage) {
        c.begin(request);
    } else if let Some(request) = request {
        request.send(Err(ClipboardError::Unavailable));
    }
}

pub(super) async fn respond(
    stage: &mut ActiveStage,
    stream: &mut Stream,
    monitor: &mut super::quality::Monitor,
) -> Result<(), Failure> {
    let Some(channel) = stage.get_svc_processor_mut::<CliprdrClient>() else {
        return Ok(());
    };
    let Some(messages) = next_messages(channel).await else {
        return Ok(());
    };
    let bytes = Zeroizing::new(
        stage
            .process_svc_processor_messages(messages)
            .map_err(|_| Failure::Stream)?,
    );
    write_frame(stream, &bytes, monitor).await
}

async fn next_messages(
    channel: &mut CliprdrClient,
) -> Option<ironrdp::svc::SvcProcessorMessages<CliprdrClient>> {
    let ready = channel.is_ready();
    let c = channel.downcast_backend_mut::<Clipboard>()?;
    let messages = if std::mem::take(&mut c.initialize) {
        channel.initiate_copy(&[])
    } else if !ready {
        return None;
    } else if let Some(format) = c.requested.take() {
        let mut answer = OwnedFormatDataResponse::new_error();
        if format == TEXT
            && c.accepted
            && let Some(ClipboardAction::Sync(Some(text))) = c.action().as_deref()
        {
            let lines = Zeroizing::new(text.replace("\r\n", "\n"));
            let normalized = Zeroizing::new(lines.replace('\n', "\r\n"));
            answer = OwnedFormatDataResponse::new_unicode_string(&normalized);
        }
        if c.action().is_none() {
            answer = OwnedFormatDataResponse::new_error();
        }
        channel.submit_format_data(answer)
    } else if let Some(req) = c.upload.take() {
        let id = req.stream_id;
        let index = req.index as usize;
        let position = req.position;
        let range = req.flags == FileContentsFlags::RANGE;
        let grant = c.request.as_ref().map(|r| r.grant.clone());
        let answer = if c.accepted {
            tokio::task::spawn_blocking(move || {
                let action = grant?.upgrade()?;
                let ClipboardAction::Upload(files) = action.as_ref() else {
                    return None;
                };
                files.read(&req)
            })
            .await
            .ok()
            .flatten()
            .filter(|_| c.action().is_some())
        } else {
            None
        };
        if let Some(response) = &answer {
            // CLIPRDR has no completion PDU. After every file has been
            // read through EOF, allow a brief grace period for final probes.
            if range
                && let Some(end) = c.upload_ends.get_mut(index)
                && position + response.data().len() as u64 >= *end
            {
                *end = 0;
            }
            c.refresh_upload_deadline();
        } else if c.accepted {
            c.finish(Err(ClipboardError::FileIo));
        }
        channel.submit_file_contents(answer.unwrap_or_else(|| FileContentsResponse::new_error(id)))
    } else if c.selected || c.chunk.is_some() {
        match c.advance_download().await {
            Ok(Some(req)) => channel.request_file_contents(req),
            Ok(None) => return None,
            Err(e) => {
                c.finish(Err(e));
                return None;
            }
        }
    } else if c.start && c.awaiting_offer.is_none() {
        c.start = false;
        let action = c.action()?;
        match action.as_ref() {
            ClipboardAction::Download => {
                if let Some(request) = &c.request {
                    request.send(Ok(ClipboardResult::CopySelection));
                }
                return None;
            }
            ClipboardAction::Sync(text) => {
                let text = text.as_ref()?;
                if let Err(e) = validate_send(text) {
                    if let Some(request) = &c.request {
                        request.send(Err(e));
                    }
                    return None;
                }
                c.awaiting_offer = Some(true);
                channel.initiate_copy(&[ClipboardFormat::new(TEXT)])
            }
            ClipboardAction::Upload(files) => {
                if files.descriptors.iter().any(|file| {
                    files::check_size(file.file_size.unwrap_or_default(), c.huge).is_err()
                }) {
                    c.finish(Err(ClipboardError::FileTooLarge));
                    return None;
                }
                c.awaiting_offer = Some(true);
                channel.initiate_file_copy(files.descriptors.clone())
            }
        }
    } else if c.awaiting_data.is_none()
        && c.action().is_some()
        && let Some(format) = c.paste.take()
    {
        c.awaiting_data = Some(true);
        channel.initiate_paste(format)
    } else {
        return None;
    };
    let Ok(messages) = messages else {
        if let Some(c) = channel.downcast_backend_mut::<Clipboard>() {
            if c.awaiting_offer == Some(true) {
                c.awaiting_offer = None;
            }
            if c.awaiting_data == Some(true) {
                c.awaiting_data = None;
            }
            c.finish(Err(ClipboardError::Unavailable));
        }
        return None;
    };
    Some(messages)
}

impl CliprdrBackend for Clipboard {
    fn max_message_size(&self) -> Option<usize> {
        Some(MAX_SVC_MESSAGE_SIZE)
    }
    fn temporary_directory(&self) -> &str {
        ""
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED
            | ClipboardGeneralCapabilityFlags::HUGE_FILE_SUPPORT_ENABLED
            | ClipboardGeneralCapabilityFlags::FILECLIP_NO_FILE_PATHS
    }
    fn on_ready(&mut self) {}
    fn on_process_negotiated_capabilities(&mut self, flags: ClipboardGeneralCapabilityFlags) {
        self.huge = flags.contains(ClipboardGeneralCapabilityFlags::HUGE_FILE_SUPPORT_ENABLED);
    }
    fn on_request_format_list(&mut self) {
        self.invalidate();
        self.initialize = true;
        self.awaiting_data = None;
        self.awaiting_offer = Some(false);
        self.requested = None;
        self.start = self.action().is_some();
    }
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        if self.start {
            return;
        }
        let interrupted =
            self.download.is_some() || self.paste.is_some() || self.awaiting_data == Some(true);
        self.invalidate();
        let file_list = formats
            .iter()
            .find(|f| f.name() == Some(&ClipboardFormatName::FILE_LIST));
        match self.action().as_deref() {
            Some(ClipboardAction::Download) => {
                if !interrupted && let Some(list) = file_list {
                    self.paste = Some(list.id());
                } else if !formats.is_empty() || interrupted {
                    self.finish(Err(ClipboardError::InvalidFiles));
                }
            }
            Some(ClipboardAction::Sync(_))
                if file_list.is_none()
                    && !formats
                        .iter()
                        .any(|f| f.id() == ClipboardFormatId::CF_HDROP)
                    && formats.iter().any(|f| f.id() == TEXT && f.name().is_none()) =>
            {
                self.paste = Some(TEXT);
            }
            Some(ClipboardAction::Upload(_)) => self.finish(Ok(ClipboardResult::Finished)),
            _ => {}
        }
    }
    fn on_format_list_response(&mut self, ok: bool) {
        if self.awaiting_offer.take() == Some(true) {
            self.accepted = ok;
            if !ok && !matches!(self.action().as_deref(), Some(ClipboardAction::Sync(_))) {
                self.finish(Err(ClipboardError::Unavailable));
            } else if let Some(ClipboardAction::Upload(files)) = self.action().as_deref()
                && let Some(request) = &self.request
            {
                self.upload_ends = files
                    .descriptors
                    .iter()
                    .map(|file| file.file_size.unwrap_or_default())
                    .collect();
                request.send(Ok(ClipboardResult::PasteFiles));
                self.refresh_upload_deadline();
            }
        }
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        self.requested = Some(request.format);
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if self.awaiting_data.take() != Some(true) {
            return;
        }
        match self.action().as_deref() {
            Some(ClipboardAction::Sync(_)) => {
                if let Some(request) = &self.request {
                    request.send(decode_text(response).map(ClipboardResult::Received));
                }
            }
            Some(ClipboardAction::Download) => self.finish(Err(ClipboardError::InvalidFiles)),
            _ => {}
        }
    }
    fn on_remote_file_list(&mut self, files: &[FileDescriptor], _: Option<u32>) {
        if self.awaiting_data.take() == Some(true)
            && matches!(self.action().as_deref(), Some(ClipboardAction::Download))
            && let Err(error) = self.offer(files)
        {
            self.finish(Err(error));
        }
    }
    fn on_file_contents_request(&mut self, request: FileContentsRequest) {
        self.upload = Some(request);
    }
    fn on_file_contents_response(&mut self, response: FileContentsResponse<'_>) {
        if self
            .fetching
            .as_ref()
            .is_some_and(|req| req.stream_id == response.stream_id())
        {
            if response.is_error() {
                self.finish(Err(ClipboardError::FileIo));
            } else {
                self.chunk = Some(response.data().to_vec());
            }
        }
    }
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}
fn validate_send(text: &str) -> Result<(), ClipboardError> {
    if text.len() > TEXT_LIMIT
        || text.len() + text.matches('\n').count() - text.matches("\r\n").count() > TEXT_LIMIT
    {
        Err(ClipboardError::TooLarge)
    } else if text.is_empty() || text.contains('\0') {
        Err(ClipboardError::NoText)
    } else {
        Ok(())
    }
}

fn validate_receive(text: &str) -> Result<(), ClipboardError> {
    if text.len() > TEXT_LIMIT {
        Err(ClipboardError::TooLarge)
    } else if text.is_empty() || text.contains('\0') {
        Err(ClipboardError::NoText)
    } else {
        Ok(())
    }
}

fn decode_text(response: FormatDataResponse<'_>) -> Result<Zeroizing<String>, ClipboardError> {
    let data = response.data();
    if response.is_error() || !data.len().is_multiple_of(2) {
        return Err(ClipboardError::NoText);
    }
    // Win32 CF_UNICODETEXT is NUL-terminated and may include trailing NUL padding
    // from allocator alignment. Truncate at the first UTF-16 NUL code unit.
    let mut terminated = false;
    let mut text = Zeroizing::new(String::new());
    let (chunks, _) = data.as_chunks::<2>();
    let units = chunks
        .iter()
        .map(|&b| u16::from_le_bytes(b))
        .take_while(|&unit| {
            if unit == 0 {
                terminated = true;
                false
            } else {
                true
            }
        });
    for ch in char::decode_utf16(units) {
        text.push(ch.map_err(|_| ClipboardError::NoText)?);
        if text.len() > TEXT_LIMIT {
            return Err(ClipboardError::TooLarge);
        }
    }
    if !terminated {
        return Err(ClipboardError::NoText);
    }
    validate_receive(&text)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16_response(units: &[u16]) -> OwnedFormatDataResponse {
        let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        OwnedFormatDataResponse::new_data(bytes)
    }

    #[test]
    fn decode_text_handles_trailing_nul_padding_and_lf_at_limit() {
        let mut units: Vec<u16> = "hello\n世界".encode_utf16().collect();
        units.extend_from_slice(&[0, 0, 0]);
        let response = utf16_response(&units);
        assert_eq!(decode_text(response).unwrap().as_str(), "hello\n世界");

        // Unterminated CF_UNICODETEXT is rejected.
        let unterminated = utf16_response(&"abc".encode_utf16().collect::<Vec<_>>());
        assert!(matches!(
            decode_text(unterminated),
            Err(ClipboardError::NoText)
        ));

        // Receiving LF-only text right at TEXT_LIMIT must not fail send-side CRLF expansion checks.
        let lf_limit = "\n".repeat(TEXT_LIMIT);
        let mut lf_units: Vec<u16> = lf_limit.encode_utf16().collect();
        lf_units.push(0);
        let response = utf16_response(&lf_units);
        assert_eq!(decode_text(response).unwrap().len(), TEXT_LIMIT);
        assert!(matches!(
            validate_send(&lf_limit),
            Err(ClipboardError::TooLarge)
        ));

        // Oversized remote text reports TooLarge rather than NoText.
        let oversized = "a".repeat(TEXT_LIMIT + 1);
        let mut over_units: Vec<u16> = oversized.encode_utf16().collect();
        over_units.push(0);
        assert!(matches!(
            decode_text(utf16_response(&over_units)),
            Err(ClipboardError::TooLarge)
        ));
    }

    use ironrdp::{
        core::{decode, encode_vec},
        svc::{SvcMessage, SvcProcessor},
    };

    fn process(client: &mut CliprdrClient, pdu: ClipboardPdu<'_>) -> Vec<SvcMessage> {
        client.process(&encode_vec(&pdu).unwrap()).unwrap()
    }

    async fn ready() -> CliprdrClient {
        let mut client = channel();
        process(&mut client, ClipboardPdu::MonitorReady);
        let init: Vec<SvcMessage> = next_messages(&mut client).await.unwrap().into();
        assert_eq!(init.len(), 3);
        process(
            &mut client,
            ClipboardPdu::FormatListResponse(FormatListResponse::Ok),
        );
        assert!(client.is_ready());
        client
    }

    fn begin(
        client: &mut CliprdrClient,
        action: ClipboardAction,
    ) -> (Arc<ClipboardAction>, mpsc::Receiver<Outcome>) {
        let grant = Arc::new(action);
        let (reply, rx) = mpsc::channel(4);
        client
            .downcast_backend_mut::<Clipboard>()
            .unwrap()
            .begin(Some(Request {
                grant: Arc::downgrade(&grant),
                reply,
            }));
        (grant, rx)
    }

    async fn packet(client: &mut CliprdrClient) -> Vec<u8> {
        let messages: Vec<SvcMessage> = next_messages(client).await.unwrap().into();
        assert_eq!(messages.len(), 1);
        messages[0].encode_unframed_pdu().unwrap()
    }

    #[tokio::test]
    async fn automatic_text_sync_discards_late_responses_and_revokes_on_blur() {
        let mut client = ready().await;
        let (grant, mut events) = begin(
            &mut client,
            ClipboardAction::Sync(Some(Zeroizing::new("a\nb".into()))),
        );
        let offer = packet(&mut client).await;
        process(
            &mut client,
            ClipboardPdu::FormatListResponse(FormatListResponse::Ok),
        );
        for _ in 0..2 {
            process(
                &mut client,
                ClipboardPdu::FormatDataRequest(FormatDataRequest { format: TEXT }),
            );
            let bytes = packet(&mut client).await;
            let ClipboardPdu::FormatDataResponse(response) = decode(&bytes).unwrap() else {
                panic!()
            };
            assert_eq!(*decode_text(response).unwrap(), "a\r\nb");
        }
        client.process(&offer).unwrap();
        packet(&mut client).await;
        client.process(&offer).unwrap();
        assert!(next_messages(&mut client).await.is_none());
        process(
            &mut client,
            ClipboardPdu::FormatDataResponse(OwnedFormatDataResponse::new_unicode_string("old")),
        );
        assert!(events.try_recv().is_err());
        packet(&mut client).await;
        process(
            &mut client,
            ClipboardPdu::FormatDataResponse(OwnedFormatDataResponse::new_unicode_string("new")),
        );
        assert!(
            matches!(events.try_recv(), Ok(Ok(ClipboardResult::Received(text))) if *text == "new")
        );
        drop(grant);
        client.process(&offer).unwrap();
        assert!(next_messages(&mut client).await.is_none());
        process(
            &mut client,
            ClipboardPdu::FormatDataRequest(FormatDataRequest { format: TEXT }),
        );
        let bytes = packet(&mut client).await;
        assert!(
            matches!(decode::<ClipboardPdu>(&bytes).unwrap(), ClipboardPdu::FormatDataResponse(r) if r.is_error())
        );
    }

    #[tokio::test]
    async fn two_cliprdr_channels_exchange_files_after_copy_and_paste() {
        let mut sender = ready().await;
        let mut receiver = ready().await;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("测试.dat");
        let data = vec![0x56; 300_000];
        std::fs::write(&path, &data).unwrap();
        let (_upload, mut sent) = begin(
            &mut sender,
            ClipboardAction::Upload(Upload::open(&[path]).unwrap()),
        );
        let (_download, mut received) = begin(&mut receiver, ClipboardAction::Download);
        assert!(next_messages(&mut receiver).await.is_none());
        assert!(matches!(
            received.try_recv(),
            Ok(Ok(ClipboardResult::CopySelection))
        ));
        let offer = packet(&mut sender).await;
        assert!(sent.try_recv().is_err());
        let ack = receiver.process(&offer).unwrap();
        sender
            .process(&ack[0].encode_unframed_pdu().unwrap())
            .unwrap();
        assert!(matches!(
            sent.try_recv(),
            Ok(Ok(ClipboardResult::PasteFiles))
        ));
        let list_request = packet(&mut receiver).await;
        let list = sender.process(&list_request).unwrap();
        receiver
            .process(&list[0].encode_unframed_pdu().unwrap())
            .unwrap();
        // Processing the descriptor list and unrelated RDP packets must
        // never request any body bytes before the drop callback.
        for _ in 0..3 {
            assert!(next_messages(&mut receiver).await.is_none());
        }
        let Ok(Ok(ClipboardResult::FileList { names, targets })) = received.try_recv() else {
            panic!("missing file promise")
        };
        assert_eq!(names, ["测试.dat"]);
        let path = root.path().join("finder-renamed.dat");
        targets
            .try_send(DownloadTarget::new(0, path.clone(), |ok| assert!(ok)))
            .unwrap();
        receiver
            .downcast_backend_mut::<Clipboard>()
            .unwrap()
            .wait_for_target()
            .await;
        for _ in 0..2 {
            let request = packet(&mut receiver).await;
            sender.process(&request).unwrap();
            let chunk = packet(&mut sender).await;
            receiver.process(&chunk).unwrap();
        }
        assert!(next_messages(&mut receiver).await.is_none());
        while let Ok(Ok(event)) = received.try_recv() {
            if matches!(event, ClipboardResult::Finished) {
                assert_eq!(std::fs::read(path).unwrap(), data);
                return;
            }
        }
        panic!("missing completion");
    }

    #[tokio::test]
    async fn large_download_survives_occlusion_and_revocation_cleans_up() {
        let mut client = channel();
        process(
            &mut client,
            ClipboardPdu::Capabilities(Capabilities::new(
                ClipboardProtocolVersion::V2,
                Clipboard::default().client_capabilities(),
            )),
        );
        process(&mut client, ClipboardPdu::MonitorReady);
        next_messages(&mut client).await.unwrap();
        process(
            &mut client,
            ClipboardPdu::FormatListResponse(FormatListResponse::Ok),
        );
        let (grant, mut events) = begin(&mut client, ClipboardAction::Download);
        assert!(next_messages(&mut client).await.is_none());
        events.try_recv().unwrap().unwrap();
        let c = client.downcast_backend_mut::<Clipboard>().unwrap();
        let size = 1u64 << 33;
        // Keep the first file small enough for low-space test machines.
        let first = 512 * 1024;
        c.offer(&[
            FileDescriptor::new("first").with_file_size(first),
            FileDescriptor::new("large").with_file_size(size - first),
        ])
        .unwrap();
        let Ok(Ok(ClipboardResult::FileList { targets, .. })) = events.try_recv() else {
            panic!()
        };
        c.hide();
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        targets
            .try_send(DownloadTarget::new(
                0,
                dir.path().join("first"),
                move |ok| tx.send(ok).unwrap(),
            ))
            .unwrap();
        c.wait_for_target().await;
        let bytes = packet(&mut client).await;
        let ClipboardPdu::FileContentsRequest(req) = decode(&bytes).unwrap() else {
            panic!()
        };
        assert_eq!(req.requested_size, 256 * 1024);
        assert!(
            matches!(events.try_recv(), Ok(Ok(ClipboardResult::Progress { written: 0, total: Some(n), .. })) if n == size)
        );
        process(
            &mut client,
            ClipboardPdu::FileContentsResponse(FileContentsResponse::new_data_response(
                req.stream_id,
                vec![42; req.requested_size as usize],
            )),
        );
        let bytes = packet(&mut client).await;
        let ClipboardPdu::FileContentsRequest(next) = decode(&bytes).unwrap() else {
            panic!()
        };
        assert_eq!(next.position, u64::from(req.requested_size));
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
        drop(grant);
        client.downcast_backend_mut::<Clipboard>().unwrap().hide();
        assert!(!rx.try_recv().unwrap());
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[tokio::test]
    async fn cancelled_drag_never_fetches_content_even_for_unknown_size() {
        let mut client = ready().await;
        let (_grant, mut events) = begin(&mut client, ClipboardAction::Download);
        assert!(next_messages(&mut client).await.is_none());
        events.try_recv().unwrap().unwrap();
        let c = client.downcast_backend_mut::<Clipboard>().unwrap();
        c.offer(&[FileDescriptor::new("unknown")]).unwrap();
        let Ok(Ok(ClipboardResult::FileList { targets, .. })) = events.try_recv() else {
            panic!()
        };
        drop(targets);
        c.wait_for_target().await;
        assert!(c.download.is_none());
        assert!(next_messages(&mut client).await.is_none());
        assert!(matches!(
            events.try_recv(),
            Ok(Ok(ClipboardResult::Finished))
        ));
    }
}
