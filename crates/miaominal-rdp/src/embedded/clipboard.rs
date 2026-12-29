//! CLIPRDR delayed rendering, without an OS clipboard backend. The UI owns the
//! only strong reference to an authorized snapshot through its Session.
use super::{Failure, Session, connect::Stream, driver::write_frame};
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
use tokio::{sync::oneshot, time::Instant};
use zeroize::Zeroizing;

const TEXT_LIMIT: usize = 256 * 1024;
// Generous SVC reassembly ceiling so copying >256 KiB of remote text returns
// ClipboardError::TooLarge in decode_text instead of killing the entire RDP stream.
const MAX_SVC_MESSAGE_SIZE: usize = 4 * 1024 * 1024;
const LIFETIME: Duration = Duration::from_secs(15);
const TEXT: ClipboardFormatId = ClipboardFormatId::CF_UNICODETEXT;

pub enum ClipboardAction {
    Send(Zeroizing<String>),
    Receive,
}

pub enum ClipboardResult {
    Sent,
    Received(Zeroizing<String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardError {
    Unavailable,
    NoText,
    TooLarge,
    Busy,
    Timeout,
}

type Outcome = Result<ClipboardResult, ClipboardError>;

pub(super) struct Request {
    grant: Weak<ClipboardAction>,
    expires: Instant,
    reply: oneshot::Sender<Outcome>,
}

impl Request {
    fn action(&self) -> Option<Arc<ClipboardAction>> {
        if self.reply.is_closed() || Instant::now() >= self.expires {
            return None;
        }
        self.grant.upgrade()
    }

    fn finish(self, result: Outcome) {
        let _ = self.reply.send(result);
    }
}

impl Session {
    /// Grant one transfer. Revoke on blur and when the returned future finishes.
    /// A send shares this snapshot only, never a subsequent local clipboard value.
    pub fn clipboard(&mut self, action: ClipboardAction) -> impl Future<Output = Outcome> + use<> {
        let (reply, result) = oneshot::channel();
        let invalid = match &action {
            ClipboardAction::Send(text) => validate_send(text).err(),
            ClipboardAction::Receive => None,
        };
        let action = Arc::new(action);
        let request = Request {
            grant: Arc::downgrade(&action),
            expires: Instant::now() + LIFETIME,
            reply,
        };
        if let Some(error) = invalid {
            request.finish(Err(error));
        } else if self.grant.is_some() {
            request.finish(Err(ClipboardError::Busy));
        } else if let Err(error) = self.clipboard.try_send(request) {
            error.into_inner().finish(Err(ClipboardError::Unavailable));
        } else {
            self.grant = Some(action);
        }
        async move { result.await.unwrap_or(Err(ClipboardError::Unavailable)) }
    }

    /// Immediately invalidate both queued commands and delayed clipboard requests.
    pub fn cancel_clipboard(&mut self) {
        self.grant = None;
    }
}

pub(super) fn channel() -> CliprdrClient {
    CliprdrClient::new(Box::<TextClipboard>::default())
}

#[derive(Default)]
struct TextClipboard {
    initialize: bool,
    remote_text: bool,
    // A FormatDataResponse has no ID. Keep this slot reserved even after
    // revocation/timeout until the old response has actually been discarded.
    awaiting_data: bool,
    awaiting_offer: bool,
    offer_accepted: bool,
    pending: Option<Request>,
    requested: Option<ClipboardFormatId>,
}

impl_as_any!(TextClipboard);
impl fmt::Debug for TextClipboard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TextClipboard")
    }
}

fn backend(stage: &mut ActiveStage) -> Option<&mut TextClipboard> {
    stage
        .get_svc_processor_mut::<CliprdrClient>()?
        .downcast_backend_mut()
}

pub(super) fn deadline(stage: &mut ActiveStage) -> Option<Instant> {
    let request = backend(stage)?.pending.as_ref()?;
    if request.grant.strong_count() == 0 || request.reply.is_closed() {
        return None;
    }
    Some(request.expires)
}

pub(super) fn cancel(stage: &mut ActiveStage, reason: ClipboardError) {
    if let Some(request) = backend(stage).and_then(|backend| backend.pending.take()) {
        request.finish(Err(reason));
    }
}

/// Reset all in-flight clipboard state after session deactivation / reactivation.
pub(super) fn reset(stage: &mut ActiveStage, reason: ClipboardError) {
    if let Some(clipboard) = backend(stage) {
        if let Some(request) = clipboard.pending.take() {
            request.finish(Err(reason));
        }
        clipboard.initialize = false;
        clipboard.remote_text = false;
        clipboard.awaiting_data = false;
        clipboard.awaiting_offer = false;
        clipboard.offer_accepted = false;
        clipboard.requested = None;
    }
}

pub(super) fn start(stage: &mut ActiveStage, request: Request) -> Option<Vec<u8>> {
    let Some(channel) = stage
        .get_svc_processor_mut::<CliprdrClient>()
        .filter(|c| c.is_ready())
    else {
        request.finish(Err(ClipboardError::Unavailable));
        return None;
    };
    let Some(action) = request.action() else {
        request.finish(Err(ClipboardError::Timeout));
        return None;
    };
    let clipboard = channel.downcast_backend_mut::<TextClipboard>()?;
    if clipboard
        .pending
        .as_ref()
        .and_then(Request::action)
        .is_some()
    {
        request.finish(Err(ClipboardError::Busy));
        return None;
    }
    let is_send = matches!(action.as_ref(), ClipboardAction::Send(_));
    let messages = if is_send {
        // Do not treat an earlier offer's delayed ACK as acceptance of a new snapshot.
        if clipboard.awaiting_offer {
            request.finish(Err(ClipboardError::Busy));
            return None;
        }
        channel.initiate_copy(&[ClipboardFormat::new(TEXT)])
    } else {
        if clipboard.awaiting_data {
            request.finish(Err(ClipboardError::Busy));
            return None;
        }
        if !clipboard.remote_text {
            request.finish(Err(ClipboardError::NoText));
            return None;
        }
        channel.initiate_paste(TEXT)
    };
    let Ok(messages) = messages else {
        request.finish(Err(ClipboardError::Unavailable));
        return None;
    };
    let Ok(bytes) = stage.process_svc_processor_messages(messages) else {
        request.finish(Err(ClipboardError::Unavailable));
        return None;
    };
    let clipboard = backend(stage)?;
    if is_send {
        clipboard.remote_text = false;
        clipboard.awaiting_offer = true;
        clipboard.offer_accepted = false;
    } else {
        clipboard.awaiting_data = true;
    }
    clipboard.pending = Some(request);
    Some(bytes)
}

