//! Opt-in, wall-clock protocol tests. No real desktop or credentials are needed.
use super::*;
use tokio::time::{Instant, sleep};

struct Desktop {
    session: Session,
    updates: Updates,
    peer: DuplexStream,
    width: u16,
    height: u16,
}

impl Desktop {
    async fn new(width: u16, height: u16) -> Self {
        let (session, updates, mut peer) = connected(SessionOptions::default()).await;
        update(&mut peer, &[rectangle(0, width, height, -223, &[])]).await;
        let mut desktop = Self {
            session,
            updates,
            peer,
            width,
            height,
        };
        desktop.request(false).await;
        desktop
    }

    async fn request(&mut self, incremental: bool) {
        let mut bytes = vec![3, incremental as u8, 0, 0, 0, 0];
        bytes.extend(self.width.to_be_bytes());
        bytes.extend(self.height.to_be_bytes());
        expect(&mut self.peer, &bytes).await;
    }

    async fn draw(&mut self, marker: u8, full: bool) {
        // Tight solid fill or a one-pixel incremental update.
        let rect = if full {
            rectangle(0, self.width, self.height, 7, &[0x80, 2, 1, marker])
        } else {
            rectangle(0, 1, 1, 0, &[marker, 1, 2, 0])
        };
        update(&mut self.peer, &[rect]).await;
        let frame = next_frame(&mut self.updates).await;
        assert_eq!((frame.width, frame.height), (self.width, self.height));
        let bgra = frame.to_bgra();
        assert_eq!(&bgra[..4], &[marker, 1, 2, 255]);
        let size = usize::from(self.width) * usize::from(self.height) * 4;
        assert_eq!(bgra.len(), size);
        if full {
            assert_eq!(&bgra[size - 4..], &[marker, 1, 2, 255]);
        } else {
            assert_eq!(frame.tile_count(), 1);
        }
        self.request(true).await;
    }

    async fn close(mut self) {
        drop(self.session);
        assert_eq!(state(&mut self.updates).await, Status::Closed);
        assert_eq!(self.peer.read(&mut [0]).await.unwrap(), 0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "two-hour wall-clock stability test"]
async fn four_sessions_two_hours() {
    let mut desktops = vec![];
    for marker in 0..4 {
        let mut desktop = timeout(Duration::from_secs(10), Desktop::new(1920, 1080))
            .await
            .unwrap();
        desktop.draw(marker, true).await;
        desktop.session.set_visible(false).unwrap();
        desktops.push(desktop);
    }
    let start = Instant::now();
    let mut switches = 0;
    while start.elapsed() < Duration::from_secs(7200) {
        let target = &mut desktops[switches % 4];
        timeout(Duration::from_secs(15), async {
            target.session.set_visible(true).unwrap();
            target.request(false).await;
            target.draw(switches as u8, true).await;
            for n in 1..=10 {
                sleep(Duration::from_millis(250)).await;
                target.draw((switches + n) as u8, false).await;
            }
            held_input(&mut target.session);
            // Pointer fits the resized desktop, so no coordinate clamping.
            expect(
                &mut target.peer,
                &[4, 1, 0, 0, 0, 0, 0, 65, 5, 5, 0, 9, 0, 4],
            )
            .await;
            target.session.set_visible(false).unwrap();
            expect(
                &mut target.peer,
                &[4, 0, 0, 0, 0, 0, 0, 65, 5, 0, 0, 9, 0, 4],
            )
            .await;
            assert!(
                timeout(Duration::from_millis(50), target.updates.next())
                    .await
                    .is_err()
            );
        })
        .await
        .unwrap();
        switches += 1;
        if switches % 100 == 0 {
            eprintln!("{switches} switches in {:?}", start.elapsed());
        }
    }
    for desktop in desktops {
        desktop.close().await;
    }
    eprintln!(
        "{switches} switches, {} snapshots after warm-up in {:?}",
        switches * 11,
        start.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "wall-clock throughput and input feedback benchmark"]
async fn synthetic_frame_rate() {
    for (width, height) in [(1920, 1080), (3840, 2160)] {
        timeout(Duration::from_secs(90), async {
            let mut desktop = Desktop::new(width, height).await;
            let first = Instant::now();
            desktop.draw(0, true).await;
            let first = first.elapsed();
            let mut samples = Vec::new();
            let start = Instant::now();
            for marker in 1..=240 {
                let sent = Instant::now();
                for down in [true, false] {
                    desktop.session.send(Input::Key { keysym: 97, down }).unwrap();
                }
                expect(
                    &mut desktop.peer,
                    &[4, 1, 0, 0, 0, 0, 0, 97, 4, 0, 0, 0, 0, 0, 0, 97],
                )
                .await;
                desktop.draw(marker, true).await;
                samples.push(sent.elapsed());
            }
            let elapsed = start.elapsed();
            samples.sort_unstable();
            eprintln!(
                "{width}x{height} Tight fill, first {first:?}, {:.2} snapshots/s, key to snapshot + request p50 {:?}, p95 {:?}, p99 {:?}",
                240. / elapsed.as_secs_f64(),
                samples[119],
                samples[227],
                samples[237],
            );
            desktop.close().await;
        })
        .await
        .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "repeated 4K framebuffer allocation and release"]
async fn reopen_4k_fifty_times() {
    for round in 1..=50 {
        timeout(Duration::from_secs(15), async {
            let mut desktop = Desktop::new(3840, 2160).await;
            desktop.draw(round, true).await;
            desktop.draw(round + 1, false).await;
            desktop.close().await;
        })
        .await
        .unwrap();
        // Leave an idle window for external memory and descriptor sampling.
        eprintln!("closed 4K desktop {round}");
        sleep(Duration::from_millis(150)).await;
    }
}
