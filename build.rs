#[allow(dead_code, non_camel_case_types, non_upper_case_globals, clippy::all)]
#[rustfmt::skip]
#[path = "src/placebo/sys.rs"]
mod sys;

fn main() {
    let mut build = cc::Build::new();
    // Rust allocates pl_frame and C writes into it. Check the header ABI at compile time.
    println!("cargo:rerun-if-changed=src/placebo/sys.rs");
    build.define("PLAYER_PL_API_VER", sys::PL_API_VER.to_string().as_str());
    for package in [
        // Put the chosen libplacebo search path before system libraries.
        "libplacebo",
        "libavformat",
        "libavcodec",
        "libavutil",
        "libswresample",
        "sdl2",
    ] {
        let mut config = pkg_config::Config::new();
        if package == "libplacebo" {
            config.atleast_version("7.365");
        }
        let library = config
            .probe(package)
            .unwrap_or_else(|error| panic!("Install the {package} development package: {error}"));
        for path in library.include_paths {
            build.include(path);
        }
    }
    for source in [
        "media.h", "video.h", "decode.c", "video.c", "audio.c", "vulkan.c",
    ] {
        println!("cargo:rerun-if-changed=native/{source}");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        let vulkan =
            pkg_config::probe_library("vulkan").expect("Install the Vulkan development package");
        build.includes(vulkan.include_paths).file("native/vulkan.c");
    }
    build
        .std("gnu11")
        .files(["native/decode.c", "native/video.c", "native/audio.c"])
        .compile("plico_player_native");
}
