use std::path::Path;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3};
use wgpu::util::DeviceExt;
use winit::window::Window;

mod animation;
mod gltf_loader;
mod retarget;
use gltf_loader::{AlphaMode, LoadedModel, TextureData, Vertex};

/// Outcome of attempting to render a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderStatus {
    /// A frame was rendered and presented.
    Rendered,
    /// The surface is temporarily unavailable (timeout / occluded); skip this frame.
    Skipped,
    /// The surface configuration is stale; reconfigure and try again.
    Reconfigure,
    /// Unrecoverable error.
    Failed,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlobalsUniform {
    view_proj: [[f32; 4]; 4],
    light_dir: [f32; 4],
    eye: [f32; 4],
    params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ModelUniform {
    model: [[f32; 4]; 4],
    base_color: [f32; 4],
    /// metallic, roughness, alpha cutoff, alpha mode.
    material: [f32; 4],
    /// emissive rgb, texture flag bits.
    emissive: [f32; 4],
    /// normal scale, occlusion strength, unused.
    params: [f32; 4],
}

const MAX_JOINTS: usize = 512;
/// Render the scene at 2x and resolve it down to the overlay size. This keeps
/// hair and cloth silhouettes smooth without relying on driver MSAA resolve,
/// which is unstable on some transparent DirectComposition swapchains.
const PREFERRED_SSAA_FACTOR: u32 = 2;
const MAX_SCENE_PIXELS: u64 = 4096 * 4096;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct JointMatrix([[f32; 4]; 4]);

struct GpuPrimitive {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
    bind_group: wgpu::BindGroup,
    model_buffer: wgpu::Buffer,
    base_color_factor: [f32; 4],
    material: [f32; 4],
    emissive: [f32; 4],
    params: [f32; 4],
    alpha_mode: AlphaMode,
}

fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Uint32x4,
        4 => Float32x4, 5 => Uint32x4, 6 => Float32x4, 7 => Float32x4
    ];
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRS,
    }
}

pub struct Renderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    opaque_pipeline: wgpu::RenderPipeline,
    blend_pipeline: wgpu::RenderPipeline,
    ui_pipeline: wgpu::RenderPipeline,
    ui_text_pipeline: wgpu::RenderPipeline,
    ui_text_bind_group: wgpu::BindGroup,
    ui_text_size: (u32, u32),
    ssaa_factor: u32,
    scene_view: wgpu::TextureView,
    scene_bind_group: wgpu::BindGroup,
    blit_pipeline: wgpu::RenderPipeline,
    blit_layout: wgpu::BindGroupLayout,
    _scene_sampler: wgpu::Sampler,
    depth_view: wgpu::TextureView,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    _sampler: wgpu::Sampler,
    primitives: Vec<GpuPrimitive>,
    model_animation: gltf_loader::LoadedModel,
    retarget: Option<retarget::RetargetSet>,
    fit: Mat4,
    idle_time: f32,
    action: u32,
    action_started: f32,
    skin_matrices: Vec<JointMatrix>,
    skin_buffer: wgpu::Buffer,
    transition_from: Option<(u32, f32)>,
    transition_start: f32,
    pointer: Option<Vec2>,
    pointer_smooth: Vec2,
    opacity: f32,
    perch_scale: f32,
    menu_open: bool,
    menu_hover: Option<usize>,
    screenshot_path: Option<std::path::PathBuf>,
}

impl Renderer {
    pub async fn new(window: Arc<Window>, model_path: &Path) -> anyhow::Result<Self> {
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        let instance = {
            let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
            #[cfg(target_os = "windows")]
            {
                desc.backends = wgpu::Backends::DX12;
                // DirectComposition-backed swapchain is required for transparent windows.
                desc.backend_options.dx12.presentation_system =
                    wgpu::Dx12SwapchainKind::DxgiFromVisual;
            }
            #[cfg(not(target_os = "windows"))]
            {
                desc.backends = wgpu::Backends::PRIMARY;
            }
            wgpu::Instance::new(desc)
        };
        let surface = instance.create_surface(window)?;

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await?;

        let info = adapter.get_info();
        tracing::info!(
            "adapter: {} ({:?}) backend={:?}",
            info.name,
            info.device_type,
            info.backend
        );

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("rustpartner-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                ..Default::default()
            })
            .await?;

