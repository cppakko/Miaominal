use flate2::{Compression, write::DeflateEncoder};
use resvg::{tiny_skia, usvg};
use std::{env, error::Error, fs, io::Write, path::PathBuf};

const SUNSET: &str = "src/ui/assets/onboarding-sunset.svg";

fn main() -> Result<(), Box<dyn Error>> {
    #[cfg(feature = "embedded-rdp")]
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let source = "src/ui/features/rdp/clipboard/file_promise.m";
        println!("cargo:rerun-if-changed={source}");
        cc::Build::new()
            .file(source)
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("miaominal_rdp_drag");
        println!("cargo:rustc-link-lib=framework=AppKit");
    }
    println!("cargo:rerun-if-changed={SUNSET}");
    let output = PathBuf::from(env::var("OUT_DIR")?);
    let expanded = fs::read_to_string(SUNSET)?;
    let compact = expanded
        .replace("#expanded", "#compact")
        .replace("0 60 1378 500", "0 180 1378 260")
        .replace(r#"height="500""#, r#"height="260""#);
    for (name, svg) in [("expanded", expanded), ("compact", compact)] {
        let tree = usvg::Tree::from_str(&svg, &usvg::Options::default())?;
        // Match GPUI's 2x SVG rasterization without doing it on the first frame.
        let size = tree.size().to_int_size();
        let (width, height) = (size.width() * 2, size.height() * 2);
        let mut pixmap = tiny_skia::Pixmap::new(width, height).ok_or("invalid panorama size")?;
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(2.0, 2.0),
            &mut pixmap.as_mut(),
        );
        // GPUI uploads straight-alpha BGRA, tiny-skia renders premultiplied RGBA.
        let pixels: Vec<u8> = pixmap
            .pixels()
            .iter()
            .flat_map(|pixel| {
                let color = pixel.demultiply();
                [color.blue(), color.green(), color.red(), color.alpha()]
            })
            .collect();
        let file = fs::File::create(output.join(format!("onboarding-{name}.bgra.deflate")))?;
        let mut encoder = DeflateEncoder::new(file, Compression::fast());
        encoder.write_all(&width.to_le_bytes())?;
        encoder.write_all(&height.to_le_bytes())?;
        encoder.write_all(&pixels)?;
        encoder.finish()?;
    }
    Ok(())
}
