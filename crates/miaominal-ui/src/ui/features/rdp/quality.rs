//! A read-only popover shared by the workspace footer and full-screen toolbar.
use super::*;
use crate::ui::{
    components::{
        footer_tool_button,
        shell_tokens::{ShellColors, ShellMetrics, space},
    },
    utils::format_byte_size,
};
use gpui_kit::{
    assets::IconName,
    component::{Icon, popover::Popover},
};
use miaominal_services::{RdpConnectionMode, embedded_rdp::ConnectionQuality};
use tokio::sync::watch;

impl Desktop {
    pub(super) fn quality_button(
        &self,
        entity: &Entity<Self>,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let id = entity.entity_id();
        let owner = entity.downgrade();
        let generation = self.generation;
        let immersive = self.is_immersive();
        let tunneled = self
            .profile
            .as_ref()
            .is_some_and(|p| p.mode == RdpConnectionMode::SshTunnel);
        let samples = self.session.as_ref().map(Session::quality);
        let label = tr("rdp.quality.title");
        let trigger = footer_tool_button(("rdp-quality", id), false, cx)
            .size(space(if immersive {
                26.
            } else {
                ShellMetrics::TOOL_SIZE
            }))
            .icon(IconName::Activity)
            .accessibility_label(label.clone())
            .tooltip(label);
        Popover::new((
            ElementId::from(("rdp-quality-popup", id)),
            generation.to_string(),
        ))
        .anchor(if immersive {
            Anchor::TopRight
        } else {
            Anchor::BottomRight
        })
        .trigger(trigger)
        .on_open_change(move |open, window, cx| {
            let _ = owner.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                if immersive {
                    this.set_fullscreen_menu_open(*open, cx);
                }
                // Opening releases remote keys on blur. Resume only if the
                // popover returned focus to this desktop on dismissal.
                if !*open && this.focus.is_focused(window) && this.foreground(window) {
                    this.capture(window, cx);
                }
            });
        })
        .content(move |_, window, cx| {
            // The state and subscription live only for the open panel.
            window.use_keyed_state(
                (
                    ElementId::from(("rdp-quality-samples", id)),
                    generation.to_string(),
                ),
                cx,
                |_, cx| Panel::new(samples.clone(), tunneled, cx),
            )
        })
    }
}

struct Panel {
    quality: ConnectionQuality,
    tunneled: bool,
    _watch: Option<Task<()>>,
}

impl Panel {
    fn new(
        samples: Option<watch::Receiver<ConnectionQuality>>,
        tunneled: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut quality = ConnectionQuality::default();
        let task = samples.map(|mut samples| {
            quality = *samples.borrow_and_update();
            cx.spawn(async move |panel, cx| {
                while samples.changed().await.is_ok() {
                    let sample = *samples.borrow_and_update();
                    if panel
                        .update(cx, |view, cx| {
                            view.quality = sample;
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
        });
        Self {
            quality,
            tunneled,
            _watch: task,
        }
    }
}

fn latency(q: ConnectionQuality) -> String {
    match q.server_rtt.or(q.tcp_rtt) {
        Some(t) if t.as_millis() == 0 => "< 1 ms".to_owned(),
        Some(t) => format!("{} ms", t.as_millis()),
        None => "—".to_owned(),
    }
}

fn duration(seconds: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn bandwidth(kbps: Option<u32>) -> String {
    match kbps {
        Some(k) if k >= 1000 => format!("{:.1} Mbps", f64::from(k) / 1000.),
        Some(k) => format!("{k} Kbps"),
        None => "—".to_owned(),
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let colors = ShellColors::current();
        let q = self.quality;
        let metric = |key: &str, value: String| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space(3.))
                .p(space(10.))
                .rounded(space(10.))
                .bg(colors.chip)
                .child(div().text_color(colors.muted).child(tr(key)))
                .child(
                    div()
                        .text_size(space(18.))
                        .line_height(space(24.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(value),
                )
        };
        let row = |key: &str, value: String| {
            h_flex()
                .w_full()
                .justify_between()
                .child(div().text_color(colors.muted).child(tr(key)))
                .child(div().font_weight(FontWeight::MEDIUM).child(value))
        };
        let latency_label = if q.server_rtt.is_some() {
            "rdp.quality.rdp_rtt"
        } else if q.tcp_rtt.is_some() {
            "rdp.quality.tcp_rtt"
        } else {
            "rdp.quality.rtt"
        };
        let rate = |count| format!("{}/s", format_byte_size(Some(count)));
        v_flex()
            .id("rdp-quality-panel")
            .test_support()
            .w(space(282.))
            .gap(space(8.))
            .text_color(colors.foreground)
            .text_size(space(12.))
            .line_height(space(18.))
            .child(
                h_flex()
                    .gap(space(7.))
                    .mb(space(2.))
                    .child(
                        Icon::new(IconName::Activity)
                            .size(space(16.))
                            .text_color(colors.primary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(space(14.))
                            .child(tr("rdp.quality.title")),
                    )
                    .child(div().text_color(colors.muted).child(if self.tunneled {
                        tr("rdp.tunnel")
                    } else {
                        format!("TCP · {}", tr("rdp.direct"))
                    })),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap(space(8.))
                    .child(metric(latency_label, latency(q)))
                    .child(metric(
                        "rdp.quality.frames",
                        format!("{:.1} fps", q.updates_per_second),
                    )),
            )
            .child(row("rdp.quality.download", rate(q.download_bytes_per_sec)))
            .child(row("rdp.quality.upload", rate(q.upload_bytes_per_sec)))
            .child(row("rdp.quality.bandwidth", bandwidth(q.bandwidth_kbps)))
            .child(row("rdp.quality.duration", duration(q.elapsed.as_secs())))
            .child(
                div()
                    .pt(space(7.))
                    .border_t_1()
                    .border_color(colors.muted.opacity(0.2))
                    .text_color(colors.muted)
                    .child(tr(if self.tunneled && q.server_rtt.is_none() {
                        "rdp.quality.tunnel_hint"
                    } else {
                        "rdp.quality.hint"
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{ConnectionQuality, Panel, bandwidth, duration, latency};
    use gpui_kit::{AppContext as _, TestAppContext};
    use std::time::Duration;

    #[gpui_kit::test]
    fn panel_tracks_live_samples_and_releases_subscription(cx: &mut TestAppContext) {
        let (tx, rx) = tokio::sync::watch::channel(ConnectionQuality::default());
        let panel = cx.new(|cx| Panel::new(Some(rx), false, cx));
        tx.send_replace(ConnectionQuality {
            download_bytes_per_sec: 4096,
            ..Default::default()
        });
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(panel.read(cx).quality.download_bytes_per_sec, 4096));
        drop(panel);
        cx.update(|_| {});
        cx.run_until_parked();
        assert!(tx.is_closed());
    }

    #[test]
    fn metrics_distinguish_missing_reports_from_zero_and_prefer_rdp_rtt() {
        let mut q = ConnectionQuality::default();
        assert_eq!(latency(q), "—");
        q.tcp_rtt = Some(Duration::from_micros(100));
        assert_eq!(latency(q), "< 1 ms");
        q.server_rtt = Some(Duration::from_millis(23));
        assert_eq!(latency(q), "23 ms");
        assert_eq!(duration(90061), "25:01:01");
        assert_eq!(bandwidth(None), "—");
        assert_eq!(bandwidth(Some(4500)), "4.5 Mbps");
    }
}