        let caps = surface.get_capabilities(&adapter);
        tracing::info!(
            "surface formats={:?} alpha_modes={:?}",
            caps.formats,
            caps.alpha_modes
        );

        let mut config = surface
            .get_default_config(&adapter, width, height)
            .ok_or_else(|| anyhow::anyhow!("surface not supported by adapter"))?;

        if let Some(format) = caps.formats.iter().copied().find(|f| f.is_srgb()) {
            config.format = format;
        }
        config.present_mode = wgpu::PresentMode::Fifo;
        // Allow F12 screenshots to read the presented surface texture.
        config.usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;

        config.alpha_mode = [
            wgpu::CompositeAlphaMode::PreMultiplied,
            wgpu::CompositeAlphaMode::PostMultiplied,
        ]
        .into_iter()
        .find(|mode| caps.alpha_modes.contains(mode))
        .unwrap_or(wgpu::CompositeAlphaMode::Auto);
        tracing::info!("using alpha_mode={:?}", config.alpha_mode);
        config.view_formats = vec![];

        let ssaa_factor = scene_ssaa_factor(width, height);
        tracing::info!("using ssaa_factor={ssaa_factor}");

        surface.configure(&device, &config);

        // --- Load model ---
        let model = gltf_loader::load(model_path)?;
        let fit = model.fit_matrix();
        let retarget = if std::env::var_os("RP_NO_RETARGET").is_some() {
            None
        } else {
            let directory = animations_dir(model_path);
            match retarget::RetargetSet::load(&model, &directory) {
                Ok(clips) => Some(clips),
                Err(error) => {
                    tracing::warn!("external animation clips unavailable: {error:#}");
                    None
                }
            }
        };

        // --- Shader & pipeline ---
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("model-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });

        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let _model_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("model-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let skinned_model_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("skinned-model-layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 5,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 6,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("model-pipeline-layout"),
            bind_group_layouts: &[Some(&globals_layout), Some(&skinned_model_layout)],
            immediate_size: 0,
        });

