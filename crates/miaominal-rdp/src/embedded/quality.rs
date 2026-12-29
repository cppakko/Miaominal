//! Passive measurements for the active RDP data channel. No extra probes or payload retention.
use super::connect::Stream;
use ironrdp::{connector::NetworkCharacteristics, pdu::rdp::autodetect::AutoDetectRequest};
use std::time::{Duration, Instant};
use tokio::{net::TcpStream, sync::watch};

#[derive(Clone, Copy, Debug, Default)]
pub struct ConnectionQuality {
    pub elapsed: Duration,
    pub tcp_rtt: Option<Duration>,
    pub server_rtt: Option<Duration>,
    pub bandwidth_kbps: Option<u32>,
    pub download_bytes_per_sec: u64,
    pub upload_bytes_per_sec: u64,
    /// Batches of changed desktop tiles delivered to the UI, not compositor refreshes.
    pub updates_per_second: f64,
}

pub(super) struct Monitor {
    samples: watch::Sender<ConnectionQuality>,
    tunneled: bool,
    started: Instant,
    previous: Instant,
    server_rtt: Option<(Instant, Duration)>,
    bandwidth: Option<(Instant, u32)>,
    pub(super) received: u64,
    pub(super) sent: u64,
    pub(super) frames: u64,
}

impl Monitor {
    pub(super) fn new(samples: watch::Sender<ConnectionQuality>, tunneled: bool) -> Self {
        let now = Instant::now();
        Self {
            samples,
            tunneled,
            started: now,
            previous: now,
            server_rtt: None,
            bandwidth: None,
            received: 0,
            sent: 0,
            frames: 0,
        }
    }

    pub(super) fn start(&mut self, stream: &Stream, network: Option<NetworkCharacteristics>) {
        if let Some(network) = network {
            self.record(network.average_rtt_ms, network.bandwidth_kbps);
        }
        self.publish(stream);
    }

    pub(super) fn report(&mut self, report: AutoDetectRequest) {
        if let AutoDetectRequest::NetworkCharacteristicsResult {
            average_rtt_ms,
            bandwidth_kbps,
            ..
        } = report
        {
            self.record(average_rtt_ms, bandwidth_kbps);
        }
    }

    fn record(&mut self, ms: u32, kbps: Option<u32>) {
        let now = Instant::now();
        self.server_rtt = Some((now, Duration::from_millis(ms.into())));
        if let Some(rate) = kbps {
            self.bandwidth = (rate > 0).then_some((now, rate));
        }
    }

    pub(super) fn publish(&mut self, stream: &Stream) {
        let tcp = stream.get_inner().0.get_ref().0;
        self.sample(Instant::now(), || tcp_rtt(tcp));
    }

