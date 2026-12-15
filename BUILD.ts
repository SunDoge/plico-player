import { app, archive, deb } from "anvix/package";

const mac = __host.os === "macos";
if (__target || (!mac && __host.os !== "linux") || !["x86_64", "aarch64"].includes(__host.arch)) {
  throw Error("The Anvix player build requires native Linux or macOS on x86_64 or aarch64");
}
const intel = __host.arch === "x86_64";
const platform = mac
  ? (intel ? "osx_64" : "osx_arm64")
  : (intel ? "linux_64" : "linux_aarch64");
const helper = "rules/sdk.ts";
const media = "third_party/media";
const common = media + "/env.sh";

function fetchPin(name:string) {
  return genRule({
    name:"fetch." + name, tool:"bun", srcs:[helper,"MODULE.bazel"],
    args:[helper,"fetch",name,"{out}"], out:name,
  });
}

function sdk(name:string, inputs:readonly (string|Artifact)[], variant = name) {
  return genRule({
    name:"sdk." + variant, tool:"bun",
    // Only the installed SDK affects consumers. Ignore logs and staging metadata.
    publish: name === "tools" ? ["bin","python"] :
      name === "shaderc" ? ["include","lib","licenses"] : ["include","lib"],
    srcs:[helper,media + "/" + name + ".sh",...(inputs.includes(common) ? [common] : [])],
    args:[helper,"native",name,"{out}",...inputs], out:variant + "-sdk/ready",
  });
}

const tools = sdk("tools", [
  fetchPin("meson_src"),fetchPin("jinja_src"),fetchPin("markupsafe_src"),
  fetchPin(mac ? "ninja_mac_src" : intel ? "ninja_linux_src" : "ninja_linux_aarch64_src"),
  ...(intel ? [fetchPin("nasm_" + platform)] : []),
]);
const shaderc = sdk("shaderc",["shaderc","glslang","spirv"].map(lib => fetchPin(lib + "_" + platform)));
const assSrc = fetchPin("ass_src");
const ffmpegSrc = fetchPin("ffmpeg_src");
const dav1dSrc = fetchPin("dav1d_src");
const placeboSrc = fetchPin("placebo_src");
const vulkan = fetchPin("vulkan_src");
const float = fetchPin("fast_float_src");
const dav1d = sdk("dav1d",[dav1dSrc,common,tools]);
const ass = sdk("ass",[assSrc,common,tools]);
const ffmpegInputs = [ffmpegSrc,vulkan,dav1d,common,tools];
const ffmpeg = sdk("ffmpeg",["on",...ffmpegInputs]);
const placebo = sdk("placebo",[placeboSrc,vulkan,float,shaderc,common,tools]);

const libraries = [ffmpeg,placebo,shaderc,ass];
const dirs = libraries.map((_,i) => "{depdir:" + i + "}/lib");
const env = {
  PLAYER_LIB_DIR:dirs.join(":"),
  PKG_CONFIG_PATH:dirs.map(dir => dir + "/pkgconfig").join(":"),
  [mac ? "DYLD_LIBRARY_PATH" : "LD_LIBRARY_PATH"]: dirs.join(":"),
  CARGO_TARGET_DIR:".anvix/cargo",
};
const manifest = genRule({
  name:"media", tool:"bun", srcs:[helper], env,
  args:[helper,"manifest","media","{out}",...libraries], out:"media.json",
});
const deps = [...libraries,manifest];
// build.rs declares the C sources, headers and shaders via rerun-if-changed.
// SDK revisions enter the action through deps and the expanded library paths.
const player = cargoBinary({
  name: "player", package: "plico-player", locked: true, deps, env, freshness: "depInfo",
});
cargoTest({name:"check",package:"plico-player",locked:true,deps,env});
commandRun({name:"cargo",tool:"cargo",deps,env,args:[]});
// Forward test filters and harness flags for the media fixture scripts.
commandRun({name:"test",tool:"cargo",deps,env,args:["test","--locked","-p","plico-player"]});

if (!mac) {
  // Only the FFmpeg decoder changes. libplacebo still renders through Vulkan.
  const software = sdk("ffmpeg", ["off", ...ffmpegInputs], "ffmpeg-software");
  commandRun({
    name: "player-software", tool: "cargo", deps: [software, placebo, shaderc, ass],
    env: {...env, CARGO_TARGET_DIR: ".anvix/cargo-software"},
    args: ["run", "--locked", "-p", "plico-player", "--"],
  });
}