        const UI_ATTRIBUTES: [wgpu::VertexAttribute; 2] =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];
        let ui_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("action-menu-shader"),
            source: wgpu::ShaderSource::Wgsl(r#"
                struct Out { @builtin(position) position: vec4<f32>, @location(0) color: vec4<f32> };
                @vertex fn vs_main(@location(0) position: vec3<f32>, @location(1) color: vec4<f32>) -> Out {
                    var out: Out; out.position = vec4<f32>(position, 1.0); out.color = color; return out;
                }
                @fragment fn fs_main(in: Out) -> @location(0) vec4<f32> {
                    return vec4<f32>(in.color.rgb * in.color.a, in.color.a);
                }
            "#.into()),
        });
        let ui_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("action-menu-pipeline"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &ui_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 28,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &UI_ATTRIBUTES,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &ui_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        // The action menu labels are baked into a small RGBA atlas so the
        // renderer does not need a full font stack just for five buttons.
        let label_atlas =
            image::load_from_memory(include_bytes!("../../assets/ui/menu_labels.png"))
                .map_err(|err| anyhow::anyhow!("could not decode action menu labels: {err}"))?
                .to_rgba8();
        let (label_width, label_height) = label_atlas.dimensions();
        let label_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("action-menu-label-atlas"),
            size: wgpu::Extent3d {
                width: label_width,
                height: label_height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &label_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &label_atlas,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * label_width),
                rows_per_image: Some(label_height),
            },
            wgpu::Extent3d {
                width: label_width,
                height: label_height,
                depth_or_array_layers: 1,
            },
        );
        let label_view = label_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let label_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("action-menu-label-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let ui_text_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("action-menu-label-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let ui_text_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("action-menu-label-bind-group"),
            layout: &ui_text_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&label_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&label_sampler),
                },
            ],
        });
        let ui_text_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("action-menu-label-pipeline-layout"),
                bind_group_layouts: &[Some(&ui_text_layout)],
                immediate_size: 0,
            });
        const UI_TEXT_ATTRIBUTES: [wgpu::VertexAttribute; 2] =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2];
        let ui_text_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("action-menu-label-shader"),
            source: wgpu::ShaderSource::Wgsl(
                r#"
                struct Out {
                    @builtin(position) position: vec4<f32>,
                    @location(0) uv: vec2<f32>,
                };
                @vertex fn vs_main(
                    @location(0) position: vec3<f32>,
                    @location(1) uv: vec2<f32>,
                ) -> Out {
                    var out: Out;
                    out.position = vec4<f32>(position, 1.0);
                    out.uv = uv;
                    return out;
                }
                @group(0) @binding(0) var label_atlas: texture_2d<f32>;
                @group(0) @binding(1) var label_sampler: sampler;
                @fragment fn fs_main(in: Out) -> @location(0) vec4<f32> {
                    let c = textureSample(label_atlas, label_sampler, in.uv);
                    return vec4<f32>(c.rgb * c.a, c.a);
                }
                "#
                .into(),
            ),
        });
        let ui_text_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("action-menu-label-pipeline"),
            layout: Some(&ui_text_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &ui_text_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 20,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &UI_TEXT_ATTRIBUTES,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &ui_text_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let make_model_pipeline =
            |label: &'static str, blend: Option<wgpu::BlendState>, depth_write: bool| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[Some(vertex_layout())],
                    },
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        strip_index_format: None,
                        front_face: wgpu::FrontFace::Ccw,
                        cull_mode: None,
                        unclipped_depth: false,
                        polygon_mode: wgpu::PolygonMode::Fill,
                        conservative: false,
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(depth_write),
                        depth_compare: Some(wgpu::CompareFunction::Less),
                        stencil: wgpu::StencilState::default(),
                        bias: wgpu::DepthBiasState::default(),
                    }),
                    multisample: wgpu::MultisampleState::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs_main"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: config.format,
                            blend,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            };
        let opaque_pipeline = make_model_pipeline("model-opaque-pipeline", None, true);
        let blend_pipeline = make_model_pipeline(
            "model-blend-pipeline",
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            false,
        );

        let blit_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blit-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("blit.wgsl").into()),
        });
        let blit_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blit-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let blit_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("blit-pipeline"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("blit-pipeline-layout"),
                    bind_group_layouts: &[Some(&blit_layout)],
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module: &blit_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &blit_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let scene_view = create_scene_view(&device, config.format, width, height, ssaa_factor);
        let scene_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("scene-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let scene_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene-bind-group"),
            layout: &blit_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&scene_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&scene_sampler),
                },
            ],
        });

        // --- Globals uniform + bind group ---
        let globals_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals-uniform"),
            size: std::mem::size_of::<GlobalsUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("base-color-sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let globals_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals-bind-group"),
            layout: &globals_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        anyhow::ensure!(
            model.joints.len() <= MAX_JOINTS,
            "model has {} joints; maximum supported is {}",
            model.joints.len(),
            MAX_JOINTS
        );
        let (initial_skin, initial_mesh_world) = model.sample_with_mesh_transform(0.0);
        let mut skin_data = vec![JointMatrix(Mat4::IDENTITY.to_cols_array_2d()); MAX_JOINTS];
        for (dst, src) in skin_data.iter_mut().zip(initial_skin) {
            dst.0 = src.to_cols_array_2d();
        }
        let skin_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("joint-matrix-storage"),
            contents: bytemuck::cast_slice(&skin_data),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let primitives =
            build_primitives(&device, &queue, &model, &skinned_model_layout, &skin_buffer)?;
        for primitive in &primitives {
            let uniform = ModelUniform {
                model: (fit * initial_mesh_world).to_cols_array_2d(),
                base_color: primitive.base_color_factor,
                material: primitive.material,
                emissive: primitive.emissive,
                params: primitive.params,
            };
            queue.write_buffer(&primitive.model_buffer, 0, bytemuck::bytes_of(&uniform));
        }
        tracing::info!("prepared {} GPU primitive(s)", primitives.len());

        let depth_view = create_depth_view(&device, width * ssaa_factor, height * ssaa_factor);

        Ok(Self {
            surface,
            device,
            queue,
            config,
            opaque_pipeline,
            blend_pipeline,
            ui_pipeline,
            ui_text_pipeline,
            ui_text_bind_group,
            ui_text_size: (label_width, label_height),
            ssaa_factor,
            scene_view,
            scene_bind_group,
            blit_pipeline,
            blit_layout,
            _scene_sampler: scene_sampler,
            depth_view,
            globals_buffer,
            globals_bind_group,
            _sampler: sampler,
            primitives,
            fit,
            idle_time: 0.0,
            action: 0,
            action_started: 0.0,
            skin_matrices: skin_data,
            skin_buffer,
            transition_from: None,
            transition_start: 0.0,
            pointer: None,
            pointer_smooth: Vec2::ZERO,
            model_animation: model,
            retarget,
            opacity: 1.0,
            perch_scale: 1.0,
            menu_open: false,
            menu_hover: None,
            screenshot_path: None,
        })
    }

    pub fn request_screenshot(&mut self, path: std::path::PathBuf) {
        tracing::info!("screenshot requested: {}", path.display());
        self.screenshot_path = Some(path);
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.ssaa_factor = scene_ssaa_factor(width, height);
        self.scene_view = create_scene_view(
            &self.device,
            self.config.format,
            width,
            height,
            self.ssaa_factor,
        );
        self.scene_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene-bind-group"),
            layout: &self.blit_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&self.scene_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self._scene_sampler),
                },
            ],
        });
        self.depth_view = create_depth_view(
            &self.device,
            width * self.ssaa_factor,
            height * self.ssaa_factor,
        );
    }

    pub fn set_idle_time(&mut self, seconds: f32) {
        self.idle_time = seconds.max(0.0);
    }

    /// Cursor position in normalized window coordinates: x from -1 (left) to
    /// +1 (right), y from -1 (top) to +1 (bottom). `None` when the cursor has
    /// left the window, which lets the character return to a neutral gaze.
    pub fn set_pointer(&mut self, pointer: Option<Vec2>) {
        self.pointer = pointer;
    }

    pub fn set_action(&mut self, action: u32, start_time: f32) {
        if action != self.action {
            self.transition_from = Some((self.action, self.action_started));
            self.transition_start = self.idle_time;
        }
        self.action = action;
        self.action_started = start_time;
    }

    pub fn set_action_menu(&mut self, open: bool, hover: Option<usize>) {
        self.menu_open = open;
        self.menu_hover = hover;
    }

    /// Scale the character down while it perches on a window edge. The model is
    /// scaled around its feet so it stays anchored to the bottom of the overlay.
    pub fn set_perch(&mut self, active: bool, scale: f32) {
        self.perch_scale = if active { scale.clamp(0.2, 1.0) } else { 1.0 };
    }

    fn draw_menu(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.menu_open {
            return;
        }
        let (w, h) = (self.config.width as f32, self.config.height as f32);
        for i in 0..5 {
            let x0 = 18.0 / w * 2.0 - 1.0;
            let x1 = 208.0 / w * 2.0 - 1.0;
            let top = 18.0 + i as f32 * 49.0;
            let y0 = 1.0 - top / h * 2.0;
            let y1 = 1.0 - (top + 43.0) / h * 2.0;
            let (r, g, b) = if self.menu_hover == Some(i) {
                (0.12, 0.48, 0.67)
            } else {
                (0.09, 0.12, 0.18)
            };
            let color = [r, g, b, 0.94];
            let rect = [
                [x0, y0, 0.0],
                [x1, y0, 0.0],
                [x0, y1, 0.0],
                [x0, y1, 0.0],
                [x1, y0, 0.0],
                [x1, y1, 0.0],
            ];
            let verts: Vec<[f32; 7]> = rect
                .iter()
                .map(|p| [p[0], p[1], p[2], color[0], color[1], color[2], color[3]])
                .collect();
            let buffer = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("action-menu-button"),
                    contents: bytemuck::cast_slice(&verts),
                    usage: wgpu::BufferUsages::VERTEX,
                });
            pass.set_pipeline(&self.ui_pipeline);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..6, 0..1);
        }

        // Draw the baked labels on top of the button backgrounds. The atlas is
        // one cell per row, matching the button rectangle exactly.
        let atlas_height = self.ui_text_size.1 as f32;
        if atlas_height > 0.0 {
            let row_height = atlas_height / 5.0;
            let mut verts: Vec<[f32; 5]> = Vec::with_capacity(30);
            for i in 0..5 {
                let x0 = 18.0 / w * 2.0 - 1.0;
                let x1 = 208.0 / w * 2.0 - 1.0;
                let top = 18.0 + i as f32 * 49.0;
                let y0 = 1.0 - top / h * 2.0;
                let y1 = 1.0 - (top + 43.0) / h * 2.0;
                let v0 = i as f32 * row_height / atlas_height;
                let v1 = (i as f32 + 1.0) * row_height / atlas_height;
                let quad = [
                    ([x0, y0, 0.0], [0.0, v0]),
                    ([x1, y0, 0.0], [1.0, v0]),
                    ([x0, y1, 0.0], [0.0, v1]),
                    ([x0, y1, 0.0], [0.0, v1]),
                    ([x1, y0, 0.0], [1.0, v0]),
                    ([x1, y1, 0.0], [1.0, v1]),
                ];
                verts.extend(
                    quad.into_iter()
                        .map(|(p, uv)| [p[0], p[1], p[2], uv[0], uv[1]]),
                );
            }
            let buffer = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("action-menu-label-vertices"),
                    contents: bytemuck::cast_slice(&verts),
                    usage: wgpu::BufferUsages::VERTEX,
                });
            pass.set_pipeline(&self.ui_text_pipeline);
            pass.set_bind_group(0, &self.ui_text_bind_group, &[]);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..verts.len() as u32, 0..1);
        }
    }

    fn action_state(id: u32, started: f32, t: f32) -> animation::ActionState {
        match id {
            1 => animation::ActionState::selected(animation::Action::Wave, t - started),
            2 => animation::ActionState::selected(animation::Action::Dance, t - started),
            3 => animation::ActionState::selected(animation::Action::LookAround, t - started),
            4 => animation::ActionState::selected(animation::Action::Walk, t - started),
            _ => animation::ActionState::idle(t),
        }
    }

    fn current_view_proj(&self) -> Mat4 {
        let aspect = self.config.width as f32 / self.config.height as f32;
        // A real perspective projection is essential for a 3D desktop pet:
        // with a purely orthographic front view, forward/back leg swings have
        // zero screen-space motion and a walk looks like it is only bobbing.
        let proj =
            glam::camera::rh::proj::directx::perspective(24.0f32.to_radians(), aspect, 0.1, 100.0);
        let view = glam::camera::rh::view::look_at_mat4(
            Vec3::new(0.0, 0.08, 5.4),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::Y,
        );
        proj * view
    }

    pub fn render(&mut self) -> RenderStatus {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => frame,
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return RenderStatus::Skipped;
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                return RenderStatus::Reconfigure;
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                tracing::error!("surface validation error while acquiring frame");
                return RenderStatus::Failed;
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let action = Self::action_state(self.action, self.action_started, self.idle_time);
        let t = self.idle_time;
        let gaze_target = self.pointer.unwrap_or(Vec2::ZERO);
        self.pointer_smooth = self.pointer_smooth.lerp(gaze_target, 0.14);
        let gaze = self.pointer_smooth;
        let (sampled, mesh_world, mut bob) =
            self.model_animation
                .sample_current(t, action, gaze, self.retarget.as_ref());
        let mut pose = sampled;
        let mut transition_done = false;
        if let Some((old_id, old_started)) = self.transition_from {
            let elapsed = (self.idle_time - self.transition_start).max(0.0);
            let raw = (elapsed / 0.22).clamp(0.0, 1.0);
            let blend = raw * raw * (3.0 - 2.0 * raw);
            if raw >= 1.0 {
                transition_done = true;
            } else {
                let old_action = Self::action_state(old_id, old_started, self.idle_time);
                let (old_pose, _, old_bob) = self.model_animation.sample_current(
                    t,
                    old_action,
                    gaze,
                    self.retarget.as_ref(),
                );
                for (dst, old) in pose.iter_mut().zip(old_pose) {
                    *dst = Mat4::from_cols(
                        old.x_axis.lerp(dst.x_axis, blend),
                        old.y_axis.lerp(dst.y_axis, blend),
                        old.z_axis.lerp(dst.z_axis, blend),
                        old.w_axis.lerp(dst.w_axis, blend),
                    );
                }
                bob = old_bob.lerp(bob, blend);
            }
        }
        if transition_done {
            self.transition_from = None;
        }
        for (dst, src) in self.skin_matrices.iter_mut().zip(pose) {
            dst.0 = src.to_cols_array_2d();
        }
        self.queue.write_buffer(
            &self.skin_buffer,
            0,
            bytemuck::cast_slice(&self.skin_matrices),
        );
        let idle = Mat4::IDENTITY;

        let globals = GlobalsUniform {
            view_proj: self.current_view_proj().to_cols_array_2d(),
            light_dir: [-0.35, 0.55, 0.75, 0.0],
            eye: [0.0, 0.08, 5.4, 1.0],
            params: [0.35, self.opacity, 0.0, 0.0],
        };
        self.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame-encoder"),
            });

        for prim in &self.primitives {
            // `bob` is expressed in the normalized view space, so it must be
            // applied after the fit transform instead of being scaled up by it.
            // A slight yaw shows the character in three-quarter view, making
            // forward/back limb motion readable instead of edge-on.
            //
            // Perch mode scales the fitted character around its soles. The
            // fitted box is 1.78 units tall and centered on the origin, so its
            // bottom edge is -0.89; the soles touch that edge. Scaling by `s`
            // moves them to -0.89 * s, and the anchor translation keeps them
            // fixed at the bottom of the overlay.
            let scale = self.perch_scale;
            let anchor = -0.89 * (1.0 - scale);
            let model = Mat4::from_translation(Vec3::new(0.0, anchor, 0.0))
                * Mat4::from_scale(Vec3::splat(scale))
                * Mat4::from_translation(bob)
                * self.fit
                * Mat4::from_rotation_y(0.38)
                * idle
                * mesh_world;
            let uniform = ModelUniform {
                model: model.to_cols_array_2d(),
                base_color: prim.base_color_factor,
                material: prim.material,
                emissive: prim.emissive,
                params: prim.params,
            };
            self.queue
                .write_buffer(&prim.model_buffer, 0, bytemuck::bytes_of(&uniform));
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.scene_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            let mut blend = false;
            pass.set_pipeline(&self.opaque_pipeline);
            for prim in &self.primitives {
                let want_blend = prim.alpha_mode == AlphaMode::Blend;
                if want_blend != blend {
                    blend = want_blend;
                    pass.set_pipeline(if blend {
                        &self.blend_pipeline
                    } else {
                        &self.opaque_pipeline
                    });
                }
                pass.set_bind_group(1, &prim.bind_group, &[]);
                pass.set_vertex_buffer(0, prim.vertex_buffer.slice(..));
                pass.set_index_buffer(prim.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..prim.index_count, 0, 0..1);
            }
            self.draw_menu(&mut pass);
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("blit-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.blit_pipeline);
            pass.set_bind_group(0, &self.scene_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        let capture = self.screenshot_path.take().map(|path| {
            let width = self.config.width;
            let height = self.config.height;
            let padded_row = (width * 4).div_ceil(256) * 256;
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("screenshot-readback"),
                size: (padded_row as u64) * (height as u64),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &frame.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded_row),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            (path, buffer, padded_row)
        });

        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);

        if let Some((path, buffer, padded_row)) = capture {
            tracing::info!("capturing frame to {}", path.display());
            let slice = buffer.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |result| {
                let _ = tx.send(result);
            });
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
            if rx.recv().map(|r| r.is_ok()).unwrap_or(false)
                && let Ok(data) = slice.get_mapped_range()
            {
                let bgra = matches!(
                    self.config.format,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
                );
                if let Some(parent) = path.parent()
                    && let Err(err) = std::fs::create_dir_all(parent)
                {
                    tracing::warn!("could not create screenshot directory: {err}");
                }
                if let Err(err) = write_bmp(
                    &path,
                    self.config.width,
                    self.config.height,
                    &data,
                    padded_row as usize,
                    bgra,
                ) {
                    tracing::warn!("could not save screenshot: {err}");
                }
                drop(data);
            }
            buffer.unmap();
        }

        RenderStatus::Rendered
    }
}

