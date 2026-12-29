use super::Failure;
use ironrdp_rdpecam::{
    client::{CameraBackend, SampleSink},
    pdu::{ErrorCode, MediaFormat, MediaType, StartStreamInfo, StreamDescription},
};
use std::{ffi::c_void, sync::mpsc, thread, time::Duration};

unsafe extern "C" {
    fn miaominal_authorize_capture(video: bool) -> bool;
    fn miaominal_camera_start() -> *mut c_void;
    fn miaominal_camera_read(camera: *mut c_void, buffer: *mut u8, capacity: usize) -> usize;
    fn miaominal_camera_stop(camera: *mut c_void);
}

pub(super) async fn authorize(video: bool) -> Result<(), Failure> {
    // SAFETY: this function takes only a device kind and runs off the main thread.
    match tokio::task::spawn_blocking(move || unsafe { miaominal_authorize_capture(video) }).await {
        Ok(true) => Ok(()),
        _ => Err(Failure::DevicePermission),
    }
}

struct Stream {
    stop: mpsc::Sender<()>,
    worker: thread::JoinHandle<()>,
}

#[derive(Default)]
pub(super) struct Camera(Option<Stream>);

fn format() -> MediaType {
    MediaType {
        format: MediaFormat::Mjpg,
        width: 640,
        height: 480,
        frame_rate_numerator: 15,
        frame_rate_denominator: 1,
        pixel_aspect_ratio_numerator: 1,
        pixel_aspect_ratio_denominator: 1,
        flags: MediaType::DECODING_REQUIRED,
    }
}

impl Camera {
    fn stop(&mut self) {
        if let Some(stream) = self.0.take() {
            let _ = stream.stop.send(());
            let _ = stream.worker.join();
        }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop();
    }
}

impl CameraBackend for Camera {
    fn activate(&mut self) -> Result<(), ErrorCode> {
        Ok(())
    }
    fn deactivate(&mut self) -> Result<(), ErrorCode> {
        self.stop_streams()
    }
    fn streams(&mut self) -> Result<Vec<StreamDescription>, ErrorCode> {
        Ok(vec![StreamDescription::color(true, false)])
    }
    fn media_types(&mut self, index: u8) -> Result<Vec<MediaType>, ErrorCode> {
        Ok(vec![self.current_media_type(index)?])
    }
    fn current_media_type(&mut self, index: u8) -> Result<MediaType, ErrorCode> {
        if index != 0 {
            return Err(ErrorCode::InvalidStreamNumber);
        }
        Ok(format())
    }
    fn start_streams(
        &mut self,
        streams: &[StartStreamInfo],
        sink: SampleSink,
    ) -> Result<(), ErrorCode> {
        if !matches!(streams, [stream] if stream.stream_index == 0 && stream.media_type == format())
        {
            return Err(ErrorCode::InvalidMediaType);
        }
        self.stop();
        let (stop, stopped) = mpsc::channel();
        let (ready, started) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("rdp-camera".into())
            .spawn(move || {
                // SAFETY: this worker is the sole owner of the retained camera.
                let camera = unsafe { miaominal_camera_start() };
                let _ = ready.send(!camera.is_null());
                if camera.is_null() {
                    return;
                }
                let mut jpeg = vec![0; 1024 * 1024];
                while sink.is_active()
                    && matches!(
                        stopped.recv_timeout(Duration::from_millis(67)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    )
                {
                    if sink.pending_requests(0) == 0 {
                        continue;
                    }
                    // SAFETY: the bridge copies at most capacity bytes before returning.
                    let len =
                        unsafe { miaominal_camera_read(camera, jpeg.as_mut_ptr(), jpeg.len()) };
                    if len != 0 {
                        sink.send_sample(0, jpeg[..len].to_vec());
                    }
                }
                // SAFETY: balances the retained handle from camera_start exactly once.
                unsafe { miaominal_camera_stop(camera) };
            })
            .map_err(|_| ErrorCode::Unexpected)?;
        self.0 = Some(Stream { stop, worker });
        if started.recv_timeout(Duration::from_secs(4)) != Ok(true) {
            self.stop();
            return Err(ErrorCode::NotInitialized);
        }
        Ok(())
    }
    fn stop_streams(&mut self) -> Result<(), ErrorCode> {
        self.stop();
        Ok(())
    }
    fn shutdown(&mut self) {
        self.stop();
    }
}