const version = "0.1.0";
const sources = [assSrc, ffmpegSrc, dav1dSrc, placeboSrc, vulkan, float];
const stageInputs = [
  "tools/player_package.py", "apps/player/Cargo.toml", "apps/player/linux/plico-player.svg",
  "apps/player/shaders/anime4k/LICENSE", "LICENSE", "README.md", "MODULE.bazel", "Cargo.lock",
];

if (mac) {
  // Sign the complete bundle after relocating MoltenVK and all transitive dylibs.
  // Archive it intact so a generated Info.plist cannot invalidate its signature.
  const tree = genRule({
    name: "stage", tool: "python3", deps: libraries, env,
    srcs: [...stageInputs, "tools/package-macos.py", "tools/icon-macos.swift"],
    args: ["tools/package-macos.py", "--stage", "{out}", version, player, ...sources],
    out: "stage/.ready",
  });
  archive({
    name: "archive", tree, format: "zip",
    out: `plico-player-${version}-macos-${intel ? "x86_64" : "arm64"}.zip`,
  });
} else {
  // Pin the host tool that rewrites ELF search paths.
  const patchelf = genRule({
    name:"sdk.patchelf", tool:"tar",
    args:["xf",fetchPin(intel ? "patchelf_x86" : "patchelf_arm"),"-C","{dir}","./bin/patchelf"],
    out:"bin/patchelf",
  });
  const runtime = app({
    name: "runtime", binary: player, executable: "plico-player",
    linux: {
      patchelf,
      libraries: {
        strict: true,
        bundle: {
          ffmpeg: { sdk: ffmpeg, required: true, patterns: [
            "libavcodec.so.*", "libavfilter.so.*", "libavformat.so.*", "libavutil.so.*",
            "libswresample.so.*", "libswscale.so.*",
          ] },
          placebo: { sdk: placebo, required: true, patterns: ["libplacebo.so.*"] },
          ass: { sdk: ass, required: true, patterns: ["libass.so.*"] },
          shaderc: { sdk: shaderc, required: true, patterns: [
            "libshaderc.so.*", "libglslang.so.*", "libSPIRV-Tools.so", "libSPIRV-Tools-opt.so",
          ] },
        },
        exclude: ["ld-linux-*.so.*", "libc.so.*", "libvulkan.so.*", "libasound.so.*"],
        system: [
          "libcairo.so.*", "libcrypto.so.*", "libfontconfig.so.*", "libfreetype.so.*",
          "libfribidi.so.*", "libgcc_s.so.*", "libglib-2.0.so.*", "libgobject-2.0.so.*",
          "libharfbuzz.so.*", "liblcms2.so.*", "libm.so.*", "libpango-1.0.so.*",
          "libpangocairo-1.0.so.*", "libpangoft2-1.0.so.*", "libpthread.so.*", "librt.so.*",
          "libssl.so.*", "libstdc++.so.*", "libunibreak.so.*", "libunwind.so.*", "libz.so.*",
          "libatomic.so.*", "libdl.so.*", "libX11.so.*",
        ],
      },
    },
  });
  // Share the relocated tree between the portable archive and the Debian package.
  const base = `plico-player-${version}-linux-${__host.arch}`;
  const tree = genRule({
    name: "stage",
    tool: "python3",
    deps: libraries,
    env,
    srcs: [...stageInputs, "tools/package-linux.py", "apps/player/linux/desktop.py"],
    args: [
      "tools/package-linux.py", "--stage", "{out}", version, runtime,
      ...sources,
    ],
    out: "stage/.ready",
  });
  const portable = archive({
    name: "archive", tree, prefix: base, format: "tar.xz", out: base + ".tar.xz",
  });
  deb({
    name: "deb", tree, treePrefix: "opt/plico-player", out: base + ".deb",
    package: "plico-player", version, maintainer: "Plico Player contributors",
    description: "Plico desktop media player",
    files: { "usr/share/applications/plico-player.desktop": "apps/player/linux/plico-player.desktop" },
    depends: [
      "libasound2t64", "libatomic1", "libc6", "libfontconfig1", "libfreetype6", "libfribidi0",
      "libharfbuzz0b", "liblcms2-2", "libpango-1.0-0", "libpangocairo-1.0-0", "libssl3t64",
      "libstdc++6", "libunibreak6", "libunwind8", "libvulkan1", "libx11-6", "zlib1g",
    ],
  });
  commandRun({
    name: "package", tool: "install",
    args: ["-m", "644", "-Dt", ".anvix/dist", portable, "{dep:0}.sha256"],
  });
}
