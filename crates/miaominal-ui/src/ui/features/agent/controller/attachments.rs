use super::*;
use super::{AgentController, AppCommand};
use base64::Engine as _;
use gpui_kit::{Context, ImageFormat, Window};
use miaominal_core::chat_attachment::{
    ChatAttachment, ChatAttachmentContent, ChatImage, ChatTextFile, MAX_ATTACHMENTS_PER_MESSAGE,
    MAX_IMAGE_DIMENSION, MAX_IMAGE_SIZE_BYTES, MAX_TEXT_FILE_SIZE_BYTES,
};
use std::path::{Path, PathBuf};

type IngestResult = std::result::Result<ChatAttachment, AttachmentError>;

#[derive(Debug, Default)]
struct AttachmentIngestOutcome {
    status: Option<String>,
    error_notification: Option<String>,
}

#[derive(Debug, Clone)]
struct AttachmentError {
    filename: String,
    kind: AttachmentErrorKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttachmentErrorKind {
    UnsupportedType,
    TooLarge,
    ReadFailed,
    ImageDecodeFailed,
    InvalidText,
}

impl AttachmentError {
    fn new(filename: String, kind: AttachmentErrorKind) -> Self {
        Self { filename, kind }
    }
}

impl AgentController {
    pub(in crate::ui) fn open_attachment_picker(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.session_agent().is_busy() {
            return;
        }

        self.attachment_picker_revision = self.attachment_picker_revision.wrapping_add(1);
        let revision = self.attachment_picker_revision;
        let (session_id, request_id) = {
            let state = self.session_agent();
            (state.session_id.clone(), state.turn_marker())
        };
        let dialog = rfd::AsyncFileDialog::new().set_parent(window);
        let dialog = if self.allows_images() {
            dialog
                .add_filter("All files", &["*"])
                .add_filter("Images", &["png", "jpg", "jpeg", "gif", "webp", "bmp"])
        } else {
            dialog
        };
        let dialog = dialog.add_filter(
            "Text files",
            &[
                "txt", "md", "rs", "py", "js", "ts", "jsx", "tsx", "json", "yaml", "yml", "toml",
                "xml", "html", "css", "c", "cpp", "h", "hpp", "go", "java", "sh", "bash", "sql",
                "csv", "log", "ini", "cfg", "env", "diff", "patch",
            ],
        );
        self.attachment_picker_task = Some(cx.spawn(async move |this, cx| {
            let files = match dialog.pick_files().await {
                Some(files) if !files.is_empty() => files
                    .into_iter()
                    .map(|file| file.path().to_path_buf())
                    .collect(),
                _ => Vec::new(),
            };
            let _ = this.update(cx, |controller, cx| {
                let target_matches = {
                    let state = controller.session_agent();
                    attachment_picker_target_matches(
                        revision,
                        controller.attachment_picker_revision,
                        session_id.as_deref(),
                        state.session_id.as_deref(),
                        request_id,
                        state.turn_marker(),
                    )
                };
                if !target_matches {
                    return;
                }
                controller.attachment_picker_task = None;
                if !files.is_empty() {
                    controller.ingest_attachment_paths_and_report(files, cx);
                }
            });
        }));
    }

    pub(in crate::ui) fn ingest_attachment_paths_and_report(
        &mut self,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.ingest_background(
            move || {
                paths
                    .iter()
                    .take(MAX_ATTACHMENTS_PER_MESSAGE + 1)
                    .map(|path| build_attachment_from_path(path))
                    .collect()
            },
            cx,
        );
    }

    pub(in crate::ui) fn ingest_clipboard_image_and_report(
        &mut self,
        format: ImageFormat,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        let extension = gpui_image_format_to_extension(format);
        self.ingest_background(
            move || {
                vec![build_image_attachment(
                    &format!("pasted.{extension}"),
                    extension,
                    &bytes,
                )]
            },
            cx,
        );
    }

    pub(in crate::ui) fn remove_pending_attachment_and_report(
        &mut self,
        attachment_id: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(status) = self.remove_pending_attachment(attachment_id, cx) {
            cx.emit(AppCommand::Feedback(status));
            cx.notify();
        }
    }

