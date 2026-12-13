//! Compile the bundled Anime4K graphs, including convolution weights and
//! intermediate texture lifetimes. No GLSL translation on the playback thread.
use std::{collections::HashMap, fmt::Write};

pub fn generate() {
    let dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let mut rust = String::new();
    for (model, expected, slots) in [("S", 5, 2), ("M", 9, 8), ("L", 10, 5)] {
        let path = format!("shaders/anime4k/Anime4K_Upscale_CNN_x2_{model}.glsl");
        println!("cargo:rerun-if-changed={path}");
        let source = std::fs::read_to_string(path).unwrap();
        let layers = source.split("//!DESC ").skip(1).collect::<Vec<_>>();
        assert_eq!(layers.len(), expected);
        let mut last_use = HashMap::new();
        for (i, layer) in layers.iter().enumerate() {
            for name in inputs(layer) {
                last_use.insert(name, i);
            }
        }

        // Slot zero is the original image. Never alias a source and destination
        // in the same dispatch, even for the final read of a feature map.
        let mut textures = HashMap::from([("MAIN", 0)]);
        let mut live_until = vec![usize::MAX];
        writeln!(rust, "const {model}: &[Layer] = &[").unwrap();
        for (i, layer) in layers.iter().enumerate() {
            let names = inputs(layer).collect::<Vec<_>>();
            let bindings = names.iter().map(|name| textures[name]).collect::<Vec<_>>();
            let dest = layer
                .lines()
                .find_map(|l| l.strip_prefix("//!SAVE "))
                .unwrap();
            let (slot, code) = if dest == "MAIN" {
                assert_eq!(i + 1, expected);
                (0, shuffle(&names))
            } else {
                let slot = live_until
                    .iter()
                    .position(|&last| last < i)
                    .unwrap_or_else(|| {
                        live_until.push(0);
                        live_until.len() - 1
                    });
                live_until[slot] = last_use[dest];
                assert!(textures.insert(dest, slot).is_none());
                (slot, convolution(layer, &names))
            };
            writeln!(
                rust,
                "Layer {{ inputs: &{bindings:?}, output: {slot}, code: {code:?} }},"
            )
            .unwrap();
        }
        assert_eq!(live_until.len(), slots + 1);
        writeln!(rust, "];").unwrap();
    }
    std::fs::write(dir.join("anime4k.rs"), rust).unwrap();
}

fn inputs(layer: &str) -> impl Iterator<Item = &str> {
    layer
        .lines()
        .filter_map(|line| line.strip_prefix("//!BIND "))
}

fn bindings(n: usize, output: &str) -> String {
    let mut code = String::new();
    for i in 0..n {
        writeln!(code, "@group(0) @binding({i}) var src{i}: texture_2d<f32>;").unwrap();
    }
    writeln!(
        code,
        "@group(0) @binding({n}) var dst: texture_storage_2d<{output}, write>;"
    )
    .unwrap();
    code
}

fn shuffle(names: &[&str]) -> String {
    assert_eq!(names[0], "MAIN");
    let mut code = bindings(names.len(), "rgba8unorm");
    writeln!(
        code,
        "@group(0) @binding({}) var linear: sampler;",
        names.len() + 1
    )
    .unwrap();
    code.push_str(
        r#"
@compute @workgroup_size(8,8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(dst);
    if any(id.xy >= size) { return; }
    let uv = (vec2f(id.xy) + 0.5) / vec2f(size);
    let index = (id.y % 2u) * 2u + id.x % 2u;
    let rgb = textureSampleLevel(src0, linear, uv, 0.0).rgb;
"#,
    );
    let detail = match names.len() {
        2 => "vec3f(textureLoad(src1, id.xy / 2u, 0)[index])",
        4 => {
            "vec3f(textureLoad(src1, id.xy / 2u, 0)[index], textureLoad(src2, id.xy / 2u, 0)[index], textureLoad(src3, id.xy / 2u, 0)[index])"
        }
        _ => panic!("unsupported pixel shuffle"),
    };
    writeln!(
        code,
        "textureStore(dst, id.xy, vec4f(rgb + {detail}, 1.0));\n}}"
    )
    .unwrap();
    code
}

fn convolution(layer: &str, names: &[&str]) -> String {
    let mut code = bindings(names.len(), "rgba16float");
    code.push_str(
        r#"
@compute @workgroup_size(8,8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(src0);
    if any(id.xy >= size) { return; }
    let hi = vec2i(size) - 1;
    var result = vec4f(0.0);
"#,
    );
    let mut count = 0;
    for line in layer.lines() {
        if let Some((_, matrix)) = line.split_once("mat4(") {
            let (weights, tap) = matrix.split_once(") * ").unwrap();
            let weights = weights.split(", ").collect::<Vec<_>>();
            assert_eq!(weights.len(), 16);
            // M's 1x1 projection interleaves positive/negative channels. The
            // spatial convolutions group all positive channels first.
            let (src, negative, offset) = if let Some(tap) = tap.strip_prefix("g_") {
                let n: usize = tap.trim_end_matches(';').parse().unwrap();
                (n / 2, n % 2 == 1, "0, 0".to_owned())
            } else {
                let (channel, offset) = tap
                    .strip_prefix("go_")
                    .unwrap()
                    .strip_suffix(");")
                    .unwrap()
                    .split_once('(')
                    .unwrap();
                let n: usize = channel.parse().unwrap();
                (n % names.len(), n >= names.len(), offset.replace(".0", ""))
            };
            let texel = format!(
                "textureLoad(src{src}, clamp(vec2i(id.xy) + vec2i({offset}), vec2i(0), hi), 0)"
            );
            let value = if names[src] == "MAIN" {
                texel
            } else if negative {
                format!("max(-{texel}, vec4f(0))")
            } else {
                format!("max({texel}, vec4f(0))")
            };
            let columns = weights
                .as_chunks::<4>()
                .0
                .iter()
                .map(|v| format!("vec4f({})", v.join(",")))
                .collect::<Vec<_>>();
            writeln!(code, "result += mat4x4f({}) * {value};", columns.join(",")).unwrap();
            count += 1;
        }
    }
    assert_eq!(
        count,
        if names[0] == "MAIN" {
            9
        } else if names.len() == 7 {
            14
        } else {
            18 * names.len()
        }
    );
    let bias = layer
        .split_once("result += vec4(")
        .unwrap()
        .1
        .split_once(");")
        .unwrap()
        .0;
    writeln!(
        code,
        "textureStore(dst, id.xy, result + vec4f({bias}));\n}}"
    )
    .unwrap();
    code
}