fn write_bmp(
    path: &Path,
    width: u32,
    height: u32,
    pixels: &[u8],
    padded_row: usize,
    bgra: bool,
) -> std::io::Result<()> {
    let row_bytes = width as usize * 4;
    let image_bytes = row_bytes * height as usize;
    let mut out = Vec::with_capacity(54 + image_bytes);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + image_bytes) as u32).to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(-(height as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(image_bytes as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]);

    // Composite over a dark neutral background so the character is readable
    // even though the overlay itself is transparent.
    const BG: f32 = 28.0;
    for y in 0..height as usize {
        let start = y * padded_row;
        for x in 0..width as usize {
            let i = start + x * 4;
            let (r, g, b, a) = if bgra {
                (pixels[i + 2], pixels[i + 1], pixels[i], pixels[i + 3])
            } else {
                (pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3])
            };
            let alpha = a as f32 / 255.0;
            let mix = |c: u8| ((c as f32 * alpha + BG * (1.0 - alpha)).clamp(0.0, 255.0)) as u8;
            out.extend_from_slice(&[mix(b), mix(g), mix(r), 255]);
        }
    }
    std::fs::write(path, out)
}

fn animations_dir(model_path: &Path) -> std::path::PathBuf {
    if let Ok(directory) = std::env::var("RP_ANIMATIONS") {
        return std::path::PathBuf::from(directory);
    }
    // A custom model usually lives in the same `assets/models` tree, so prefer
    // the sibling `assets/animations` directory before falling back to the
    // project copy used by development builds.
    if let Some(assets) = model_path.parent().and_then(|parent| parent.parent()) {
        let candidate = assets.join("animations");
        if candidate.is_dir() {
            return candidate;
        }
    }
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/animations")
}

