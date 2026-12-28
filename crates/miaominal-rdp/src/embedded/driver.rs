use super::{Button, Failure, Frame, Input, Stage, connect::Stream};
use ironrdp::{
    connector::{
        ConnectionResult, DesktopSize,
        connection_activation::{ConnectionActivationFactory, ConnectionActivationState},
    },
    core::WriteBuf,
    graphics::image_processing::PixelFormat,
    input::{Database, MouseButton, MousePosition, Operation},
    pdu::{input::fast_path::FastPathInputEvent, rdp::capability_sets::InputFlags},
    session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput, image::DecodedImage},
};
use ironrdp_tokio::FramedWrite;
use std::time::{Duration, Instant};
use tokio::{
    sync::{mpsc, watch},
    time::{self, timeout},
};

fn surface(size: DesktopSize, flags: InputFlags) -> Result<DecodedImage, Failure> {
    if !flags.intersects(InputFlags::FASTPATH_INPUT | InputFlags::FASTPATH_INPUT_2) {
        return Err(Failure::UnsupportedInput);
    }
    // Bound the decoder and texture allocations even when the peer changes resolution.
    if !(1..=4096).contains(&size.width)
        || !(1..=4096).contains(&size.height)
        || u32::from(size.width) * u32::from(size.height) > 4096 * 2160
    {
        return Err(Failure::UnsupportedDisplay);
    }
    Ok(DecodedImage::new(
        PixelFormat::BgrA32,
        size.width,
        size.height,
    ))
}

fn events(input: Input, db: &mut Database) -> Vec<FastPathInputEvent> {
    use Operation::*;
    let position = |x, y| MouseMove(MousePosition { x, y });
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
        Input::Release => db.release_all(),
    }
    .into_vec()
}

pub(super) async fn drive(
    mut stream: Stream,
    connection: ConnectionResult,
    mut input: mpsc::Receiver<Input>,
    frames: &mpsc::Sender<Frame>,
    mut visibility: watch::Receiver<bool>,
) -> Result<(), Failure> {
    let mut image = surface(connection.desktop_size, connection.input_flags)?;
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
    let mut dirty = false;
    let mut visible = *visibility.borrow_and_update();
    let mut next = time::Instant::now();
    let mut first_frame = Some(next + Duration::from_secs(30));
    loop {
        // read_pdu retains incomplete reads on cancellation. All protocol deltas
        // are processed in wire order, even when the consumer is hidden or busy.
        let output = tokio::select! {
            changed = visibility.changed() => {
                if changed.is_err() { return Ok(()); }
                visible = *visibility.borrow_and_update();
                continue;
            }
            _ = time::sleep_until(first_frame.unwrap_or(next)), if first_frame.is_some() => return Err(Failure::Timeout(Stage::Connected)),
            _ = time::sleep_until(next), if dirty && visible => {
                next = time::Instant::now() + Duration::from_millis(33);
                if let Ok(slot) = frames.try_reserve() {
                    let start = Instant::now();
                    let bgra = image.data().to_vec();
                    slot.send(Frame {
                        width: image.width(),
                        height: image.height(),
                        bgra,
                        copy_time: start.elapsed(),
                    });
                    dirty = false;
                }
                continue;
            }
            event = input.recv() => {
                let Some(event) = event else {return Ok(())};
                stage.process_fastpath_input(&mut image, &events(event, &mut db))
            }
            packet = stream.read_pdu() => {
                let (action, bytes) = packet.map_err(|_| Failure::Stream)?;
                stage.process(&mut image, action, &bytes, stream.last_read_at())
            }
        }.map_err(|_| Failure::Stream)?;
        for event in output {
            match event {
                ActiveStageOutput::ResponseFrame(bytes) => {
                    timeout(Duration::from_secs(15), stream.write_all(&bytes))
                        .await
                        .map_err(|_| Failure::Timeout(Stage::Connected))?
                        .map_err(|_| Failure::Stream)?;
                }
                ActiveStageOutput::GraphicsUpdate(_) => {
                    dirty = true;
                    first_frame = None;
                }
                ActiveStageOutput::Terminate(_) => return Ok(()),
                ActiveStageOutput::ServerRedirection(_) => return Err(Failure::Redirect),
                ActiveStageOutput::DeactivateAll => {
                    image = timeout(
                        Duration::from_secs(20),
                        reactivate(&mut stream, &mut stage, &connection.activation_factory),
                    )
                    .await
                    .map_err(|_| Failure::Timeout(Stage::Activating))??;
                    first_frame = Some(time::Instant::now() + Duration::from_secs(30));
                    dirty = false;
                }
                _ => {}
            }
        }
    }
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
