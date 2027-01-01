use super::{
    Button, ClipboardError, Failure, Frame, Input, PointerBitmap, PointerSender, PointerUpdate,
    ResolutionRequest, Stage, TILE_SIZE, TilePatch, clipboard, connect::Stream,
};
use ironrdp::{
    connector::{
        ConnectionResult, DesktopSize,
        connection_activation::{ConnectionActivationFactory, ConnectionActivationState},
    },
    core::WriteBuf,
    graphics::{image_processing::PixelFormat, pointer::DecodedPointer},
    input::{Database, MouseButton, MousePosition, Operation},
    pdu::{
        geometry::InclusiveRectangle,
        input::fast_path::FastPathInputEvent,
        rdp::{
            capability_sets::InputFlags,
            server_error_info::{ErrorInfo, ProtocolIndependentCode},
        },
    },
    session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput, image::DecodedImage},
};
use ironrdp_tokio::FramedWrite;
use std::time::{Duration, Instant};
use tokio::{
    sync::{mpsc, watch},
    time::{self, timeout},
};

const MAX_EDGE: u16 = 4096;
const MAX_AREA: u32 = 4096 * 2160;
const MAX_POINTER_EDGE: u16 = 256;
const FRAME_INTERVAL: Duration = Duration::from_millis(16);
const FRAME_RETRY: Duration = Duration::from_millis(4);
const SUPPORTED_SCALE_FACTORS: [u32; 12] = [
    100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500,
];

/// Snap a host DPI percentage (e.g. 200 for macOS 2x Retina) to the closest
/// MS-RDPBCGR / MS-RDPEDISP scale factor step (100–500).
pub(super) fn display_scale_factor(percent: u32) -> Option<u32> {
    if percent < 50 {
        return None;
    }
    SUPPORTED_SCALE_FACTORS
        .into_iter()
        .min_by_key(|&step| step.abs_diff(percent))
}

// Preserve the viewport aspect ratio, including portrait monitors. MS-RDPEDISP
// requires an even width and dimensions >= 200. Never ask for a surface that
// our own decoder would reject; tiny/minimized windows just scale locally.
pub(super) fn display_size((w, h): (u16, u16)) -> Option<(u16, u16)> {
    if w < 200 || h < 200 {
        return None;
    }
    let scale = (f64::from(MAX_EDGE) / f64::from(w.max(h)))
        .min((f64::from(MAX_AREA) / (f64::from(w) * f64::from(h))).sqrt())
        .min(1.);
    let width = (f64::from(w) * scale) as u16 & !1;
    let height = (f64::from(h) * scale) as u16;
    (width >= 200 && height >= 200).then_some((width, height))
}

fn validate_surface_size(width: u16, height: u16) -> Result<(), Failure> {
    if !(1..=MAX_EDGE).contains(&width)
        || !(1..=MAX_EDGE).contains(&height)
        || u32::from(width) * u32::from(height) > MAX_AREA
    {
        return Err(Failure::UnsupportedDisplay);
    }
    Ok(())
}

fn surface(size: DesktopSize, flags: InputFlags) -> Result<DecodedImage, Failure> {
    if !flags.intersects(InputFlags::FASTPATH_INPUT | InputFlags::FASTPATH_INPUT_2) {
        return Err(Failure::UnsupportedInput);
    }
    // Bound the decoder and texture allocations even when the peer changes resolution.
    validate_surface_size(size.width, size.height)?;
    Ok(DecodedImage::new(
        PixelFormat::BgrA32,
        size.width,
        size.height,
    ))
}

/// Tracks dirty 256×256 tiles across the current framebuffer so only modified
/// regions are copied and uploaded to the GPU.
struct TileGrid {
    width: u16,
    height: u16,
    cols: u16,
    rows: u16,
    dirty: Vec<bool>,
    full_reset: bool,
    has_dirty: bool,
}

