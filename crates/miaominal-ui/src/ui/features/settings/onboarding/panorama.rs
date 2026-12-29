use super::*;
use crate::ui::components::animation::WorkspaceEntrance;
use gpui_kit::{ObjectFit, Pixels, RenderImage, StyledImage, canvas, img};
use std::cell::Cell;
use std::io::Read;
use std::sync::{Arc, LazyLock};

// Passing a RenderImage to img() bypasses the asynchronous asset decoder.
// Inflate each build-time raster once, only when the wizard actually needs it.
static SUNSET: LazyLock<Arc<RenderImage>> = LazyLock::new(|| {
    frame(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/onboarding-expanded.bgra.deflate"
    )))
});
static COMPACT: LazyLock<Arc<RenderImage>> = LazyLock::new(|| {
    frame(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/onboarding-compact.bgra.deflate"
    )))
});

pub(in crate::ui::features::settings) fn preload_artwork(cx: &App) {
    // Share the same lazy values with the first paint, even if it wins the race.
    cx.background_executor()
        .spawn(async {
            LazyLock::force(&SUNSET);
            LazyLock::force(&COMPACT);
        })
        .detach();
}

fn frame(bytes: &[u8]) -> Arc<RenderImage> {
    let mut decoder = flate2::read::DeflateDecoder::new(bytes);
    let mut dimension = || {
        let mut value = [0; 4];
        decoder
            .read_exact(&mut value)
            .expect("embedded panorama dimensions");
        u32::from_le_bytes(value)
    };
    let width = dimension();
    let height = dimension();
    let mut data = image::RgbaImage::new(width, height);
    decoder
        .read_exact(data.as_mut())
        .expect("embedded panorama pixels");
    Arc::new(RenderImage::new([image::Frame::new(data)]))
}

fn artwork(radius: Pixels, compact: f32) -> Div {
    let layer = |image: Arc<RenderImage>| {
        img(image)
            .absolute()
            .inset_0()
            .size_full()
            .object_fit(ObjectFit::Cover)
            .rounded(radius)
    };
    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .when(compact < 1.0, |this| this.child(layer(SUNSET.clone())))
        .when(compact > 0.0, |this| {
            this.child(layer(COMPACT.clone()).opacity(compact))
        })
}

fn scene_bounds(window: &mut Window, cx: &mut App) -> Entity<Cell<Bounds<Pixels>>> {
    window.use_keyed_state("setup-landscape-bounds", cx, |_, _| {
        Cell::new(Bounds::default())
    })
}

pub(super) fn panorama(
    step: OnboardingStep,
    leaving: bool,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let scale = f32::from(window.rem_size()) / 14.0;
    // Cap the width in short windows so the two compositions keep the same
    // aspect ratios and the cat remains in frame throughout the wizard.
    let height = f32::from(window.viewport_size().height);
    let available = (height - 285.0 * scale).max(140.0 * scale);
    let width = (f32::from(window.viewport_size().width) - 48.0 * scale)
        .min(804.0 * scale)
        .min(available * 804.0 / 282.0)
        .max(1.0);
    let compact = !matches!(step, OnboardingStep::Welcome | OnboardingStep::Finish);
    let slide = transition(
        "setup-panorama-height",
        if compact { 1.0 } else { 0.0 },
        Transition::new(Duration::from_millis(470))
            .easing(cx.theme().motion_tokens().easing_move.clone()),
        window,
        cx,
    );
    let scene_height = width * (282.0 + (146.0 - 282.0) * slide) / 804.0;
    let bounds = (!leaving).then(|| scene_bounds(window, cx));
    div()
        .id("onboarding-panorama")
        .test_support()
        .relative()
        .flex_shrink_0()
        .w(px(width))
        .h(px(scene_height))
        .when_some(bounds, |this, bounds| {
            this.child(artwork(px(20.0 * scale), slide)).child(
                canvas(
                    move |area, _, cx| bounds.read(cx).set(area),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
        })
}

/// The source is the last painted image, including the user's scale and scroll position.
/// Crop the same layers into the live search row while the rest of the workspace appears.
pub(in crate::ui) fn render_workspace_entrance(
    settings: Entity<SettingsController>,
    motion: WorkspaceEntrance,
    target: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let source = scene_bounds(window, cx).read(cx).get();
    let t = motion.glide();
    let lerp = |start: Pixels, end: Pixels| start + (end - start) * t;
    let radius = lerp(window.rem_size() * (20.0 / 14.0), target.size.height * 0.5);
    let fading = 1.0 - motion.reveal(0.04, 0.30);
    let mask = 1.0 - motion.reveal(0.56, 0.69);
    div()
        .absolute()
        .inset_0()
        .size_full()
        .occlude()
        .when(fading > 0.0, |this| {
            this.child(
                div()
                    .id("onboarding-outgoing")
                    .absolute()
                    .inset_0()
                    .opacity(fading)
                    .child(render_onboarding_page(settings, None, window, cx)),
            )
        })
        .when(mask > 0.0 && source.size.width > px(0.0), |this| {
            this.child(
                div()
                    .absolute()
                    .left(lerp(source.left(), target.left()))
                    .top(lerp(source.top(), target.top()))
                    .w(lerp(source.size.width, target.size.width))
                    .h(lerp(source.size.height, target.size.height))
                    .rounded(radius)
                    .overflow_hidden()
                    .bg(ShellColors::current().chrome)
                    .opacity(mask)
                    .child(artwork(radius, 0.0).opacity(1.0 - motion.reveal(0.26, 0.56))),
            )
        })
        .child(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{TestAppContext, WindowOptions, test::TestWindowExt as _};

    struct ArtworkPreview(bool);

    impl Render for ArtworkPreview {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            artwork(px(20.0), if self.0 { 1.0 } else { 0.0 })
        }
    }

    #[gpui_kit::test]
    fn panorama_is_uploaded_on_the_first_frame(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, view) =
            crate::ui::windowing::open_test_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| ArtworkPreview(false))
            });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.has_image_atlas_entry(&SUNSET));
            view.update(cx, |preview, cx| {
                preview.0 = true;
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.has_image_atlas_entry(&COMPACT));
        })
        .unwrap();
    }
}
