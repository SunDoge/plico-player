// Anvix and Bazel share the verified archives and native recipes, not outputs.
if (__host.os !== "linux" || !["x86_64", "aarch64"].includes(__host.arch)) {
  throw Error("The Anvix player build supports Linux x86_64 and aarch64");
}
const intel = __host.arch === "x86_64";
const platform = intel ? "linux_64" : "linux_aarch64";
const helper = "rules/sdk.ts";
const media = "third_party/media";
const common = media + "/env.sh";

function fetchPin(name:string) {
  return genrule({
    name:"fetch." + name, tool:"bun", srcs:[helper,"MODULE.bazel"],
    args:[helper,"fetch",name,"{out}"], out:name,
  });
}

function sdk(name:string, inputs:readonly (string|Artifact)[]) {
  return genrule({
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
const manifest = genrule({
  name:"media", tool:"bun", srcs:[helper], env,
  args:[helper,"manifest","media","{out}",...libraries], out:"media.json",
});
const deps = [...libraries,manifest];
cargo_binary({name:"player",package:"plico-player",locked:true,deps,env});
cargo_test({name:"check",package:"plico-player",locked:true,deps,env});
command_run({name:"cargo",tool:"cargo",deps,env,args:[]});

// Reuse the platform packaging and runtime dependency checks verbatim.
const patchelf = genrule({
  name:"sdk.patchelf", tool:"tar",
  args:["xf",fetchPin(intel ? "patchelf_x86" : "patchelf_arm"),"-C","{dir}","./bin/patchelf"],
  out:"bin/patchelf",
});
command_run({
  name:"package",tool:"python3",deps,
  env:{...env,PLICO_PLAYER_DIST_DIR:".anvix/dist"},
  args:["tools/package-linux.py",patchelf,assSrc,ffmpegSrc,dav1dSrc,placeboSrc,vulkan,float],
});