impl TileGrid {
    fn new(width: u16, height: u16) -> Self {
        let cols = width.div_ceil(TILE_SIZE);
        let rows = height.div_ceil(TILE_SIZE);
        Self {
            width,
            height,
            cols,
            rows,
            dirty: vec![false; usize::from(cols) * usize::from(rows)],
            full_reset: true,
            has_dirty: false,
        }
    }

    fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }

    fn reset(&mut self, width: u16, height: u16) {
        *self = Self::new(width, height);
    }

    fn mark_all(&mut self) {
        self.dirty.fill(true);
        self.has_dirty = !self.dirty.is_empty();
    }

    fn mark_rect(&mut self, rect: InclusiveRectangle) {
        if self.width == 0 || self.height == 0 || rect.left > rect.right || rect.top > rect.bottom {
            return;
        }
        let left = rect.left.min(self.width - 1);
        let top = rect.top.min(self.height - 1);
        let right = rect.right.min(self.width - 1);
        let bottom = rect.bottom.min(self.height - 1);
        let col_start = left / TILE_SIZE;
        let col_end = right / TILE_SIZE;
        let row_start = top / TILE_SIZE;
        let row_end = bottom / TILE_SIZE;
        let cols = usize::from(self.cols);
        for row in row_start..=row_end {
            let row_offset = usize::from(row) * cols;
            for col in col_start..=col_end {
                self.dirty[row_offset + usize::from(col)] = true;
            }
        }
        self.has_dirty = true;
    }

    fn extract(&self, image: &DecodedImage) -> Frame {
        let start = Instant::now();
        let stride = image.stride();
        let bpp = image.bytes_per_pixel();
        let data = image.data();
        let mut tiles = Vec::new();
        let cols = usize::from(self.cols);
        for row in 0..self.rows {
            let y = row * TILE_SIZE;
            let tile_h = (self.height - y).min(TILE_SIZE);
            let row_offset = usize::from(row) * cols;
            for col in 0..self.cols {
                if !self.full_reset && !self.dirty[row_offset + usize::from(col)] {
                    continue;
                }
                let x = col * TILE_SIZE;
                let tile_w = (self.width - x).min(TILE_SIZE);
                let row_bytes = usize::from(tile_w) * bpp;
                let mut bgra = Vec::with_capacity(row_bytes * usize::from(tile_h));
                for dy in 0..usize::from(tile_h) {
                    let src_offset = (usize::from(y) + dy) * stride + usize::from(x) * bpp;
                    bgra.extend_from_slice(&data[src_offset..src_offset + row_bytes]);
                }
                tiles.push(TilePatch {
                    col,
                    row,
                    x,
                    y,
                    width: tile_w,
                    height: tile_h,
                    bgra,
                });
            }
        }
        Frame {
            width: self.width,
            height: self.height,
            tile_size: TILE_SIZE,
            full_reset: self.full_reset,
            tiles,
            copy_time: start.elapsed(),
        }
    }

    fn clear_dirty(&mut self) {
        self.dirty.fill(false);
        self.full_reset = false;
        self.has_dirty = false;
    }
}

fn decode_pointer_bitmap(pointer: &DecodedPointer) -> Option<PointerBitmap> {
    if pointer.width == 0
        || pointer.height == 0
        || pointer.width > MAX_POINTER_EDGE
        || pointer.height > MAX_POINTER_EDGE
    {
        return None;
    }
    let expected = usize::from(pointer.width) * usize::from(pointer.height) * 4;
    if pointer.bitmap_data.len() != expected {
        return None;
    }
    // IronRDP decodes pointers in RGBA; GPUI RenderImage uploads BGRA.
    let mut bgra = Vec::with_capacity(expected);
    let (pixels, _) = pointer.bitmap_data.as_chunks::<4>();
    for &[r, g, b, a] in pixels {
        bgra.extend_from_slice(&[b, g, r, a]);
    }
    Some(PointerBitmap {
        width: pointer.width,
        height: pointer.height,
        hotspot_x: pointer.hotspot_x.min(pointer.width - 1),
        hotspot_y: pointer.hotspot_y.min(pointer.height - 1),
        bgra,
    })
}

