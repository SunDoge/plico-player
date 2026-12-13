// Executed by Bun as an action, not imported into the QuickJS rule context.
// Type-check the small runtime surface we use without an npm install.
declare const Bun: {
  argv: readonly string[];
  env: Readonly<Record<string,string|undefined>>;
  file(path: string): {text():Promise<string>; bytes():Promise<Uint8Array>; exists():Promise<boolean>};
  write(path:string, data:string|Uint8Array):Promise<number>;
  CryptoHasher: new (algorithm:"sha256") => {
    update(bytes:Uint8Array):void;
    digest(encoding:"hex"):string;
  };
  spawnSync(args:string[], options:{stdout:"inherit"; stderr:"inherit"}): {exitCode:number};
};
declare const process: {cwd():string};

function run(...args:string[]):void {
  const result = Bun.spawnSync(args, {stdout:"inherit",stderr:"inherit"});
  if (result.exitCode !== 0) throw Error(`${args[0]} exited with ${result.exitCode}`);
}

function relative(path:string):string {
  const root = process.cwd() + "/";
  if (!path.startsWith(root)) throw Error("expected a workspace artifact: " + path);
  return path.slice(root.length);
}

async function download(name:string, out:string):Promise<void> {
  // Accept only the single URL and SHA-256 declarations used by this repo.
  // Never evaluate Starlark or depend on a Bazel output directory.
  const module = await Bun.file("MODULE.bazel").text();
  const pins = module.matchAll(/^http_(?:file|archive)\(\s*name\s*=\s*"([^"]+)",\s*urls\s*=\s*\["(https:\/\/[^"]+)"\],\s*sha256\s*=\s*"([a-f0-9]{64})",/gm);
  const matches = [...pins].filter(pin => pin[1] === name);
  const [, , url, digest] = matches[0] ?? [];
  if (matches.length !== 1 || !url || !digest) throw Error("missing or ambiguous pin: " + name);
  const cache = Bun.env["PLICO_DOWNLOAD_CACHE"] ??
    `${Bun.env["HOME"]}/.cache/bazel/_bazel_${Bun.env["USER"]}/cache/repos/v1/content_addressable/sha256`;
  const file = Bun.file(`${cache}/${digest}/file`);
  if (await file.exists()) await Bun.write(out, await file.bytes());
  else run("curl","--fail","--location","--proto","=https","--retry","3","--silent","--show-error","-o",out,url);
  const hash = new Bun.CryptoHasher("sha256");
  hash.update(await Bun.file(out).bytes());
  if (hash.digest("hex") !== digest) throw Error("SHA-256 mismatch for " + name);
}

async function main():Promise<void> {
  const [op,name,out,...inputs] = Bun.argv.slice(2);
  if (!name || !out) throw Error("expected action, name and output");
  if (op === "fetch") return download(name,out);
  if (op === "manifest") {
    run("pkg-config","--exists","libavcodec","libavformat","libavutil","libswscale",
        "libswresample","libavfilter","libplacebo >= 7.365","libass >= 0.17.4","shaderc");
    await Bun.write(out, JSON.stringify(inputs.map(path => path.replace(/\/ready$/, ""))) + "\n");
    return;
  }
  if (op !== "native" || !out.endsWith("/ready")) throw Error("bad native action");
  const sdk = relative(out).slice(0,-"/ready".length);
  const stage = sdk + ".stage";
  run("mkdir","-p",stage);
  const args = inputs.map(input => input.endsWith("/ready") ? relative(input).slice(0,-"/ready".length) : input);
  run("bash",`third_party/media/${name}.sh`,stage,...args);
  // The Anvix CAS stores regular files. Keep every SONAME as a real file.
  run("cp","-RL",stage + "/.",sdk);
  run("rm","-r","--",stage);
  await Bun.write(out,name + "\n");
}
await main();
