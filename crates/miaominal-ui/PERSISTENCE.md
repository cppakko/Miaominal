# Desktop persistence regression checks

The [coordinator](src/ui/application/persistence.rs) owns write order and publication
across windows. UI code submits owned work and keeps window-specific completion
handlers on the foreground executor. The [preference overlay](src/ui/application/preferences.rs)
keeps pending and in-flight assignments visible until their individual writes finish.
The [catalog comparison](src/ui/application/refresh.rs) decides which services need an update.

## Reproduce the latency benchmark

Run from the workspace root. The benchmark uses temporary settings and session
files with synthetic SSH profiles. It needs no saved credentials.

```sh
MIAOMINAL_PERSISTENCE_BENCH=1 cargo test --release -p miaominal-ui --lib persistence_latency -- --nocapture
```

The [test](src/ui/application/persistence/tests.rs) uses GPUI TestAppContext.
Each row contains 20 samples per operation. The P95 is the 19th sorted value.
The normal run drains the queue between pairs of submissions. The slow run places
a 500 ms blocking job ahead of the batch. The lock run holds the sync data lock
until the batch has been submitted. All three runs perform real local file writes.

- Settings measures a font-size preview, global installation and enqueue.
- Favorite measures a catalog copy, a desired-value change and enqueue.
- Publication measures catalog comparison, adoption and a copy for a reader.

## Initial Release measurements

All numbers are foreground milliseconds on x86_64 macOS with Rust 1.100.1.
This baseline was recorded during the migration, before the final changes to
per-field timers, credential revocation and rollback recovery.

| Profiles | Mode | Settings P95 | Favorite P95 | Publication P95 |
| ---: | --- | ---: | ---: | ---: |
| 1 | normal | 0.074702 | 0.008646 | 0.011822 |
| 1 | slow | 0.007113 | 0.004339 | 0.009188 |
| 1 | lock | 0.009859 | 0.002986 | 0.010119 |
| 100 | normal | 0.057079 | 0.057964 | 0.112834 |
| 100 | slow | 0.004989 | 0.032110 | 0.137641 |
| 100 | lock | 0.005210 | 0.060956 | 0.138964 |
| 500 | normal | 0.042600 | 0.202945 | 0.643089 |
| 500 | slow | 0.009257 | 0.135036 | 0.743721 |
| 500 | lock | 0.005691 | 0.146889 | 0.535756 |
| 1000 | normal | 0.048081 | 0.415068 | 1.388924 |
| 1000 | slow | 0.005981 | 0.275232 | 1.383610 |
| 1000 | lock | 0.008596 | 0.439123 | 1.557915 |

The slow and lock modes batch work. Lower submission times in those modes do
not imply faster disk writes. These measurements exclude queue drain time,
full controller dispatch, window rendering and input-to-display latency.
Use a native profiler for a main-thread file and keychain trace. The benchmark
does not establish zero main-thread I/O across the application.

## Concurrency checks

```sh
cargo test -p miaominal-ui --lib ui::application::
cargo test -p miaominal-ui --features embedded-rdp,embedded-vnc
cargo check -p miaominal-services --no-default-features --features mobile
```

The foreground responsiveness test schedules an event while a worker is held
for 500 ms and 2 s. The worker checks that the event ran before it finished.
Other tests cover the sync and settings-file locks, canceled read receivers,
credential revocation before a worker starts, stale work after reset and the
one-second maximum debounce interval.
