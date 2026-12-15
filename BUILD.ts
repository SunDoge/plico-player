import { archive, deb } from "anvix/package";

// Anvix and Bazel share the verified archives and native recipes, not outputs.
if (__target || __host.os !== "linux" || !["x86_64", "aarch64"].includes(__host.arch)) {
  throw Error("The Anvix player build supports Linux x86_64 and aarch64");
}
const intel = __host.arch === "x86_64";
const platform = intel ? "linux_64" : "linux_aarch64";
const helper = "rules/sdk.ts";
const media = "third_party/media";
const common = media + "/env.sh";

function fetchPin(name:string) {
  return genRule({
    name:"fetch." + name, tool:"bun", srcs:[helper,"MODULE.bazel"],
    args:[helper,"fetch",name,"{out}"], out:name,
  });
}

function sdk(name:string, inputs:readonly (string|Artifact)[]) {
  return genRule({
    name:"sdk." + name, tool:"bun",
    // Only the installed SDK affects consumers. Ignore logs and staging metadata.
    publish: name === "tools" ? ["bin","python"] :
      name === "shaderc" ? ["include","lib","licenses"] : ["include","lib"],
    srcs:[helper,media + "/" + name + ".sh",...(inputs.includes(common) ? [common] : [])],
    args:[helper,"native",name,"{out}",...inputs], out:name + "-sdk/ready",
  });
}

const tools = sdk("tools", [
  fetchPin("meson_src"),fetchPin("jinja_src"),fetchPin("markupsafe_src"),
  fetchPin(intel ? "ninja_linux_src" : "ninja_linux_aarch64_src"),
  ...(intel ? [fetchPin("nasm_linux_64")] : []),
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
const ffmpeg = sdk("ffmpeg",["on",ffmpegSrc,vulkan,dav1d,common,tools]);
const placebo = sdk("placebo",[placeboSrc,vulkan,float,shaderc,common,tools]);

const libraries = [ffmpeg,placebo,shaderc,ass];
const dirs = libraries.map((_,i) => "{depdir:" + i + "}/lib");
const env = {
  PLAYER_LIB_DIR:dirs.join(":"),
  PKG_CONFIG_PATH:dirs.map(dir => dir + "/pkgconfig").join(":"),
  LD_LIBRARY_PATH:dirs.join(":"),
  CARGO_TARGET_DIR:".anvix/cargo",
};
const manifest = genRule({
  name:"media", tool:"bun", srcs:[helper], env,
  args:[helper,"manifest","media","{out}",...libraries], out:"media.json",
});
const deps = [...libraries,manifest];
const player = cargoBinary({name:"player",package:"plico-player",locked:true,deps,env});
cargoTest({name:"check",package:"plico-player",locked:true,deps,env});
commandRun({name:"cargo",tool:"cargo",deps,env,args:[]});

// Reuse the platform packaging and runtime dependency checks verbatim.
const patchelf = genRule({
  name:"sdk.patchelf", tool:"tar",
  args:["xf",fetchPin(intel ? "patchelf_x86" : "patchelf_arm"),"-C","{dir}","./bin/patchelf"],
  out:"bin/patchelf",
});
// Share the relocated tree between the portable archive and the Debian package.
const version = "0.1.0";
const base = `plico-player-${version}-linux-${__host.arch}`;
const tree = genRule({
  name: "stage",
  tool: "python3",
  deps: libraries,
  env,
  srcs: [
    "tools/package-linux.py", "tools/player_package.py", "apps/player/Cargo.toml",
    "apps/player/linux/desktop.py", "apps/player/linux/plico-player.svg",
    "apps/player/shaders/anime4k/LICENSE", "LICENSE", "README.md", "MODULE.bazel", "Cargo.lock",
  ],
  args: [
    "tools/package-linux.py", "--stage", "{out}", version, player, patchelf,
    assSrc, ffmpegSrc, dav1dSrc, placeboSrc, vulkan, float,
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