fn events(input: Input, db: &mut Database, image: &DecodedImage) -> Vec<FastPathInputEvent> {
    use Operation::*;
    // A DeactivateAll or EGFX ResetGraphics may have replaced the remote surface
    // while input for the preceding frame was queued. Never send out-of-range coordinates.
    let position = |x: u16, y: u16| {
        MouseMove(MousePosition {
            x: x.min(image.width().saturating_sub(1)),
            y: y.min(image.height().saturating_sub(1)),
        })
    };
    match input {
        Input::Move(x, y) => db.apply([position(x, y)]),
        Input::Button(button, down, x, y) => {
            let button = match button {
                Button::Left => MouseButton::Left,
                Button::Right => MouseButton::Right,
                Button::Middle => MouseButton::Middle,
            };
            db.apply([
                position(x, y),
                if down {
                    MouseButtonPressed(button)
                } else {
                    MouseButtonReleased(button)
                },
            ])
        }
        Input::Wheel(rotation_units, is_vertical, x, y) => db.apply([
            position(x, y),
            Operation::WheelRotations(ironrdp::input::WheelRotations {
                is_vertical,
                rotation_units,
            }),
        ]),
        Input::Key(code, down) => db.apply([if down {
            KeyPressed(code.into())
        } else {
            KeyReleased(code.into())
        }]),
        Input::Unicode(ch) => db.apply([UnicodeKeyPressed(ch), UnicodeKeyReleased(ch)]),
        Input::SyncLocks {
            caps_lock,
            num_lock,
        } => return vec![ironrdp::input::synchronize_event(false, num_lock, caps_lock, false)],
        Input::CtrlAltDel => {
            let mut keys = db.release_all();
            let (ctrl, alt, del) = (0x1du16.into(), 0x38u16.into(), 0xe053u16.into());
            keys.extend(db.apply([
                KeyPressed(ctrl),
                KeyPressed(alt),
                KeyPressed(del),
                KeyReleased(del),
                KeyReleased(alt),
                KeyReleased(ctrl),
            ]));
            keys
        }
        Input::Release => db.release_all(),
    }
    .into_vec()
}

