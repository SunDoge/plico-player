#[allow(dead_code, non_camel_case_types, non_upper_case_globals, clippy::all)]
#[rustfmt::skip]
#[path = "src/placebo/sys.rs"]
mod sys;

#[allow(dead_code, non_camel_case_types, non_upper_case_globals, non_snake_case, clippy::all)]
#[rustfmt::skip]
#[path = "src/ffmpeg/sys.rs"]
mod av;

#[path = "build/anime4k.rs"]
mod anime4k;

fn main() {
    // Keep native libraries local to the player instead of changing the loader
    // path for cargo, rustc and every command in the activated environment.
    println!("cargo:rerun-if-env-changed=PLAYER_LIB_DIR");
    if let Ok(dir) = std::env::var("PLAYER_LIB_DIR") {
        // Linux RUNPATH only applies to direct dependencies. The development
        // SDK also needs libplacebo -> libshaderc. Packaging rewrites each ELF.
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") && !dir.is_empty() {
            println!("cargo:rustc-link-arg=-Wl,--disable-new-dtags");
        }
        for path in std::env::split_paths(&dir).filter(|path| !path.as_os_str().is_empty()) {
            println!("cargo:rustc-link-arg=-Wl,-rpath,{}", path.display());
        }
    }
    println!("cargo:rerun-if-changed=src/ffmpeg/sys.rs");
    let mut build = cc::Build::new();
    // Rust allocates pl_frame and C writes into it. Check the header ABI at compile time.
    println!("cargo:rerun-if-changed=src/placebo/sys.rs");
    build.define("PLAYER_PL_API_VER", sys::PL_API_VER.to_string().as_str());
    for (name, value) in [
        ("PLAYER_CODEC", av::LIBAVCODEC_VERSION_MAJOR),
        ("PLAYER_FORMAT", av::LIBAVFORMAT_VERSION_MAJOR),
        ("PLAYER_UTIL", av::LIBAVUTIL_VERSION_MAJOR),
        ("PLAYER_SWR", av::LIBSWRESAMPLE_VERSION_MAJOR),
        ("PLAYER_FILTER", av::LIBAVFILTER_VERSION_MAJOR),
    ] {
        build.define(name, value.to_string().as_str());
    }
    for package in [
        // Put the chosen libplacebo search path before system libraries.
        "libplacebo",
        "libass",
        "libavformat",
        "libavcodec",
        "libavutil",
        "libswresample",
        "libavfilter",
        "libswscale",
    ] {
        let mut config = pkg_config::Config::new();
        if package == "libplacebo" {
            config.atleast_version("7.365");
        } else if package == "libass" {
            config.atleast_version("0.17.4");
        }
        let library = config
            .probe(package)
            .unwrap_or_else(|error| panic!("Install the {package} development package: {error}"));
        for path in library.include_paths {
            build.include(path);
        }
    }
    for source in ["video.h", "video.c", "vulkan.c"] {
        println!("cargo:rerun-if-changed=native/{source}");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        anime4k::generate();
        let vulkan =
            pkg_config::probe_library("vulkan").expect("Install the Vulkan development package");
        build.includes(vulkan.include_paths).file("native/vulkan.c");
    }
    build
        .std("gnu11")
        .file("native/video.c")
        .compile("plico_player_native");
}