    fn sample(&mut self, now: Instant, read_rtt: impl FnOnce() -> Option<Duration>) {
        // An isolated report during negotiation must not masquerade as live data forever.
        let fresh = |at: Instant| now.saturating_duration_since(at) <= Duration::from_secs(30);
        let seconds = now.duration_since(self.previous).as_secs_f64().max(0.001);
        let rate = |count: &mut u64| std::mem::take(count) as f64 / seconds;
        self.previous = now;
        self.samples.send_replace(ConnectionQuality {
            elapsed: now.duration_since(self.started),
            // With an SSH listener the local TCP socket measures only loopback.
            tcp_rtt: if self.tunneled { None } else { read_rtt() },
            server_rtt: self
                .server_rtt
                .filter(|(at, _)| fresh(*at))
                .map(|(_, value)| value),
            bandwidth_kbps: self
                .bandwidth
                .filter(|(at, _)| fresh(*at))
                .map(|(_, value)| value),
            download_bytes_per_sec: rate(&mut self.received).round() as u64,
            upload_bytes_per_sec: rate(&mut self.sent).round() as u64,
            updates_per_second: rate(&mut self.frames),
        });
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn tcp_rtt(stream: &TcpStream) -> Option<Duration> {
    use std::os::fd::AsRawFd;
    #[cfg(target_os = "macos")]
    let (mut info, option, unit) = (
        std::mem::MaybeUninit::<libc::tcp_connection_info>::zeroed(),
        libc::TCP_CONNECTION_INFO,
        Duration::from_millis(1),
    );
    #[cfg(target_os = "linux")]
    let (mut info, option, unit) = (
        std::mem::MaybeUninit::<libc::tcp_info>::zeroed(),
        libc::TCP_INFO,
        Duration::from_micros(1),
    );
    let mut len = std::mem::size_of_val(&info) as libc::socklen_t;
    // SAFETY: the socket is borrowed for this call and len is the capacity
    // of the matching platform's zero-initialized integer statistics buffer.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::IPPROTO_TCP,
            option,
            info.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if result != 0 {
        return None;
    }
    // SAFETY: all fields are integers, including zero-initialized trailing fields on older kernels.
    let info = unsafe { info.assume_init() };
    #[cfg(target_os = "macos")]
    let rtt = info.tcpi_srtt;
    #[cfg(target_os = "linux")]
    let rtt = info.tcpi_rtt;
    (rtt > 0).then(|| unit * rtt)
}

#[cfg(windows)]
fn tcp_rtt(stream: &TcpStream) -> Option<Duration> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{SIO_TCP_INFO, TCP_INFO_v0, WSAIoctl};
    let version = 0u32;
    let mut info = TCP_INFO_v0::default();
    let mut bytes = 0u32;
    let size = std::mem::size_of_val(&info) as u32;
    // SAFETY: version zero selects TCP_INFO_v0. The buffers and borrowed socket
    // live through the synchronous call, with no completion routine.
    let result = unsafe {
        WSAIoctl(
            stream.as_raw_socket() as _,
            SIO_TCP_INFO,
            (&raw const version).cast(),
            4,
            (&raw mut info).cast(),
            size,
            &mut bytes,
            std::ptr::null_mut(),
            None,
        )
    };
    (result == 0 && bytes >= size && info.RttUs > 0)
        .then(|| Duration::from_micros(info.RttUs.into()))
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn tcp_rtt(_: &TcpStream) -> Option<Duration> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_use_elapsed_time_and_clear_on_idle() {
        let (tx, rx) = watch::channel(ConnectionQuality::default());
        let mut meter = Monitor::new(tx, false);
        let start = meter.started;
        meter.received = 6000;
        meter.sent = 80;
        meter.frames = 15;
        meter.sample(start + Duration::from_secs(2), || {
            Some(Duration::from_millis(5))
        });
        let q = *rx.borrow();
        assert_eq!(
            (
                q.download_bytes_per_sec,
                q.upload_bytes_per_sec,
                q.updates_per_second
            ),
            (3000, 40, 7.5)
        );
        assert_eq!(q.tcp_rtt, Some(Duration::from_millis(5)));
        meter.sample(start + Duration::from_secs(3), || None);
        let q = *rx.borrow();
        assert_eq!(
            (
                q.download_bytes_per_sec,
                q.upload_bytes_per_sec,
                q.updates_per_second
            ),
            (0, 0, 0.)
        );
    }

    #[test]
    fn tunnels_use_only_recent_server_reports() {
        let (tx, rx) = watch::channel(ConnectionQuality::default());
        let mut meter = Monitor::new(tx, true);
        meter.report(AutoDetectRequest::netchar_result(1, 8, 4500, 20));
        let now = Instant::now();
        meter.sample(now, || panic!("loopback RTT"));
        let q = *rx.borrow();
        assert!(q.tcp_rtt.is_none());
        assert_eq!(q.server_rtt, Some(Duration::from_millis(20)));
        assert_eq!(q.bandwidth_kbps, Some(4500));
        meter.sample(now + Duration::from_secs(31), || None);
        assert!(rx.borrow().server_rtt.is_none());
        assert!(rx.borrow().bandwidth_kbps.is_none());
    }
}