// A peer can end a session cleanly when a different client takes over.
// Keep the structured reason and never forward server text to the UI.
fn remote_disconnect(info: Option<ErrorInfo>) -> Failure {
    match info {
        Some(ErrorInfo::ProtocolIndependentCode(
            ProtocolIndependentCode::DisconnectedByOtherconnection,
        )) => Failure::SessionReplaced,
        _ => Failure::RemoteDisconnect,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn drive(
    mut stream: Stream,
    connection: ConnectionResult,
    mut input: mpsc::Receiver<Input>,
    frames: &mpsc::Sender<Frame>,
    pointers: &PointerSender,
    mut visibility: watch::Receiver<bool>,
    mut sizes: watch::Receiver<ResolutionRequest>,
    mut transfers: watch::Receiver<Option<clipboard::Request>>,
    mut media: mpsc::Receiver<super::media::Packet>,
    mut monitor: super::quality::Monitor,
) -> Result<(), Failure> {
    monitor.start(&stream, connection.network_characteristics);
    let mut sample_tick = time::interval_at(
        time::Instant::now() + Duration::from_secs(1),
        Duration::from_secs(1),
    );
    sample_tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut image = surface(connection.desktop_size, connection.input_flags)?;
    let mut tiles = TileGrid::new(image.width(), image.height());
    let mut stage = ActiveStageBuilder {
        static_channels: connection.static_channels,
        user_channel_id: connection.user_channel_id,
        io_channel_id: connection.io_channel_id,
        message_channel_id: connection.message_channel_id,
        share_id: connection.share_id,
        compression_type: connection.compression_type,
        enable_server_pointer: connection.enable_server_pointer,
        pointer_software_rendering: connection.pointer_software_rendering,
    }
    .build();
    let mut db = Database::new();
    let mut visible = *visibility.borrow_and_update();
    let mut next = time::Instant::now();
    let mut first_frame = Some(next + Duration::from_secs(30));
    let mut resize_at = None;
    let mut last_scale: Option<u32> = None;
    loop {
        let clipboard_at = clipboard::deadline(&mut stage);
        let resize_ready = resize_at.is_some()
            && visible
            && first_frame.is_none()
            && clipboard_at.is_none()
            && !db.mouse_buttons_state().any()
            && stage.display_control_ready() == Some(true);
        // read_pdu retains incomplete reads on cancellation. All protocol deltas
        // are processed in wire order, even when the consumer is hidden or busy.
        let output = tokio::select! {
            _ = sample_tick.tick() => {
                monitor.publish(&stream);
                continue;
            }
            changed = visibility.changed() => {
                if changed.is_err() { return Ok(()); }
                visible = *visibility.borrow_and_update();
                if !visible {
                    clipboard::hide(&mut stage);
                }
                continue;
            }
            changed = sizes.changed() => {
                if changed.is_err() { return Ok(()); }
                resize_at = sizes.borrow_and_update().map(|_| time::Instant::now() + Duration::from_millis(350));
                continue;
            }
            // Keep the latest size until Display Control is ready. On unsupported
            // servers no request is sent and the client keeps fitting locally.
            _ = time::sleep_until(resize_at.unwrap_or(next)), if resize_ready => {
                resize_at = None;
                let Some((w, h, scale)) = *sizes.borrow() else { continue; };
                if (w, h) == (image.width(), image.height()) && scale == last_scale { continue; }
                let Some(Ok(bytes)) = stage.encode_resize(w.into(), h.into(), scale, None) else { continue; };
                last_scale = scale;
                Ok(vec![ActiveStageOutput::ResponseFrame(bytes)])
            }
            _ = time::sleep_until(clipboard_at.unwrap_or(next)), if clipboard_at.is_some() => {
                clipboard::expire(&mut stage);
                continue;
            }
            // Only a destination supplied by the local receiver can start
            // file reads. Waiting for a drop must not block RDP input/video.
            _ = clipboard::destination(&mut stage) => Ok(Vec::new()),
            changed = transfers.changed() => {
                if changed.is_err() { return Ok(()); }
                let request = transfers.borrow_and_update().clone();
                clipboard::start(&mut stage, request.filter(|_| *visibility.borrow()));
                Ok(Vec::new())
            }
            _ = time::sleep_until(first_frame.unwrap_or(next)), if first_frame.is_some() => return Err(Failure::Timeout(Stage::Connected)),
            _ = time::sleep_until(next), if tiles.has_dirty && visible => {
                if let Ok(slot) = frames.try_reserve() {
                    let frame = tiles.extract(&image);
                    slot.send(frame);
                    monitor.frames += 1;
                    // Only clear dirty tiles after handing them to the UI so no patch is ever lost.
                    tiles.clear_dirty();
                    next = time::Instant::now() + FRAME_INTERVAL;
                } else {
                    next = time::Instant::now() + FRAME_RETRY;
                }
                continue;
            }
            Some(packet) = media.recv() => {
                let Some(messages)=packet.into_messages(&stage) else {continue;};
                stage.encode_dvc_messages(messages).map(|bytes| vec![ActiveStageOutput::ResponseFrame(bytes)])
            }
            event = input.recv() => {
                let Some(event) = event else {return Ok(())};
                let input = events(event, &mut db, &image);
                stage.process_fastpath_input(&mut image, &input)
            }
            packet = stream.read_pdu() => {
                let (action, bytes) = packet.map_err(|_| Failure::Stream)?;
                monitor.received += bytes.len() as u64;
                stage.process(&mut image, action, &bytes, stream.last_read_at())
            }
        }.map_err(|_| Failure::Stream)?;
        // Handle EGFX ResetGraphics output resize before folding damage rects into the tile grid.
        if let Some((w, h)) = stage.take_graphics_output_reset() {
            validate_surface_size(w, h)?;
            tiles.reset(w, h);
        } else if (image.width(), image.height()) != tiles.size() {
            validate_surface_size(image.width(), image.height())?;
            tiles.reset(image.width(), image.height());
        }
        let damage_regions = stage.take_damage_regions();
        let has_exact_damage = !damage_regions.is_empty();
        for rect in damage_regions {
            tiles.mark_rect(rect);
        }
        for event in output {
            match event {
                ActiveStageOutput::AutoDetect(report) => monitor.report(report),
                ActiveStageOutput::ResponseFrame(bytes) => {
                    write_frame(&mut stream, &bytes, &mut monitor).await?
                }
                ActiveStageOutput::GraphicsUpdate(rect) => {
                    if !has_exact_damage {
                        tiles.mark_rect(rect);
                    } else if tiles.full_reset {
                        tiles.mark_all();
                    }
                    first_frame = None;
                }
                ActiveStageOutput::PointerDefault => {
                    pointers.send(PointerUpdate::Default);
                }
                ActiveStageOutput::PointerHidden => {
                    pointers.send(PointerUpdate::Hidden);
                }
                ActiveStageOutput::PointerPosition { x, y } => {
                    pointers.send(PointerUpdate::Position { x, y });
                }
                ActiveStageOutput::PointerBitmap(pointer) => {
                    if let Some(bitmap) = decode_pointer_bitmap(&pointer) {
                        pointers.send(PointerUpdate::Bitmap(bitmap));
                    }
                }
                ActiveStageOutput::Terminate(_) => {
                    return Err(remote_disconnect(stage.take_server_error_info()));
                }
                ActiveStageOutput::ServerRedirection(_) => return Err(Failure::Redirect),
                ActiveStageOutput::DeactivateAll => {
                    clipboard::reset(&mut stage, ClipboardError::Unavailable);
                    image = timeout(
                        Duration::from_secs(20),
                        reactivate(&mut stream, &mut stage, &connection.activation_factory),
                    )
                    .await
                    .map_err(|_| Failure::Timeout(Stage::Activating))??;
                    tiles.reset(image.width(), image.height());
                    pointers.send(PointerUpdate::Default);
                    first_frame = Some(time::Instant::now() + Duration::from_secs(30));
                }
                _ => {}
            }
        }
        clipboard::respond(&mut stage, &mut stream, &mut monitor).await?;
    }
}

pub(super) async fn write_frame(
    stream: &mut Stream,
    bytes: &[u8],
    monitor: &mut super::quality::Monitor,
) -> Result<(), Failure> {
    if bytes.is_empty() {
        return Ok(());
    }
    timeout(Duration::from_secs(15), stream.write_all(bytes))
        .await
        .map_err(|_| Failure::Timeout(Stage::Connected))?
        .map_err(|_| Failure::Stream)?;
    monitor.sent += bytes.len() as u64;
    Ok(())
}

async fn reactivate(
    stream: &mut Stream,
    stage: &mut ActiveStage,
    factory: &ConnectionActivationFactory,
) -> Result<DecodedImage, Failure> {
    let mut activation = factory.create();
    let mut buffer = WriteBuf::new();
    loop {
        ironrdp_tokio::single_sequence_step(stream, &mut activation, &mut buffer)
            .await
            .map_err(|_| Failure::At(Stage::Activating))?;
        match activation.connection_activation_state() {
            ConnectionActivationState::Redirected { .. } => return Err(Failure::Redirect),
            ConnectionActivationState::Finalized {
                desktop_size,
                share_id,
                input_flags,
                enable_server_pointer,
                pointer_software_rendering,
                static_channel_chunk_size,
                ..
            } => {
                if !stage.reactivate(
                    activation.io_channel_id(),
                    activation.user_channel_id(),
                    share_id,
                    enable_server_pointer,
                    pointer_software_rendering,
                    static_channel_chunk_size,
                ) {
                    return Err(Failure::At(Stage::Activating));
                }
                return surface(desktop_size, input_flags);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_explicit_takeover_is_reported_as_another_connection() {
        assert_eq!(
            remote_disconnect(Some(ErrorInfo::from(5))),
            Failure::SessionReplaced
        );
        for reason in [
            None,
            Some(ErrorInfo::from(3)),
            Some(ErrorInfo::Unknown(0xffff)),
        ] {
            assert_eq!(remote_disconnect(reason), Failure::RemoteDisconnect);
        }
    }

    #[test]
    fn tile_grid_tracks_only_touched_tiles_and_preserves_partial_edges() {
        let image = DecodedImage::new(PixelFormat::BgrA32, 600, 300);
        let mut grid = TileGrid::new(600, 300);
        assert_eq!((grid.cols, grid.rows), (3, 2));
        // Initial reset emits all 6 tiles even when only one rect arrived.
        grid.mark_rect(InclusiveRectangle {
            left: 10,
            top: 10,
            right: 20,
            bottom: 20,
        });
        let first = grid.extract(&image);
        assert!(first.is_full_reset());
        assert_eq!(first.tile_count(), 6);
        grid.clear_dirty();

        // Subsequent small update touches only a single interior tile.
        grid.mark_rect(InclusiveRectangle {
            left: 260,
            top: 10,
            right: 300,
            bottom: 40,
        });
        let patch = grid.extract(&image);
        assert!(!patch.is_full_reset());
        assert_eq!(patch.tile_count(), 1);
        let tile = patch.into_tiles().into_iter().next().unwrap();
        assert_eq!((tile.col(), tile.row()), (1, 0));
        assert_eq!(tile.origin(), (256, 0));
        assert_eq!(tile.size(), (256, 256));

        // Edge tile clips cleanly to the framebuffer dimensions.
        grid.clear_dirty();
        grid.mark_rect(InclusiveRectangle {
            left: 590,
            top: 290,
            right: 700,
            bottom: 400,
        });
        let edge = grid.extract(&image);
        assert_eq!(edge.tile_count(), 1);
        let tile = edge.into_tiles().into_iter().next().unwrap();
        assert_eq!((tile.col(), tile.row()), (2, 1));
        assert_eq!(tile.origin(), (512, 256));
        assert_eq!(tile.size(), (88, 44));
        assert_eq!(tile.into_bgra().len(), 88 * 44 * 4);
    }

    #[test]
    fn decode_pointer_bitmap_converts_rgba_to_bgra_and_clamps_hotspot() {
        let pointer = DecodedPointer {
            width: 2,
            height: 1,
            hotspot_x: 5,
            hotspot_y: 0,
            bitmap_data: vec![10, 20, 30, 255, 40, 50, 60, 128],
        };
        let bitmap = decode_pointer_bitmap(&pointer).unwrap();
        assert_eq!(bitmap.size(), (2, 1));
        assert_eq!(bitmap.hotspot(), (1, 0));
        assert_eq!(bitmap.bgra(), &[30, 20, 10, 255, 60, 50, 40, 128]);

        let oversized = DecodedPointer {
            width: MAX_POINTER_EDGE + 1,
            height: 1,
            hotspot_x: 0,
            hotspot_y: 0,
            bitmap_data: vec![0; usize::from(MAX_POINTER_EDGE + 1) * 4],
        };
        assert!(decode_pointer_bitmap(&oversized).is_none());
    }
}
