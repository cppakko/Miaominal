#![allow(clippy::disallowed_methods, reason = "build scripts are exempt")]

use image::ExtendedColorType;
use image::codecs::ico::{IcoEncoder, IcoFrame};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;
use std::env;
use std::error::Error;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const SYSTEM_ICON_PATH: &str = "assets/app_icon_system.svg";
const BUNDLE_ICON_SIZE: u32 = 512;
const BUNDLE_ICON_2X_SIZE: u32 = 1024;
const X11_ICON_SIZE: u32 = 256;
const WINDOWS_ICON_SIZES: &[u32] = &[16, 20, 24, 32, 40, 48, 64, 128, 256];

fn main() {
    if let Err(error) = run() {
        eprintln!("failed to prepare application icons: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={SYSTEM_ICON_PATH}");
    // Build scripts run on the host, so `cfg(windows)` describes the host rather
    // than the compilation target. Inspect the target through Cargo's env vars.
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "macos" && env::var_os("CARGO_FEATURE_EMBEDDED_RDP").is_some() {
        // cargo run has no application bundle for macOS privacy prompts.
        println!("cargo:rerun-if-changed=packaging/macos/rdp-privacy.plist");
        let path = PathBuf::from(env::var("OUT_DIR")?).join("rdp-info.plist");
        let keys = fs::read_to_string("packaging/macos/rdp-privacy.plist")?;
        fs::write(
            &path,
            format!("<plist version=\"1.0\"><dict>{keys}</dict></plist>"),
        )?;
        println!(
            "cargo:rustc-link-arg-bin=miaominal=-Wl,-sectcreate,__TEXT,__info_plist,{}",
            path.display()
        );
    }
    if target_os == "windows" && target_env == "msvc" {
        println!("cargo:rustc-link-arg=/stack:{}", 8 * 1024 * 1024);
    }

    let system_icon_path = Path::new(SYSTEM_ICON_PATH);
    let generated_dir = Path::new("assets/generated");
    fs::create_dir_all(generated_dir)?;

    let bundle_icon_path = generated_dir.join("app-icon.png");
    let bundle_icon_2x_path = generated_dir.join("app-icon@2x.png");
    let windows_icon_path = generated_dir.join("app-icon.ico");
    let x11_icon_path = PathBuf::from(env::var("OUT_DIR")?).join("app_icon.png");

    write_png(system_icon_path, &bundle_icon_path, BUNDLE_ICON_SIZE)?;
    write_png(system_icon_path, &bundle_icon_2x_path, BUNDLE_ICON_2X_SIZE)?;
    write_png(system_icon_path, &x11_icon_path, X11_ICON_SIZE)?;
    write_ico(system_icon_path, &windows_icon_path, WINDOWS_ICON_SIZES)?;

    #[cfg(windows)]
    if target_os == "windows" {
        embed_windows_icon(&windows_icon_path)?;
    }

    Ok(())
}

fn render_icon(svg_path: &Path, icon_size: u32) -> Result<Pixmap, Box<dyn Error>> {
    let options = usvg::Options {
        resources_dir: svg_path.parent().map(Path::to_path_buf),
        ..usvg::Options::default()
    };
    let svg_data = fs::read(svg_path)?;
    let tree = usvg::Tree::from_data(&svg_data, &options)?;
    let source_size = tree.size().to_int_size();
    let scale_x = icon_size as f32 / source_size.width() as f32;
    let scale_y = icon_size as f32 / source_size.height() as f32;
    let scale = scale_x.min(scale_y);
    let target_width = source_size.width() as f32 * scale;
    let target_height = source_size.height() as f32 * scale;
    let translate_x = (icon_size as f32 - target_width) * 0.5;
    let translate_y = (icon_size as f32 - target_height) * 0.5;

    let transform = Transform::from_scale(scale, scale).post_translate(translate_x, translate_y);

    let mut pixmap = Pixmap::new(icon_size, icon_size)
        .ok_or_else(|| format!("failed to allocate {icon_size}x{icon_size} pixmap"))?;
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Ok(pixmap)
}

fn write_png(svg_path: &Path, output_path: &Path, icon_size: u32) -> Result<(), Box<dyn Error>> {
    let pixmap = render_icon(svg_path, icon_size)?;
    write_if_changed(output_path, &pixmap.encode_png()?)
}

fn write_ico(
    svg_path: &Path,
    output_path: &Path,
    icon_sizes: &[u32],
) -> Result<(), Box<dyn Error>> {
    let mut frames = Vec::with_capacity(icon_sizes.len());
    for &icon_size in icon_sizes {
        let pixmap = render_icon(svg_path, icon_size)?;
        let encoded_image = pixmap.encode_png()?;
        let frame = IcoFrame::with_encoded(
            encoded_image,
            icon_size,
            icon_size,
            ExtendedColorType::Rgba8,
        )?;
        frames.push(frame);
    }

    let mut encoded = Vec::new();
    IcoEncoder::new(&mut encoded).encode_images(&frames)?;
    write_if_changed(output_path, &encoded)
}

fn write_if_changed(output_path: &Path, contents: &[u8]) -> Result<(), Box<dyn Error>> {
    // Bundle icons are checked in. An unchanged icon must remain usable from
    // a read-only checkout, and concurrent Cargo builds must not truncate it.
    match fs::read(output_path) {
        Ok(existing) if existing == contents => return Ok(()),
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!("failed to read {}: {error}", output_path.display()).into());
        }
    }
    fs::write(output_path, contents)
        .map_err(|error| format!("failed to write {}: {error}", output_path.display()))?;
    Ok(())
}

#[cfg(windows)]
fn embed_windows_icon(icon_path: &Path) -> Result<(), Box<dyn Error>> {
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon(icon_path.to_str().ok_or("icon path is not valid UTF-8")?);
    resource.compile()?;
    Ok(())
}
