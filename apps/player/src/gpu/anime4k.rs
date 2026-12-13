//! Reuse the model's compute pipelines and feature textures across frames.
use crate::playback::Anime4k;
use plico_wgpu::ExternalTexture;
use std::sync::Arc;
use wgpu::*;

struct Layer {
    inputs: &'static [usize],
    output: usize,
    code: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/anime4k.rs"));

pub(super) struct Network {
    pub model: Anime4k,
    passes: Vec<(ComputePipeline, BindGroup, Extent3d)>,
    pub output: Arc<ExternalTexture>,
}

impl Network {
    pub fn new(device: &Device, input: &Texture, model: Anime4k) -> Self {
        let layers = match model {
            Anime4k::Light => S,
            Anime4k::Balanced => M,
            Anime4k::Quality => L,
            Anime4k::Off => unreachable!(),
        };
        let texture = |scale, format| {
            device.create_texture(&TextureDescriptor {
                label: Some("Anime4K CNN"),
                size: Extent3d {
                    width: input.width() * scale,
                    height: input.height() * scale,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                texture_binding_view_dimension: None,
                format,
                usage: TextureUsages::STORAGE_BINDING
                    | TextureUsages::TEXTURE_BINDING
                    | TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        let slots = layers.iter().map(|l| l.output).max().unwrap();
        let mut views = vec![input.create_view(&Default::default())];
        views.extend(
            (0..slots)
                .map(|_| texture(1, TextureFormat::Rgba16Float).create_view(&Default::default())),
        );
        let output = texture(2, TextureFormat::Rgba8Unorm);
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let result = output.create_view(&Default::default());
        let mut passes = Vec::with_capacity(layers.len());
        for layer in layers {
            let module = device.create_shader_module(ShaderModuleDescriptor {
                label: Some("Anime4K"),
                source: ShaderSource::Wgsl(layer.code.into()),
            });
            let pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
                label: None,
                layout: None,
                module: &module,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
            let final_pass = layer.output == 0;
            let dst = if final_pass {
                &result
            } else {
                &views[layer.output]
            };
            let mut entries = layer
                .inputs
                .iter()
                .map(|&i| &views[i])
                .chain([dst])
                .enumerate()
                .map(|(i, view)| BindGroupEntry {
                    binding: i as u32,
                    resource: BindingResource::TextureView(view),
                })
                .collect::<Vec<_>>();
            if final_pass {
                entries.push(BindGroupEntry {
                    binding: entries.len() as u32,
                    resource: BindingResource::Sampler(&sampler),
                });
            }
            let group = device.create_bind_group(&BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &entries,
            });
            passes.push((
                pipeline,
                group,
                if final_pass {
                    output.size()
                } else {
                    input.size()
                },
            ));
        }
        let size = [output.width(), output.height()];
        let output = Arc::new(ExternalTexture::new(output, size));
        Self {
            model,
            passes,
            output,
        }
    }

    pub fn encode(&self, device: &Device) -> CommandBuffer {
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            for (pipeline, group, size) in &self.passes {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups(size.width.div_ceil(8), size.height.div_ceil(8), 1);
            }
        }
        encoder.finish()
    }
}