/// Run immediately after processing a packet. Never poll the local clipboard.
pub(super) async fn respond(
    stage: &mut ActiveStage,
    stream: &mut Stream,
    monitor: &mut super::quality::Monitor,
) -> Result<(), Failure> {
    let Some(channel) = stage.get_svc_processor_mut::<CliprdrClient>() else {
        return Ok(());
    };
    let ready = channel.is_ready();
    let Some(clipboard) = channel.downcast_backend_mut::<TextClipboard>() else {
        return Ok(());
    };
    let mut sent = None;
    let messages = if std::mem::take(&mut clipboard.initialize) {
        // Complete initialization with an empty list, even if the OS has text.
        channel.initiate_copy(&[])
    } else if let Some(format) = clipboard.requested.take().filter(|_| ready) {
        let mut answer = OwnedFormatDataResponse::new_error();
        if format == TEXT
            && clipboard.offer_accepted
            && let Some(action) = clipboard.pending.as_ref().and_then(Request::action)
            && let ClipboardAction::Send(text) = action.as_ref()
        {
            let lines = Zeroizing::new(text.replace("\r\n", "\n"));
            let normalized = Zeroizing::new(lines.replace('\n', "\r\n"));
            answer = OwnedFormatDataResponse::new_unicode_string(&normalized);
            clipboard.offer_accepted = false;
            sent = clipboard.pending.take();
        }
        channel.submit_format_data(answer)
    } else {
        return Ok(());
    }
    .map_err(|_| Failure::Stream)?;
    let bytes = Zeroizing::new(
        stage
            .process_svc_processor_messages(messages)
            .map_err(|_| Failure::Stream)?,
    );
    // A tab switch may have revoked a snapshot while we were encoding it.
    // Check once more before committing the (non-cancellable) framed write.
    if let Some(request) = sent.as_ref()
        && request.action().is_none()
    {
        let Some(channel) = stage.get_svc_processor_mut::<CliprdrClient>() else {
            return Ok(());
        };
        let failed = channel
            .submit_format_data(OwnedFormatDataResponse::new_error())
            .map_err(|_| Failure::Stream)?;
        let bytes = stage
            .process_svc_processor_messages(failed)
            .map_err(|_| Failure::Stream)?;
        return write_frame(stream, &bytes, monitor).await;
    }
    write_frame(stream, &bytes, monitor).await?;
    if let Some(request) = sent {
        request.finish(Ok(ClipboardResult::Sent));
    }
    Ok(())
}

impl CliprdrBackend for TextClipboard {
    fn max_message_size(&self) -> Option<usize> {
        // Bound SVC reassembly before any remote format/data parsing while leaving
        // headroom so oversized remote text reports TooLarge instead of dropping the session.
        Some(MAX_SVC_MESSAGE_SIZE)
    }
    fn temporary_directory(&self) -> &str {
        ""
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::empty()
    }
    fn on_ready(&mut self) {}
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_request_format_list(&mut self) {
        self.initialize = true;
        self.remote_text = false;
        self.awaiting_data = false;
        self.awaiting_offer = false;
        self.offer_accepted = false;
        self.requested = None;
        self.pending = None;
    }
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        self.pending = None;
        self.offer_accepted = false;
        self.remote_text = formats.iter().any(|f| f.id() == TEXT && f.name().is_none())
            && !formats.iter().any(|f| {
                f.id() == ClipboardFormatId::CF_HDROP
                    || f.name() == Some(&ClipboardFormatName::FILE_LIST)
            });
    }
    fn on_format_list_response(&mut self, ok: bool) {
        if std::mem::take(&mut self.awaiting_offer)
            && matches!(
                self.pending.as_ref().and_then(Request::action).as_deref(),
                Some(ClipboardAction::Send(_))
            )
        {
            self.offer_accepted = ok;
            if !ok {
                self.pending = None;
            }
        }
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        self.requested = Some(request.format);
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if !std::mem::take(&mut self.awaiting_data) {
            return;
        }
        if matches!(
            self.pending.as_ref().and_then(Request::action).as_deref(),
            Some(ClipboardAction::Receive)
        ) && let Some(request) = self.pending.take()
        {
            request.finish(decode_text(response).map(ClipboardResult::Received));
        }
    }
    // File streaming and locking are never negotiated or initiated.
    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}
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

    #[test]
    fn channel_reinit_clears_inflight_clipboard_flags() {
        let mut backend = TextClipboard {
            remote_text: true,
            awaiting_data: true,
            awaiting_offer: true,
            offer_accepted: true,
            requested: Some(TEXT),
            ..Default::default()
        };
        backend.on_request_format_list();
        assert!(backend.initialize);
        assert!(!backend.remote_text);
        assert!(!backend.awaiting_data);
        assert!(!backend.awaiting_offer);
        assert!(!backend.offer_accepted);
        assert!(backend.requested.is_none());
    }
}
