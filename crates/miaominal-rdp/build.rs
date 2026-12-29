fn main() {
    #[cfg(feature = "embedded")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/embedded/media/capture.m");
        cc::Build::new()
            .file("src/embedded/media/capture.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("miaominal_capture");
        for framework in [
            "AVFoundation",
            "Foundation",
            "CoreMedia",
            "CoreVideo",
            "CoreImage",
            "CoreGraphics",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