    fn apply_attachment_ingest_outcome(
        &self,
        outcome: AttachmentIngestOutcome,
        cx: &mut Context<Self>,
    ) {
        let changed = outcome.status.is_some() || outcome.error_notification.is_some();
        if let Some(status) = outcome.status {
            cx.emit(AppCommand::Feedback(status));
        }
        if let Some(message) = outcome.error_notification {
            let title = i18n::string("notifications.attachment.title");
            let notification = error_notification(title, message);
            if let Some(window_handle) = cx.active_window()
                && let Err(error) = window_handle.update(cx, move |_, window, cx| {
                    crate::ui::components::notifications::push_app_notification(
                        window,
                        notification,
                        cx,
                    );
                })
            {
                log::debug!("failed to show attachment notification: {error:?}");
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn ingest_background(
        &mut self,
        work: impl FnOnce() -> Vec<IngestResult> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.session_agent().is_busy() {
            return;
        }
        let generation = self.history_load;
        let marker = self.session_agent().turn_marker();
        let owner = self.session_agent().session_id.clone();
        let task = cx.background_executor().spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let results = task.await;
            let _ = this.update(cx, |controller, cx| {
                let state = controller.session_agent();
                if controller.history_load != generation
                    || state.is_busy()
                    || marker != state.turn_marker()
                    || (owner.is_some() && owner != state.session_id)
                {
                    return;
                }
                drop(state);
                let mut attachments = Vec::new();
                let mut first_error = None;
                for result in results {
                    match result {
                        Ok(attachment) => attachments.push(attachment),
                        Err(err) if first_error.is_none() => first_error = Some(err),
                        Err(_) => {}
                    }
                }
                let error_notification = first_error.as_ref().map(attachment_error_status_message);
                let status = controller
                    .add_pending_attachments(attachments)
                    .or_else(|| error_notification.clone());
                controller.apply_attachment_ingest_outcome(
                    AttachmentIngestOutcome {
                        status,
                        error_notification,
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    fn remove_pending_attachment(
        &mut self,
        attachment_id: &str,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let state = &mut self.runtime.get_mut().foreground;
        let before = state.pending_attachments.len();
        state
            .pending_attachments
            .retain(|attachment| attachment.id != attachment_id);
        if state.pending_attachments.len() == before {
            return None;
        }

        cx.notify();
        Some(i18n::string(
            "workspace.panel.agent.messages.attachment_removed",
        ))
    }

    fn add_pending_attachments(&mut self, attachments: Vec<ChatAttachment>) -> Option<String> {
        if attachments.is_empty() {
            return None;
        }

        if attachments.iter().any(|a| a.is_image()) && !self.allows_images() {
            return Some(i18n::string(
                "workspace.panel.agent.messages.image_attachments_text_fallback",
            ));
        }
        let state = &mut self.runtime.get_mut().foreground;
        let remaining = MAX_ATTACHMENTS_PER_MESSAGE.saturating_sub(state.pending_attachments.len());
        if remaining == 0 {
            return Some(too_many_attachments_message());
        }

        let accepted = attachments.len().min(remaining);
        let surplus = attachments.len() > accepted;
        state
            .pending_attachments
            .extend(attachments.into_iter().take(accepted));
        Some(if surplus {
            too_many_attachments_message()
        } else {
            i18n::string_args(
                "workspace.panel.agent.messages.attachments_added",
                &[("count", &accepted.to_string())],
            )
        })
    }
}

fn too_many_attachments_message() -> String {
    i18n::string_args(
        "workspace.panel.agent.messages.too_many_attachments",
        &[("limit", &MAX_ATTACHMENTS_PER_MESSAGE.to_string())],
    )
}

fn build_attachment_from_path(path: &Path) -> IngestResult {
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("attachment")
        .to_string();
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .unwrap_or_default();

    let metadata = std::fs::metadata(path)
        .map_err(|_| AttachmentError::new(filename.clone(), AttachmentErrorKind::ReadFailed))?;
    let disk_size = metadata.len();
    if disk_size > MAX_IMAGE_SIZE_BYTES {
        return Err(AttachmentError::new(
            filename,
            AttachmentErrorKind::TooLarge,
        ));
    }

    let bytes = std::fs::read(path)
        .map_err(|_| AttachmentError::new(filename.clone(), AttachmentErrorKind::ReadFailed))?;

    if let Some(detected_ext) = detect_image_format_from_bytes(&bytes) {
        return build_image_attachment(&filename, detected_ext, &bytes);
    }
    if miaominal_core::chat_attachment::is_image_extension(&extension) {
        return build_image_attachment(&filename, &extension, &bytes);
    }
    if miaominal_core::chat_attachment::is_text_extension(&extension) {
        if disk_size > MAX_TEXT_FILE_SIZE_BYTES {
            return Err(AttachmentError::new(
                filename,
                AttachmentErrorKind::TooLarge,
            ));
        }
        return build_text_attachment(&filename, &extension, &bytes);
    }
    if String::from_utf8(bytes.to_vec()).is_ok() {
        if disk_size > MAX_TEXT_FILE_SIZE_BYTES {
            return Err(AttachmentError::new(
                filename,
                AttachmentErrorKind::TooLarge,
            ));
        }
        return build_text_attachment(&filename, &extension, &bytes);
    }

    Err(AttachmentError::new(
        filename,
        AttachmentErrorKind::UnsupportedType,
    ))
}

fn build_image_attachment(filename: &str, extension: &str, bytes: &[u8]) -> IngestResult {
    let decoded = image::load_from_memory(bytes)
        .or_else(|err| {
            let format = match extension {
                "png" => image::ImageFormat::Png,
                "jpg" | "jpeg" => image::ImageFormat::Jpeg,
                "gif" => image::ImageFormat::Gif,
                "webp" => image::ImageFormat::WebP,
                "bmp" => image::ImageFormat::Bmp,
                _ => return Err(err),
            };
            image::load_from_memory_with_format(bytes, format)
        })
        .map_err(|_| {
            AttachmentError::new(filename.to_string(), AttachmentErrorKind::ImageDecodeFailed)
        })?;
    let scaled = scale_image(decoded, MAX_IMAGE_DIMENSION);
    let (mime_type, encoded) = encode_scaled_image(&scaled);
    let thumbnail = make_thumbnail(&scaled, 64);
    let thumbnail_b64 = base64::engine::general_purpose::STANDARD.encode(&thumbnail);
    let data_base64 = base64::engine::general_purpose::STANDARD.encode(&encoded);
    let width = scaled.width();
    let height = scaled.height();
    let size_bytes = encoded.len() as u64;
    Ok(ChatAttachment {
        id: uuid::Uuid::new_v4().to_string(),
        filename: filename.to_string(),
        mime_type: mime_type.clone(),
        size_bytes,
        content: ChatAttachmentContent::Image(ChatImage {
            mime_type,
            data_base64,
            thumbnail_base64: thumbnail_b64,
            width,
            height,
        }),
    })
}

fn build_text_attachment(filename: &str, extension: &str, bytes: &[u8]) -> IngestResult {
    let text = String::from_utf8(bytes.to_vec()).map_err(|_| {
        AttachmentError::new(filename.to_string(), AttachmentErrorKind::InvalidText)
    })?;
    let text = miaominal_agent::toolkit::shape::redact_external(&text);
    let language = miaominal_core::chat_attachment::extension_to_language(extension);
    let mime_type = miaominal_core::chat_attachment::extension_to_mime(extension);
    let size_bytes = text.len() as u64;
    Ok(ChatAttachment {
        id: uuid::Uuid::new_v4().to_string(),
        filename: filename.to_string(),
        mime_type,
        size_bytes,
        content: ChatAttachmentContent::TextFile(ChatTextFile { text, language }),
    })
}

fn gpui_image_format_to_extension(format: gpui_kit::ImageFormat) -> &'static str {
    match format {
        gpui_kit::ImageFormat::Png => "png",
        gpui_kit::ImageFormat::Jpeg => "jpeg",
        gpui_kit::ImageFormat::Webp => "webp",
        gpui_kit::ImageFormat::Gif => "gif",
        gpui_kit::ImageFormat::Bmp => "bmp",
        _ => "png",
    }
}

fn scale_image(image: image::DynamicImage, max_dimension: u32) -> image::DynamicImage {
    let (width, height) = (image.width(), image.height());
    let longest = width.max(height);
    if longest <= max_dimension {
        return image;
    }
    let scale = max_dimension as f32 / longest as f32;
    let new_width = (width as f32 * scale).round() as u32;
    let new_height = (height as f32 * scale).round() as u32;
    image.resize(new_width, new_height, image::imageops::FilterType::Lanczos3)
}

fn detect_image_format_from_bytes(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return Some("png");
    }
    if bytes.len() >= 3 && &bytes[0..3] == b"\xff\xd8\xff" {
        return Some("jpeg");
    }
    if bytes.len() >= 4 && bytes[0..4] == *b"GIF8" {
        return Some("gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
        return Some("bmp");
    }
    None
}

fn encode_scaled_image(image: &image::DynamicImage) -> (String, Vec<u8>) {
    let has_alpha = image.color().has_alpha();
    if has_alpha {
        let mut buffer = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut buffer);
        if let Err(error) = image.write_with_encoder(encoder) {
            log::warn!("failed to encode PNG attachment: {error:?}");
        }
        ("image/png".to_string(), buffer)
    } else {
        let mut buffer = Vec::new();
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buffer, 85);
        if let Err(error) = image.write_with_encoder(encoder) {
            log::warn!("failed to encode JPEG attachment: {error:?}");
        }
        ("image/jpeg".to_string(), buffer)
    }
}

fn make_thumbnail(image: &image::DynamicImage, size: u32) -> Vec<u8> {
    let thumb = image.resize(size, size, image::imageops::FilterType::Nearest);
    let mut buffer = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut buffer);
    if let Err(error) = thumb.write_with_encoder(encoder) {
        log::warn!("failed to encode attachment thumbnail: {error:?}");
    }
    buffer
}

fn attachment_error_status_message(error: &AttachmentError) -> String {
    match error.kind {
        AttachmentErrorKind::UnsupportedType => i18n::string_args(
            "workspace.panel.agent.messages.unsupported_file_type",
            &[("filename", &error.filename)],
        ),
        AttachmentErrorKind::TooLarge => i18n::string_args(
            "workspace.panel.agent.messages.file_too_large",
            &[("filename", &error.filename)],
        ),
        AttachmentErrorKind::ReadFailed => i18n::string_args(
            "workspace.panel.agent.messages.attachment_load_failed",
            &[("filename", &error.filename)],
        ),
        AttachmentErrorKind::ImageDecodeFailed => i18n::string_args(
            "workspace.panel.agent.messages.image_decode_failed",
            &[("filename", &error.filename)],
        ),
        AttachmentErrorKind::InvalidText => i18n::string_args(
            "workspace.panel.agent.messages.invalid_text_file",
            &[("filename", &error.filename)],
        ),
    }
}

fn attachment_picker_target_matches(
    expected_revision: u64,
    revision: u64,
    expected_session_id: Option<&str>,
    session_id: Option<&str>,
    expected_request_id: u64,
    request_id: u64,
) -> bool {
    expected_revision == revision
        && expected_session_id == session_id
        && expected_request_id == request_id
}

#[cfg(test)]
mod picker_lifecycle_tests {
    use super::attachment_picker_target_matches;

    #[test]
    fn text_attachment_is_masked_before_it_reaches_the_composer() {
        let item = super::build_text_attachment("example.env", "env", b"PORT=80\nAPI_KEY=private")
            .unwrap();
        let text = &item.as_text_file().unwrap().text;
        assert!(text.contains("PORT=80") && !text.contains("private"));
    }

    #[test]
    fn picker_completion_rejects_replaced_conversations_and_new_turns() {
        assert!(attachment_picker_target_matches(
            4,
            4,
            Some("a"),
            Some("a"),
            8,
            8
        ));
        assert!(!attachment_picker_target_matches(
            4,
            5,
            Some("a"),
            Some("a"),
            8,
            8
        ));
        assert!(!attachment_picker_target_matches(
            4,
            4,
            Some("a"),
            Some("b"),
            8,
            8
        ));
        assert!(!attachment_picker_target_matches(
            4,
            4,
            Some("a"),
            Some("a"),
            8,
            9
        ));
        assert!(!attachment_picker_target_matches(4, 5, None, None, 0, 0));
    }
}