fn scene_ssaa_factor(width: u32, height: u32) -> u32 {
    let scaled_width = width as u64 * PREFERRED_SSAA_FACTOR as u64;
    let scaled_height = height as u64 * PREFERRED_SSAA_FACTOR as u64;
    if scaled_width * scaled_height <= MAX_SCENE_PIXELS {
        PREFERRED_SSAA_FACTOR
    } else {
        1
    }
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("depth-texture"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn create_scene_view(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    ssaa_factor: u32,
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene-color-texture"),
        size: wgpu::Extent3d {
            width: (width * ssaa_factor).max(1),
            height: (height * ssaa_factor).max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    data: &TextureData,
    srgb: bool,
) -> wgpu::TextureView {
    let width = data.width.max(1);
    let height = data.height.max(1);
    let mip_level_count = width.max(height).ilog2() + 1;
    let format = if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(if srgb {
            "base-color-texture"
        } else {
            "material-texture"
        }),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    let mut level = image::RgbaImage::from_raw(width, height, data.rgba.clone())
        .unwrap_or_else(|| image::RgbaImage::from_pixel(width, height, image::Rgba([255; 4])));
    let mut level_width = width;
    let mut level_height = height;
    for mip in 0..mip_level_count {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: mip,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            level.as_raw(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * level_width),
                rows_per_image: Some(level_height),
            },
            wgpu::Extent3d {
                width: level_width,
                height: level_height,
                depth_or_array_layers: 1,
            },
        );
        if mip + 1 < mip_level_count {
            level_width = (level_width / 2).max(1);
            level_height = (level_height / 2).max(1);
            level = image::imageops::resize(
                &level,
                level_width,
                level_height,
                image::imageops::FilterType::Triangle,
            );
        }
    }
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn white_texture(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    upload_texture(
        device,
        queue,
        &TextureData {
            width: 1,
            height: 1,
            rgba: vec![255, 255, 255, 255],
        },
        false,
    )
}

fn flat_normal_texture(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    upload_texture(
        device,
        queue,
        &TextureData {
            width: 1,
            height: 1,
            rgba: vec![128, 128, 255, 255],
        },
        false,
    )
}

fn build_primitives(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    model: &LoadedModel,
    model_layout: &wgpu::BindGroupLayout,
    skin_buffer: &wgpu::Buffer,
) -> anyhow::Result<Vec<GpuPrimitive>> {
    let mut result = Vec::new();
    for prim in &model.primitives {
        if prim.indices.is_empty() || prim.vertices.is_empty() {
            continue;
        }

        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("primitive-vertices"),
            contents: bytemuck::cast_slice(&prim.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("primitive-indices"),
            contents: bytemuck::cast_slice(&prim.indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        let base_color_view = match &prim.base_color_texture {
            Some(data) => upload_texture(device, queue, data, true),
            None => white_texture(device, queue),
        };
        let normal_view = match &prim.normal_texture {
            Some(data) => upload_texture(device, queue, data, false),
            None => flat_normal_texture(device, queue),
        };
        let metallic_roughness_view = match &prim.metallic_roughness_texture {
            Some(data) => upload_texture(device, queue, data, false),
            None => white_texture(device, queue),
        };
        let occlusion_view = match &prim.occlusion_texture {
            Some(data) => upload_texture(device, queue, data, false),
            None => white_texture(device, queue),
        };
        let emissive_view = match &prim.emissive_texture {
            Some(data) => upload_texture(device, queue, data, true),
            None => white_texture(device, queue),
        };

        let mut flags = 0u32;
        if prim.normal_texture.is_some() {
            flags |= 1;
        }
        if prim.metallic_roughness_texture.is_some() {
            flags |= 1 << 1;
        }
        if prim.occlusion_texture.is_some() {
            flags |= 1 << 2;
        }
        if prim.emissive_texture.is_some() {
            flags |= 1 << 3;
        }
        let material = [
            prim.metallic_factor,
            prim.roughness_factor,
            prim.alpha_cutoff,
            prim.alpha_mode.as_u32() as f32,
        ];
        let emissive = [
            prim.emissive_factor[0],
            prim.emissive_factor[1],
            prim.emissive_factor[2],
            flags as f32,
        ];
        let params = [prim.normal_scale, prim.occlusion_strength, 0.0, 0.0];
        let uniform = ModelUniform {
            model: (model.fit_matrix() * prim.transform).to_cols_array_2d(),
            base_color: prim.base_color_factor,
            material,
            emissive,
            params,
        };
        let uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("primitive-uniform"),
            contents: bytemuck::bytes_of(&uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("primitive-bind-group"),
            layout: model_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&base_color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: skin_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&normal_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&metallic_roughness_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&occlusion_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&emissive_view),
                },
            ],
        });

        result.push(GpuPrimitive {
            vertex_buffer,
            index_buffer,
            index_count: prim.indices.len() as u32,
            bind_group,
            model_buffer: uniform_buffer,
            base_color_factor: prim.base_color_factor,
            material,
            emissive,
            params,
            alpha_mode: prim.alpha_mode,
        });
    }
    result.sort_by_key(|primitive| primitive.alpha_mode == AlphaMode::Blend);
    Ok(result)
}
