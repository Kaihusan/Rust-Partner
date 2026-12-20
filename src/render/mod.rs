use std::path::Path;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3};
use wgpu::util::DeviceExt;
use winit::window::Window;

mod animation;
mod expression;
pub mod font;
mod gltf_loader;
mod retarget;
mod spring;
pub mod ui;
pub use animation::Expression;
use animation::ExpressionVisuals;
use gltf_loader::{AlphaMode, InteractionMotion, LoadedModel, NodeData, TextureData, Vertex};

use crate::i18n::Language;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CameraMode {
    Full,
    Face,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MaterialKind {
    Cloth = 0,
    Face = 1,
    Hair = 2,
    Eye = 3,
    Metal = 4,
    Fx = 5,
}

impl MaterialKind {
    fn classify(material_name: &str, alpha_mode: AlphaMode, metallic_factor: f32) -> Self {
        let lower = material_name.to_ascii_lowercase();
        if alpha_mode == AlphaMode::Blend || lower.contains("fx") || lower.contains("effect") {
            Self::Fx
        } else if lower.contains("eye") || lower.contains("iris") {
            Self::Eye
        } else if lower.contains("face") || lower.contains("skin") || lower.contains("head") {
            Self::Face
        } else if lower.contains("hair") || lower.contains("bangs") {
            Self::Hair
        } else if lower.contains("item") || lower.contains("metal") || metallic_factor >= 0.2 {
            Self::Metal
        } else {
            Self::Cloth
        }
    }

    fn as_f32(self) -> f32 {
        self as u32 as f32
    }

    fn casts_outline(self) -> bool {
        !matches!(self, Self::Eye | Self::Fx)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlobalsUniform {
    view_proj: [[f32; 4]; 4],
    light_dir: [f32; 4],
    eye: [f32; 4],
    /// x = ambient multiplier, y = overlay opacity, z = blink closure, w = outline alpha.
    params: [f32; 4],
    /// xy = smoothed eye gaze (-1..1), z = outline thickness scale, w = elapsed time.
    gaze_params: [f32; 4],
    /// xyz = world-space forward direction of the character's head/body for clean anime face shading.
    head_forward: [f32; 4],
    /// Morph target weights 0..3: blink_L, blink_R, happy_L, happy_R.
    morph_weights_0: [f32; 4],
    /// Morph target weights 4..7: wide_eyes, angry_eyes, sad_eyes, unused.
    morph_weights_1: [f32; 4],
    /// x = cheek blush, y = upper-face gloom, z = unused, w = eye sparkle.
    face_fx: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ShadowUniform {
    view_proj: [[f32; 4]; 4],
    /// xyz = shadow center in world space, w = radius_x.
    center_rx: [f32; 4],
    /// x = radius_z, y = opacity, z = softness, w = unused.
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
    /// normal scale, occlusion strength, unused, eye primitive flag.
    params: [f32; 4],
    /// Expression decal: layer a, layer b, blend, strength.
    expression: [f32; 4],
    /// Expression decal rectangle in face UV space: u0, v0, u1, v1.
    decal_rect: [f32; 4],
    /// Eye centre in model space: x = distance from the centre line, y = height.
    /// Only used by the eye primitive (see params.w).
    eye: [f32; 4],
    /// Morph target metadata: x = vertex_count, y = morph_target_count (0..8).
    morph_info: [f32; 4],
}

const MAX_JOINTS: usize = 512;
/// The face decal atlas has one 512×512 tile per expression, stacked
/// vertically. The rectangle below is the face UV region covered by the
/// decal; it is wide enough for the mouth, chin, and a little blush.
const FACE_DECAL_RECT: [f32; 4] = [0.36, 0.36, 0.64, 0.66];
/// Three-quarter presentation angle used while idle and during gestures.
const BASE_YAW: f32 = 0.38;
/// Turn the body toward the direction of travel in a natural three-quarter
/// profile (~75°) so forward strides read clearly without turning flat 2D.
const WALK_YAW_RIGHT: f32 = 1.32;
const WALK_YAW_LEFT: f32 = -1.32;
/// Render the scene at 2x and resolve it down to the overlay size. This keeps
/// hair and cloth silhouettes smooth without relying on driver MSAA resolve,
/// which is unstable on some transparent DirectComposition swapchains.
const PREFERRED_SSAA_FACTOR: u32 = 2;
const MAX_SCENE_PIXELS: u64 = 4096 * 4096;

/// Eyelid closure over a blink, `elapsed` seconds after it starts.
fn blink_curve(elapsed: f32) -> f32 {
    const CLOSE: f32 = 0.085;
    const HOLD: f32 = 0.045;
    const OPEN: f32 = 0.17;
    fn smooth(p: f32) -> f32 {
        let p = p.clamp(0.0, 1.0);
        p * p * (3.0 - 2.0 * p)
    }
    if elapsed <= 0.0 {
        0.0
    } else if elapsed < CLOSE {
        smooth(elapsed / CLOSE)
    } else if elapsed < CLOSE + HOLD {
        1.0
    } else if elapsed < CLOSE + HOLD + OPEN {
        1.0 - smooth((elapsed - CLOSE - HOLD) / OPEN)
    } else {
        0.0
    }
}

/// Mouth openness while a speech bubble is visible. Two incommensurate
/// frequencies read as syllables; a slower gate adds phrase-level emphasis.
fn speech_open(t: f32) -> f32 {
    let fast = (t * 22.0).sin() * 0.5 + 0.5;
    let slow = (t * 11.0 + 1.7).sin() * 0.5 + 0.5;
    let gate = 0.35 + 0.65 * ((t * 1.7).sin() * 0.5 + 0.5);
    ((0.18 + 0.60 * fast * slow) * gate).clamp(0.0, 0.78)
}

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
    material_kind: MaterialKind,
    is_face: bool,
    is_eye: bool,
    eye_center: [f32; 2],
    vertex_count: u32,
    morph_target_count: u32,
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
    outline_pipeline: wgpu::RenderPipeline,
    outline_enabled: bool,
    shadow_pipeline: wgpu::RenderPipeline,
    shadow_buffer: wgpu::Buffer,
    shadow_bind_group: wgpu::BindGroup,
    ui_pipeline: wgpu::RenderPipeline,
    ui_text_pipeline: wgpu::RenderPipeline,
    ui_text_bind_group: wgpu::BindGroup,
    ui_color_buffer: Option<wgpu::Buffer>,
    ui_color_capacity: usize,
    ui_color_count: u32,
    ui_text_buffer: Option<wgpu::Buffer>,
    ui_text_capacity: usize,
    ui_text_count: u32,
    ui_dirty: bool,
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
    spring: spring::SpringSolver,
    pose_scratch: Vec<NodeData>,
    old_pose_scratch: Vec<NodeData>,
    world_scratch: Vec<Mat4>,
    palette_scratch: Vec<Mat4>,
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
    eye_gaze_smooth: Vec2,
    /// Single critically-damped spring state for head/neck angles (pitch, yaw, roll).
    head_angles: Vec3,
    head_vel: Vec3,
    speech_amount: f32,
    opacity: f32,
    perch_scale: f32,
    expression: Expression,
    expression_amount: f32,
    expression_from: Option<(Expression, f32, f32)>,
    camera: CameraMode,
    facing: f32,
    /// Smoothed body yaw. Idle uses the three-quarter presentation angle; while
    /// walking the character turns toward the direction of travel so the walk
    /// clip does not look like sideways sliding.
    body_yaw: f32,
    prev_body_yaw: f32,
    prev_bob: Vec3,
    dragging: bool,
    drag_target_vel: Vec2,
    drag_tilt_smooth: Vec2,
    drag_amount_smooth: f32,
    pet_impulse: f32,
    pet_phase: f32,
    last_render_at: Option<f32>,
    blink_started: f32,
    blink_next_at: f32,
    blink_again_at: Option<f32>,
    blink_seed: u32,
    blink_override: Option<f32>,
    ui: ui::UiState,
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
        let mut model = gltf_loader::load(model_path)?;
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
        let spring = spring::SpringSolver::from_skeleton(&model.nodes, &model.node_names);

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
                    wgpu::BindGroupLayoutEntry {
                        binding: 7,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 8,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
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
            label: Some("overlay-ui-shader"),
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
            label: Some("overlay-ui-pipeline"),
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

        // Runtime text is drawn from a baked Segoe UI atlas. Keeping the glyphs
        // in one texture means every label (bubble, menu, chat) shares a single
        // draw call and no platform font stack is needed.
        let font_atlas = image::load_from_memory(include_bytes!("../../assets/ui/font_atlas.png"))
            .map_err(|err| anyhow::anyhow!("could not decode font atlas: {err}"))?
            .to_rgba8();
        let (label_width, label_height) = font_atlas.dimensions();
        let label_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui-font-atlas"),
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
            &font_atlas,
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
            label: Some("overlay-ui-label-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let ui_text_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("overlay-ui-label-layout"),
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
            label: Some("overlay-ui-label-bind-group"),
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
                label: Some("overlay-ui-label-pipeline-layout"),
                bind_group_layouts: &[Some(&ui_text_layout)],
                immediate_size: 0,
            });
        const UI_TEXT_ATTRIBUTES: [wgpu::VertexAttribute; 3] =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4];
        let ui_text_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ui-text-shader"),
            source: wgpu::ShaderSource::Wgsl(
                r#"
                struct Out {
                    @builtin(position) position: vec4<f32>,
                    @location(0) uv: vec2<f32>,
                    @location(1) color: vec4<f32>,
                };
                @vertex fn vs_main(
                    @location(0) position: vec3<f32>,
                    @location(1) uv: vec2<f32>,
                    @location(2) color: vec4<f32>,
                ) -> Out {
                    var out: Out;
                    out.position = vec4<f32>(position, 1.0);
                    out.uv = uv;
                    out.color = color;
                    return out;
                }
                @group(0) @binding(0) var label_atlas: texture_2d<f32>;
                @group(0) @binding(1) var label_sampler: sampler;
                @fragment fn fs_main(in: Out) -> @location(0) vec4<f32> {
                    let c = textureSample(label_atlas, label_sampler, in.uv);
                    let alpha = c.a * in.color.a;
                    return vec4<f32>(in.color.rgb * alpha, alpha);
                }
                "#
                .into(),
            ),
        });
        let ui_text_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("overlay-ui-label-pipeline"),
            layout: Some(&ui_text_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &ui_text_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<ui::TextVertex>() as wgpu::BufferAddress,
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
        let outline_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("model-outline-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_outline"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Front),
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_outline"),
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
        let outline_enabled = std::env::var_os("RP_NO_OUTLINE").is_none();

        let shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("contact-shadow-shader"),
            source: wgpu::ShaderSource::Wgsl(
                r#"
                struct ShadowUniform {
                    view_proj: mat4x4<f32>,
                    center_rx: vec4<f32>,
                    params: vec4<f32>,
                };
                @group(0) @binding(0) var<uniform> shadow: ShadowUniform;

                struct Out {
                    @builtin(position) clip: vec4<f32>,
                    @location(0) local: vec2<f32>,
                };

                @vertex
                fn vs_main(@builtin(vertex_index) idx: u32) -> Out {
                    var corners = array<vec2<f32>, 6>(
                        vec2<f32>(-1.0, -1.0),
                        vec2<f32>( 1.0, -1.0),
                        vec2<f32>( 1.0,  1.0),
                        vec2<f32>(-1.0, -1.0),
                        vec2<f32>( 1.0,  1.0),
                        vec2<f32>(-1.0,  1.0),
                    );
                    let c = corners[idx];
                    let world = vec3<f32>(
                        shadow.center_rx.x + c.x * shadow.center_rx.w,
                        shadow.center_rx.y,
                        shadow.center_rx.z + c.y * shadow.params.x,
                    );
                    var out: Out;
                    out.clip = shadow.view_proj * vec4<f32>(world, 1.0);
                    out.local = c;
                    return out;
                }

                @fragment
                fn fs_main(in: Out) -> @location(0) vec4<f32> {
                    let r2 = dot(in.local, in.local);
                    if r2 >= 1.0 {
                        discard;
                    }
                    let core = exp(-r2 * 4.2);
                    let edge = smoothstep(1.0, 0.0, r2);
                    let alpha = clamp(core * edge * shadow.params.y, 0.0, 0.65);
                    let tint = vec3<f32>(0.05, 0.04, 0.09);
                    return vec4<f32>(tint * alpha, alpha);
                }
                "#
                .into(),
            ),
        });
        let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("contact-shadow-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let shadow_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("contact-shadow-uniform"),
            size: std::mem::size_of::<ShadowUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("contact-shadow-bind-group"),
            layout: &shadow_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: shadow_buffer.as_entire_binding(),
            }],
        });
        let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("contact-shadow-pipeline"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("contact-shadow-pipeline-layout"),
                    bind_group_layouts: &[Some(&shadow_layout)],
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module: &shadow_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shadow_shader,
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
            anisotropy_clamp: 4,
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
        let decal_atlas =
            image::load_from_memory(include_bytes!("../../assets/ui/face_decals.png"))
                .map_err(|err| anyhow::anyhow!("could not decode face decal atlas: {err}"))?
                .to_rgba8();
        let decal_view = upload_decal_texture(
            &device,
            &queue,
            &TextureData {
                width: decal_atlas.width(),
                height: decal_atlas.height(),
                rgba: decal_atlas.into_raw(),
            },
        );
        let primitives = build_primitives(
            &device,
            &queue,
            &model,
            &skinned_model_layout,
            &skin_buffer,
            &decal_view,
        )?;
        // Free CPU-side vertices, indices, and raw uncompressed RGBA textures now
        // that everything lives in GPU buffers/textures.
        model.release_cpu_mesh_data();
        let node_count = model.nodes.len();
        let joint_count = model.joints.len();
        for primitive in &primitives {
            let uniform = ModelUniform {
                model: (fit * initial_mesh_world).to_cols_array_2d(),
                base_color: primitive.base_color_factor,
                material: primitive.material,
                emissive: primitive.emissive,
                params: [
                    primitive.params[0],
                    primitive.params[1],
                    primitive.material_kind.as_f32(),
                    if primitive.is_eye { 1.0 } else { 0.0 },
                ],
                expression: [0.0; 4],
                decal_rect: if primitive.is_face {
                    FACE_DECAL_RECT
                } else {
                    [0.0; 4]
                },
                eye: [primitive.eye_center[0], primitive.eye_center[1], 0.0, 0.0],
                morph_info: [
                    primitive.vertex_count as f32,
                    primitive.morph_target_count as f32,
                    0.0,
                    0.0,
                ],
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
            outline_pipeline,
            outline_enabled,
            shadow_pipeline,
            shadow_buffer,
            shadow_bind_group,
            ui_pipeline,
            ui_text_pipeline,
            ui_text_bind_group,
            ui_color_buffer: None,
            ui_color_capacity: 0,
            ui_color_count: 0,
            ui_text_buffer: None,
            ui_text_capacity: 0,
            ui_text_count: 0,
            ui_dirty: true,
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
            eye_gaze_smooth: Vec2::ZERO,
            head_angles: Vec3::ZERO,
            head_vel: Vec3::ZERO,
            speech_amount: 0.0,
            model_animation: model,
            retarget,
            spring,
            pose_scratch: Vec::with_capacity(node_count),
            old_pose_scratch: Vec::with_capacity(node_count),
            world_scratch: vec![Mat4::IDENTITY; node_count],
            palette_scratch: Vec::with_capacity(joint_count),
            opacity: 1.0,
            perch_scale: 1.0,
            expression: std::env::var("RP_EXPRESSION")
                .ok()
                .and_then(|name| Expression::from_name(&name))
                .unwrap_or_default(),
            expression_amount: std::env::var("RP_EXPRESSION_AMOUNT")
                .ok()
                .and_then(|value| value.parse::<f32>().ok())
                .unwrap_or(1.0)
                .max(0.0),
            expression_from: None,
            camera: if std::env::var("RP_CAMERA").as_deref() == Ok("face") {
                CameraMode::Face
            } else {
                CameraMode::Full
            },
            facing: 0.0,
            body_yaw: BASE_YAW,
            prev_body_yaw: BASE_YAW,
            prev_bob: Vec3::ZERO,
            dragging: false,
            drag_target_vel: Vec2::ZERO,
            drag_tilt_smooth: Vec2::ZERO,
            drag_amount_smooth: 0.0,
            pet_impulse: 0.0,
            pet_phase: 0.0,
            last_render_at: None,
            blink_started: -1.0,
            blink_next_at: 2.2,
            blink_again_at: None,
            blink_seed: 0x9e37_79b9,
            blink_override: std::env::var("RP_BLINK")
                .ok()
                .and_then(|value| value.parse::<f32>().ok())
                .map(|value| value.clamp(0.0, 1.0)),
            ui: ui::UiState {
                language: Language::from_env(),
                ..Default::default()
            },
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
        self.ui_dirty = true;
    }

    pub fn set_idle_time(&mut self, seconds: f32) {
        self.idle_time = seconds.max(0.0);
    }

    /// Blink on a randomized 2.4–7 s schedule, with an occasional double
    /// blink. The curve closes fast, holds for a moment, then opens a little
    /// slower, which is what reads as a natural blink rather than a scale pop.
    fn blink_amount(&mut self, t: f32) -> f32 {
        if let Some(amount) = self.blink_override {
            return amount;
        }
        if t + 0.1 < self.blink_started {
            // The clock restarted (new renderer or paused surface).
            self.blink_started = -1.0;
            self.blink_next_at = t + 2.2;
            self.blink_again_at = None;
        }
        if t >= self.blink_next_at {
            self.blink_started = t;
            if self.blink_rand() < 0.18 {
                self.blink_again_at = Some(t + 0.34);
            } else {
                self.blink_again_at = None;
            }
            self.blink_next_at = t + 2.4 + 4.6 * self.blink_rand();
        }
        if let Some(again) = self.blink_again_at
            && t >= again
        {
            self.blink_started = t;
            self.blink_again_at = None;
        }
        blink_curve(t - self.blink_started)
    }

    fn blink_rand(&mut self) -> f32 {
        self.blink_seed = self
            .blink_seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        (self.blink_seed >> 8) as f32 / (1u32 << 24) as f32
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

    pub fn set_expression(&mut self, expression: Expression, amount: f32) {
        let amount = amount.max(0.0);
        if expression == self.expression && (amount - self.expression_amount).abs() < 1e-3 {
            return;
        }
        self.expression_from = Some((self.expression, self.expression_amount, self.idle_time));
        self.expression = expression;
        self.expression_amount = amount;
    }

    /// Convert the current expression crossfade into decal atlas weights. A
    /// neutral expression contributes no decal, so it does not dilute a
    /// transition into a real expression.
    fn decal_mix(expressions: &[(Expression, f32)]) -> [f32; 4] {
        let (a, a_amount) = expressions
            .first()
            .copied()
            .unwrap_or((Expression::Neutral, 0.0));
        let (b, b_amount) = expressions
            .get(1)
            .copied()
            .unwrap_or((Expression::Neutral, 0.0));
        let a_weight = a_amount.max(0.0) * a.decal_strength();
        let b_weight = b_amount.max(0.0) * b.decal_strength();
        let total = a_weight + b_weight;
        if total <= 1e-4 {
            return [0.0, 0.0, 0.0, 0.0];
        }
        let (layer_a, layer_b, blend) = if a_weight <= 1e-4 {
            (b.decal_layer(), b.decal_layer(), 0.0)
        } else if b_weight <= 1e-4 {
            (a.decal_layer(), a.decal_layer(), 0.0)
        } else {
            (a.decal_layer(), b.decal_layer(), b_weight / total)
        };
        [layer_a, layer_b, blend, total.clamp(0.0, 1.0)]
    }

    /// Blend continuous morph target weights, cheek blush, eye sparkle, and
    /// gentle head accent across active expressions.
    fn expression_visuals(expressions: &[(Expression, f32)]) -> ExpressionVisuals {
        let mut out = ExpressionVisuals::default();
        for &(expr, amount) in expressions {
            let w = amount.clamp(0.0, 1.2);
            if w <= 1e-4 {
                continue;
            }
            let v = expr.visuals();
            for i in 0..8 {
                out.morphs[i] += v.morphs[i] * w;
            }
            out.eye_sparkle += v.eye_sparkle * w;
            out.cheek_blush += v.cheek_blush * w;
            out.face_gloom += v.face_gloom * w;
            for i in 0..3 {
                out.head_accent[i] += v.head_accent[i] * w;
            }
        }
        for m in &mut out.morphs {
            *m = m.clamp(0.0, 1.0);
        }
        out.eye_sparkle = out.eye_sparkle.clamp(0.0, 1.0);
        out.cheek_blush = out.cheek_blush.clamp(0.0, 1.0);
        out.face_gloom = out.face_gloom.clamp(0.0, 1.0);
        out
    }

    /// Overlay a small open-mouth decal while speaking. Surprise, Angry, and
    /// Excited already have open mouths, so leave those expressions alone.
    fn speech_decal(&self, mut decal: [f32; 4], t: f32) -> [f32; 4] {
        if self.speech_amount <= 0.01
            || matches!(
                self.expression,
                Expression::Surprise | Expression::Angry | Expression::Excited
            )
        {
            return decal;
        }
        let open = speech_open(t) * self.speech_amount;
        if decal[3] <= 1e-4 {
            // No expression mouth: fade the open-mouth tile in on its own.
            [2.0, 2.0, 0.0, open]
        } else {
            // Mix from the expression's mouth toward the open mouth.
            decal[1] = 2.0;
            decal[2] = open;
            decal
        }
    }

    fn expression_mix(&self) -> ([(Expression, f32); 2], usize) {
        let mut mix = [(Expression::Neutral, 0.0), (Expression::Neutral, 0.0)];
        let Some((from, from_amount, started)) = self.expression_from else {
            mix[0] = (self.expression, self.expression_amount);
            return (mix, 1);
        };
        let elapsed = (self.idle_time - started).max(0.0);
        let raw = (elapsed / 0.28).clamp(0.0, 1.0);
        let blend = raw * raw * (3.0 - 2.0 * raw);
        if blend >= 1.0 || from == self.expression {
            mix[0] = (self.expression, self.expression_amount);
            return (mix, 1);
        }
        mix[0] = (from, from_amount * (1.0 - blend));
        mix[1] = (self.expression, self.expression_amount * blend);
        (mix, 2)
    }

    pub fn set_language(&mut self, language: Language) {
        if self.ui.language != language {
            self.ui.language = language;
            self.ui_dirty = true;
        }
    }

    pub fn set_speech(&mut self, text: Option<String>, alpha: f32) {
        let clamped = if text.is_some() {
            alpha.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let changed = self.ui.speech.as_ref().map(|s| (&s.text, s.alpha))
            != text.as_ref().map(|t| (t, alpha));
        self.speech_amount = clamped;
        if changed {
            self.ui.speech = text.map(|text| ui::SpeechState { text, alpha });
            self.ui_dirty = true;
        }
    }

    pub fn set_menu(&mut self, anchor: Option<Vec2>, hover: Option<ui::MenuItem>) {
        let changed =
            self.ui.menu.as_ref().map(|m| (m.anchor, m.hover)) != anchor.map(|a| (a, hover));
        if changed {
            self.ui.menu = anchor.map(|anchor| ui::MenuState { anchor, hover });
            self.ui_dirty = true;
        }
    }

    pub fn set_settings(&mut self, open: bool, hover: Option<ui::SettingsItem>) {
        let next = open.then_some(hover);
        let prev = self.ui.settings.as_ref().map(|s| s.hover);
        if prev != next {
            self.ui.settings = open.then_some(ui::SettingsState { hover });
            self.ui_dirty = true;
        }
    }

    pub fn set_chat(&mut self, text: Option<String>, caret: bool) {
        let changed =
            self.ui.chat.as_ref().map(|c| (&c.text, c.caret)) != text.as_ref().map(|t| (t, caret));
        if changed {
            self.ui.chat = text.map(|text| ui::ChatState { text, caret });
            self.ui_dirty = true;
        }
    }

    pub fn set_ui_status(
        &mut self,
        autonomy: bool,
        perch: bool,
        vision: bool,
        vision_available: bool,
        autostart: bool,
        llm_online: bool,
    ) {
        if self.ui.autonomy != autonomy
            || self.ui.perch != perch
            || self.ui.vision != vision
            || self.ui.vision_available != vision_available
            || self.ui.autostart != autostart
            || self.ui.llm_online != llm_online
        {
            self.ui.autonomy = autonomy;
            self.ui.perch = perch;
            self.ui.vision = vision;
            self.ui.vision_available = vision_available;
            self.ui.autostart = autostart;
            self.ui.llm_online = llm_online;
            self.ui_dirty = true;
        }
    }

    /// -1 faces left, 1 faces right, 0 is neutral. Used only for a subtle lean
    /// and gaze bias while the character walks across the desktop.
    pub fn set_facing(&mut self, direction: i32) {
        self.facing = direction.signum() as f32;
    }

    /// Scale the character down while it perches on a window edge. The model is
    /// scaled around its feet so it stays anchored to the bottom of the overlay.
    pub fn set_perch(&mut self, active: bool, scale: f32) {
        self.perch_scale = if active { scale.clamp(0.2, 1.0) } else { 1.0 };
    }

    /// Feed overlay drag motion so the character leans, dangles legs, and swings
    /// hair/skirt naturally with inertia while being carried.
    pub fn set_drag_state(&mut self, dragging: bool, screen_delta: Vec2) {
        self.dragging = dragging;
        if dragging {
            // Normalize pixel delta per event into a bounded impulse target.
            self.drag_target_vel = (self.drag_target_vel + screen_delta * 0.032)
                .clamp(Vec2::splat(-1.5), Vec2::splat(1.5));
        } else {
            self.drag_target_vel = Vec2::ZERO;
        }
    }

    /// Trigger a soft spring head-nod and hair bounce when the user pets her.
    pub fn trigger_pet(&mut self) {
        self.pet_impulse = 1.0;
        self.pet_phase = 0.0;
    }

    /// Whether an active animation transition, drag physics, pet bounce, or
    /// gesture is running (used by the adaptive FPS scheduler).
    pub fn is_motion_active(&self) -> bool {
        self.action != 0
            || self.transition_from.is_some()
            || self.expression_from.is_some()
            || self.dragging
            || self.drag_amount_smooth > 0.02
            || self.pet_impulse > 0.02
            || self.speech_amount > 0.01
            || (self.body_yaw - self.prev_body_yaw).abs() > 0.002
    }

    /// Reset spring inertia and render delta clock after resuming from a hidden/paused state.
    pub fn on_resumed_visibility(&mut self) {
        self.last_render_at = None;
        self.spring.reset();
    }

    /// Upload UI geometry into persistent GPU vertex buffers only when the UI
    /// state has changed, avoiding per-frame GPU buffer allocations.
    fn sync_ui_buffers(&mut self) {
        if !self.ui_dirty {
            return;
        }
        self.ui_dirty = false;
        let mesh = ui::build(&self.ui, self.config.width, self.config.height);

        self.ui_color_count = mesh.color.len() as u32;
        if !mesh.color.is_empty() {
            let bytes = bytemuck::cast_slice(&mesh.color);
            if bytes.len() > self.ui_color_capacity {
                let cap = bytes.len().next_power_of_two().max(4096);
                let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("ui-color-vertices"),
                    size: cap as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.ui_color_buffer = Some(buffer);
                self.ui_color_capacity = cap;
            }
            if let Some(buffer) = &self.ui_color_buffer {
                self.queue.write_buffer(buffer, 0, bytes);
            }
        }

        self.ui_text_count = mesh.text.len() as u32;
        if !mesh.text.is_empty() {
            let bytes = bytemuck::cast_slice(&mesh.text);
            if bytes.len() > self.ui_text_capacity {
                let cap = bytes.len().next_power_of_two().max(4096);
                let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("ui-text-vertices"),
                    size: cap as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.ui_text_buffer = Some(buffer);
                self.ui_text_capacity = cap;
            }
            if let Some(buffer) = &self.ui_text_buffer {
                self.queue.write_buffer(buffer, 0, bytes);
            }
        }
    }

    fn draw_ui(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.ui_color_count > 0
            && let Some(buffer) = &self.ui_color_buffer
        {
            pass.set_pipeline(&self.ui_pipeline);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..self.ui_color_count, 0..1);
        }
        if self.ui_text_count > 0
            && let Some(buffer) = &self.ui_text_buffer
        {
            pass.set_pipeline(&self.ui_text_pipeline);
            pass.set_bind_group(0, &self.ui_text_bind_group, &[]);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..self.ui_text_count, 0..1);
        }
    }

    fn action_state(id: u32, started: f32, t: f32) -> animation::ActionState {
        match id {
            1 => animation::ActionState::selected(animation::Action::Wave, t - started),
            2 => animation::ActionState::selected(animation::Action::Dance, t - started),
            3 => animation::ActionState::selected(animation::Action::LookAround, t - started),
            4 => animation::ActionState::selected(animation::Action::Walk, t - started),
            5 => animation::ActionState::selected(animation::Action::Talk, t - started),
            6 => animation::ActionState::selected(animation::Action::Cheer, t - started),
            7 => animation::ActionState::selected(animation::Action::Stretch, t - started),
            8 => animation::ActionState::selected(animation::Action::Shy, t - started),
            _ => animation::ActionState::idle(t),
        }
    }

    fn current_view_proj(&self) -> Mat4 {
        let aspect = self.config.width as f32 / self.config.height as f32;
        // A real perspective projection is essential for a 3D desktop pet:
        // with a purely orthographic front view, forward/back leg swings have
        // zero screen-space motion and a walk looks like it is only bobbing.
        let (fov, eye, target) = match self.camera {
            CameraMode::Full => (24.0f32, Vec3::new(0.0, 0.08, 5.4), Vec3::new(0.0, 0.0, 0.0)),
            // Diagnostic close-up used while tuning the facial rig.
            CameraMode::Face => (
                19.0,
                Vec3::new(0.46, 0.64, 1.46),
                Vec3::new(-0.057, 0.638, 0.157),
            ),
        };
        let proj =
            glam::camera::rh::proj::directx::perspective(fov.to_radians(), aspect, 0.1, 100.0);
        let view = glam::camera::rh::view::look_at_mat4(eye, target, Vec3::Y);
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
        let dt = self
            .last_render_at
            .map(|last| (t - last).clamp(0.0, 0.2))
            .unwrap_or(0.0);
        self.last_render_at = Some(t);
        let target_yaw = if self.facing > 0.5 {
            WALK_YAW_RIGHT
        } else if self.facing < -0.5 {
            WALK_YAW_LEFT
        } else {
            BASE_YAW
        };
        // Turn at roughly 9 rad/s effective response; at 30 FPS the profile is
        // reached in about a quarter of a second.
        self.body_yaw += (target_yaw - self.body_yaw) * (1.0 - (-dt * 9.0).exp());
        let gaze_target = self.pointer.unwrap_or(Vec2::ZERO);
        let gaze_follow = 1.0 - (-dt * 5.5).exp();
        self.pointer_smooth = self.pointer_smooth.lerp(gaze_target, gaze_follow);
        // Eyes lead the head: faster exponential response plus tiny idle micro-saccades.
        let eye_follow = 1.0 - (-dt * 14.0).exp();
        self.eye_gaze_smooth = self.eye_gaze_smooth.lerp(gaze_target, eye_follow);
        let saccade = Vec2::new(
            (t * 0.73).sin() * 0.06 + (t * 2.13 + 0.8).sin() * 0.03,
            (t * 0.51 + 1.2).sin() * 0.04,
        );
        let eye_gaze = (self.eye_gaze_smooth + saccade).clamp(Vec2::splat(-1.0), Vec2::splat(1.0));
        let gaze = (self.pointer_smooth + Vec2::new(self.facing * 0.55, 0.0))
            .clamp(Vec2::splat(-1.0), Vec2::splat(1.0));
        let (expression_mix, expression_count) = self.expression_mix();
        let expressions = &expression_mix[..expression_count];
        let visuals = Self::expression_visuals(expressions);
        let decal = self.speech_decal(Self::decal_mix(expressions), t);

        // Smooth drag physics and pet bounce with frame-rate-independent damping.
        let drag_target = if self.dragging { 1.0 } else { 0.0 };
        self.drag_amount_smooth +=
            (drag_target - self.drag_amount_smooth) * (1.0 - (-dt * 11.0).exp());
        self.drag_tilt_smooth = self
            .drag_tilt_smooth
            .lerp(self.drag_target_vel, 1.0 - (-dt * 10.0).exp());
        self.drag_target_vel *= (-dt * 14.0).exp();

        let pet_bounce = if self.pet_impulse > 0.002 {
            self.pet_phase += dt * 11.5;
            self.pet_impulse *= (-dt * 4.2).exp();
            self.pet_phase.sin() * self.pet_impulse
        } else {
            self.pet_impulse = 0.0;
            0.0
        };
        let interaction = InteractionMotion {
            drag_tilt: self.drag_tilt_smooth,
            drag_amount: self.drag_amount_smooth,
            pet_bounce,
        };

        // 1. Sample the active mocap/anime action's local TRS pose into scratch storage.
        let mut bob = self.model_animation.sample_action_pose_into(
            t,
            action,
            self.retarget.as_ref(),
            &mut self.pose_scratch,
        );

        // 2. Crossfade cleanly in TRS space (Vec3::lerp + shortest-arc Quat::slerp).
        let mut transition_done = false;
        if let Some((old_id, old_started)) = self.transition_from {
            let elapsed = (self.idle_time - self.transition_start).max(0.0);
            let raw = (elapsed / 0.36).clamp(0.0, 1.0);
            let blend = raw * raw * (3.0 - 2.0 * raw);
            if raw >= 1.0 {
                transition_done = true;
            } else {
                let old_action = Self::action_state(old_id, old_started, self.idle_time);
                let old_bob = self.model_animation.sample_action_pose_into(
                    t,
                    old_action,
                    self.retarget.as_ref(),
                    &mut self.old_pose_scratch,
                );
                LoadedModel::blend_nodes(&self.old_pose_scratch, &mut self.pose_scratch, blend);
                bob = old_bob.lerp(bob, blend);
            }
        }
        if transition_done {
            self.transition_from = None;
        }

        // 3. Single critically-damped spring head controller combining gaze,
        //    curious look-around sweep, expression accent, and pet nod.
        let gaze_scale = match action.action {
            animation::Action::LookAround => 0.20,
            animation::Action::Walk => 0.45,
            animation::Action::Dance => 0.45,
            animation::Action::Stretch => 0.35,
            _ => 0.85,
        };
        let look_sweep = if matches!(action.action, animation::Action::LookAround) {
            (action.phase * 1.45).sin() * 0.28
        } else {
            0.0
        };
        let gaze_strength = gaze.length().min(1.0) * gaze_scale;
        let gaze_dir = gaze.normalize_or_zero();
        let target_head = Vec3::new(
            (gaze_dir.y * gaze_strength * 0.14 + visuals.head_accent[0] + pet_bounce * 0.05)
                .clamp(-0.14, 0.20),
            (-gaze_dir.x * gaze_strength * 0.34 + visuals.head_accent[1] + look_sweep)
                .clamp(-0.42, 0.42),
            (gaze_dir.x * gaze_strength * 0.04 + visuals.head_accent[2] + pet_bounce * 0.04)
                .clamp(-0.16, 0.16),
        );
        let spring_dt = dt.clamp(0.0, 0.05);
        if spring_dt > 1e-5 {
            // Second-order critically damped spring (natural smooth acceleration & settle)
            let stiffness = 58.0;
            let damping = 15.2;
            let accel = (target_head - self.head_angles) * stiffness - self.head_vel * damping;
            self.head_vel += accel * spring_dt;
            self.head_angles += self.head_vel * spring_dt;
        } else {
            self.head_angles = target_head;
            self.head_vel = Vec3::ZERO;
        }

        self.model_animation.apply_overlays(
            &mut self.pose_scratch,
            t,
            self.head_angles,
            interaction,
            expressions,
        );

        // 4. Step real-time spring physics for hair, skirt, and ribbon chains.
        let cloth_energy = match action.action {
            animation::Action::Idle => 1.0,
            animation::Action::Walk => 1.75,
            animation::Action::Wave => 1.45,
            animation::Action::Dance => 2.20,
            animation::Action::LookAround => 1.25,
            animation::Action::Talk => 1.15,
            animation::Action::Cheer => 2.40,
            animation::Action::Stretch => 1.15,
            animation::Action::Shy => 0.90,
        };
        let yaw_vel = if dt > 1e-4 {
            ((self.body_yaw - self.prev_body_yaw) / dt).clamp(-10.0, 10.0)
        } else {
            0.0
        };
        let bob_vel = if dt > 1e-4 {
            ((bob - self.prev_bob) / dt).clamp(Vec3::splat(-4.0), Vec3::splat(4.0))
        } else {
            Vec3::ZERO
        };
        self.prev_body_yaw = self.body_yaw;
        self.prev_bob = bob;

        // Combine yaw swing, body bob, mouse drag inertia, and pet jiggle into
        // a model-space acceleration vector for the spring bones.
        let external_accel = Vec3::new(
            -self.drag_tilt_smooth.x * 7.5 - yaw_vel * 0.85 - bob_vel.x * 5.0,
            self.drag_tilt_smooth.y * 5.5 - bob_vel.y * 6.5 - pet_bounce.abs() * 1.8,
            -yaw_vel.abs() * 0.45,
        );
        self.spring
            .step(&mut self.pose_scratch, dt, t, cloth_energy, external_accel);

        // 5. Compute final skinning palette once (zero heap allocations).
        let mesh_world = self.model_animation.skin_from_nodes_into(
            &self.pose_scratch,
            &mut self.world_scratch,
            &mut self.palette_scratch,
        );
        let active_joints = self.palette_scratch.len().min(self.skin_matrices.len());
        for (dst, src) in self
            .skin_matrices
            .iter_mut()
            .zip(self.palette_scratch.iter())
        {
            dst.0 = src.to_cols_array_2d();
        }
        if active_joints > 0 {
            self.queue.write_buffer(
                &self.skin_buffer,
                0,
                bytemuck::cast_slice(&self.skin_matrices[..active_joints]),
            );
        }
        let idle = Mat4::IDENTITY;

        let view_proj = self.current_view_proj();
        let camera_eye = match self.camera {
            CameraMode::Full => [0.0, 0.08, 5.4, 1.0],
            CameraMode::Face => [0.46, 0.64, 1.46, 1.0],
        };
        // Approximate world-space forward direction of the character's head so
        // stylized anime face shading stays luminous regardless of body yaw.
        let head_yaw = self.body_yaw - gaze.x * 0.42;
        let head_forward = Vec3::new(head_yaw.sin(), -gaze.y * 0.14, head_yaw.cos()).normalize();
        let blink = self.blink_amount(t);
        // Combine blink smoothly with 3D eyelid morph targets without double-closing
        // an eye that is already smiling shut (^_^ / wink).
        let blink_l = visuals.morphs[0]
            .max(blink * (1.0 - visuals.morphs[2]))
            .clamp(0.0, 1.0);
        let blink_r = visuals.morphs[1]
            .max(blink * (1.0 - visuals.morphs[3]))
            .clamp(0.0, 1.0);
        let globals = GlobalsUniform {
            view_proj: view_proj.to_cols_array_2d(),
            light_dir: [-0.32, 0.52, 0.79, 0.0],
            eye: camera_eye,
            params: [0.35, self.opacity, blink, 1.0],
            gaze_params: [
                eye_gaze.x,
                eye_gaze.y,
                self.perch_scale.sqrt().clamp(0.65, 1.0),
                t,
            ],
            head_forward: [head_forward.x, head_forward.y, head_forward.z, 0.0],
            morph_weights_0: [blink_l, blink_r, visuals.morphs[2], visuals.morphs[3]],
            morph_weights_1: [
                visuals.morphs[4],
                visuals.morphs[5],
                visuals.morphs[6],
                visuals.morphs[7],
            ],
            face_fx: [
                visuals.cheek_blush,
                visuals.face_gloom,
                0.0,
                visuals.eye_sparkle,
            ],
        };
        self.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));

        // Soft contact shadow directly under the character's soles (y = -0.89).
        let shadow_lift = (1.0 - (bob.y.max(0.0) * 6.0)).clamp(0.45, 1.0);
        let shadow = ShadowUniform {
            view_proj: view_proj.to_cols_array_2d(),
            center_rx: [
                bob.x * self.perch_scale,
                -0.888,
                0.0,
                0.34 * self.perch_scale * (0.92 + 0.08 * shadow_lift),
            ],
            params: [
                0.24 * self.perch_scale * (0.92 + 0.08 * shadow_lift),
                0.42 * shadow_lift * self.opacity,
                1.0,
                0.0,
            ],
        };
        self.queue
            .write_buffer(&self.shadow_buffer, 0, bytemuck::bytes_of(&shadow));

        self.sync_ui_buffers();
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
                * Mat4::from_rotation_z(-self.facing * 0.035)
                * Mat4::from_rotation_y(self.body_yaw)
                * idle
                * mesh_world;
            let uniform = ModelUniform {
                model: model.to_cols_array_2d(),
                base_color: prim.base_color_factor,
                material: prim.material,
                emissive: prim.emissive,
                params: [
                    prim.params[0],
                    prim.params[1],
                    prim.material_kind.as_f32(),
                    if prim.is_eye { 1.0 } else { 0.0 },
                ],
                expression: if prim.is_face { decal } else { [0.0; 4] },
                decal_rect: if prim.is_face {
                    FACE_DECAL_RECT
                } else {
                    [0.0; 4]
                },
                eye: [prim.eye_center[0], prim.eye_center[1], 0.0, 0.0],
                morph_info: [
                    prim.vertex_count as f32,
                    prim.morph_target_count as f32,
                    0.0,
                    0.0,
                ],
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

            if self.camera == CameraMode::Full {
                pass.set_pipeline(&self.shadow_pipeline);
                pass.set_bind_group(0, &self.shadow_bind_group, &[]);
                pass.draw(0..6, 0..1);
            }

            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            if self.outline_enabled {
                pass.set_pipeline(&self.outline_pipeline);
                for prim in &self.primitives {
                    if !prim.material_kind.casts_outline() {
                        continue;
                    }
                    pass.set_bind_group(1, &prim.bind_group, &[]);
                    pass.set_vertex_buffer(0, prim.vertex_buffer.slice(..));
                    pass.set_index_buffer(prim.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..prim.index_count, 0, 0..1);
                }
            }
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
            self.draw_ui(&mut pass);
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
    if let Some(assets) = model_path.parent().and_then(|parent| parent.parent()) {
        let candidate = assets.join("animations");
        if candidate.is_dir() {
            return candidate;
        }
    }
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/animations")
}

fn scene_ssaa_factor(width: u32, height: u32) -> u32 {
    let preferred = std::env::var("RP_SSAA")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .map(|v| v.clamp(1, 2))
        .unwrap_or(PREFERRED_SSAA_FACTOR);
    let scaled_width = width as u64 * preferred as u64;
    let scaled_height = height as u64 * preferred as u64;
    if scaled_width * scaled_height <= MAX_SCENE_PIXELS {
        preferred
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

/// Fast 2x2 box-filter downsample for RGBA8 mipmap generation.
/// Much faster than `image::imageops::resize` and avoids cloning mip level 0.
fn downsample_rgba_2x2(src: &[u8], src_w: u32, src_h: u32) -> (Vec<u8>, u32, u32) {
    let dst_w = (src_w / 2).max(1);
    let dst_h = (src_h / 2).max(1);
    let mut dst = vec![0u8; (dst_w * dst_h * 4) as usize];
    let sw = src_w as usize;
    let sh = src_h as usize;
    for y in 0..dst_h as usize {
        let sy0 = (y * 2).min(sh - 1);
        let sy1 = (sy0 + 1).min(sh - 1);
        let row0 = sy0 * sw * 4;
        let row1 = sy1 * sw * 4;
        let dst_row = y * dst_w as usize * 4;
        for x in 0..dst_w as usize {
            let sx0 = (x * 2).min(sw - 1);
            let sx1 = (sx0 + 1).min(sw - 1);
            let i00 = row0 + sx0 * 4;
            let i10 = row0 + sx1 * 4;
            let i01 = row1 + sx0 * 4;
            let i11 = row1 + sx1 * 4;
            let out = dst_row + x * 4;
            for c in 0..4 {
                let sum = src[i00 + c] as u32
                    + src[i10 + c] as u32
                    + src[i01 + c] as u32
                    + src[i11 + c] as u32;
                dst[out + c] = ((sum + 2) >> 2) as u8;
            }
        }
    }
    (dst, dst_w, dst_h)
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

    let expected_len = (width as usize) * (height as usize) * 4;
    let fallback;
    let mip0: &[u8] = if data.rgba.len() == expected_len {
        &data.rgba
    } else {
        fallback = vec![255u8; expected_len];
        &fallback
    };

    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        mip0,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * width),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );

    if mip_level_count > 1 {
        let (mut buf, mut level_w, mut level_h) = downsample_rgba_2x2(mip0, width, height);
        for mip in 1..mip_level_count {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: mip,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &buf,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * level_w),
                    rows_per_image: Some(level_h),
                },
                wgpu::Extent3d {
                    width: level_w,
                    height: level_h,
                    depth_or_array_layers: 1,
                },
            );
            if mip + 1 < mip_level_count {
                let (next_buf, next_w, next_h) = downsample_rgba_2x2(&buf, level_w, level_h);
                buf = next_buf;
                level_w = next_w;
                level_h = next_h;
            }
        }
    }
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// Upload the expression decal atlas without mipmaps. Mipmaps would blend
/// adjacent expression tiles at the atlas seam.
fn upload_decal_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    data: &TextureData,
) -> wgpu::TextureView {
    let width = data.width.max(1);
    let height = data.height.max(1);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("face-decal-atlas"),
        size: wgpu::Extent3d {
            width,
            height,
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
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &data.rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * width),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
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

fn eye_center(vertices: &[Vertex]) -> Option<[f32; 2]> {
    // Both eyes live in one primitive. Use the half that actually contains
    // geometry (the exact side does not matter because the centre line is
    // mirrored) and take the middle of its bounds. The shader mirrors this x
    // for the other eye. Return None for a centred/single-eye primitive so we
    // never collapse the whole mesh to the model origin.
    let positive = vertices
        .iter()
        .filter(|vertex| vertex.position[0] >= 0.0)
        .map(|vertex| Vec2::new(vertex.position[0], vertex.position[1]));
    let negative = vertices
        .iter()
        .filter(|vertex| vertex.position[0] < 0.0)
        .map(|vertex| Vec2::new(-vertex.position[0], vertex.position[1]));
    let mut min = Vec2::splat(f32::MAX);
    let mut max = Vec2::splat(f32::MIN);
    let mut any = false;
    for point in positive.chain(negative) {
        min = min.min(point);
        max = max.max(point);
        any = true;
    }
    if !any {
        return None;
    }
    let centre = (min + max) * 0.5;
    if centre.x < 1e-4 {
        return None;
    }
    Some(centre.to_array())
}

fn build_primitives(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    model: &LoadedModel,
    model_layout: &wgpu::BindGroupLayout,
    skin_buffer: &wgpu::Buffer,
    decal_view: &wgpu::TextureView,
) -> anyhow::Result<Vec<GpuPrimitive>> {
    // Share a single 1x1 white & flat-normal fallback and a dummy morph buffer
    // across primitives that do not have morph targets.
    let shared_white = white_texture(device, queue);
    let shared_flat_normal = flat_normal_texture(device, queue);
    let dummy_morph_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("dummy-morph-deltas"),
        contents: bytemuck::cast_slice(&[[0.0f32; 4]]),
        usage: wgpu::BufferUsages::STORAGE,
    });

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

        let base_color_owned = prim
            .base_color_texture
            .as_ref()
            .map(|data| upload_texture(device, queue, data, true));
        let normal_owned = prim
            .normal_texture
            .as_ref()
            .map(|data| upload_texture(device, queue, data, false));
        let mr_owned = prim
            .metallic_roughness_texture
            .as_ref()
            .map(|data| upload_texture(device, queue, data, false));
        let occlusion_owned = prim
            .occlusion_texture
            .as_ref()
            .map(|data| upload_texture(device, queue, data, false));
        let emissive_owned = prim
            .emissive_texture
            .as_ref()
            .map(|data| upload_texture(device, queue, data, true));

        let base_color_view = base_color_owned.as_ref().unwrap_or(&shared_white);
        let normal_view = normal_owned.as_ref().unwrap_or(&shared_flat_normal);
        let metallic_roughness_view = mr_owned.as_ref().unwrap_or(&shared_white);
        let occlusion_view = occlusion_owned.as_ref().unwrap_or(&shared_white);
        let emissive_view = emissive_owned.as_ref().unwrap_or(&shared_white);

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
        let material_kind =
            MaterialKind::classify(&prim.material_name, prim.alpha_mode, prim.metallic_factor);
        let is_face = material_kind == MaterialKind::Face;
        let eye_center = if material_kind == MaterialKind::Eye {
            eye_center(&prim.vertices)
        } else {
            None
        };
        let is_eye = eye_center.is_some();
        let eye_center = eye_center.unwrap_or([0.0; 2]);
        let params = [
            prim.normal_scale,
            prim.occlusion_strength,
            material_kind.as_f32(),
            if is_eye { 1.0 } else { 0.0 },
        ];
        let expression = [1.0, 1.0, 0.0, 0.0];
        let decal_rect = if is_face { FACE_DECAL_RECT } else { [0.0; 4] };
        let vertex_count = prim.vertices.len() as u32;
        let morph_target_count = prim.morph_target_count;
        let owned_morph_buffer = if !prim.morph_deltas.is_empty() && morph_target_count > 0 {
            Some(
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("primitive-morph-deltas"),
                    contents: bytemuck::cast_slice(&prim.morph_deltas),
                    usage: wgpu::BufferUsages::STORAGE,
                }),
            )
        } else {
            None
        };
        let morph_buffer = owned_morph_buffer.as_ref().unwrap_or(&dummy_morph_buffer);

        let uniform = ModelUniform {
            model: (model.fit_matrix() * prim.transform).to_cols_array_2d(),
            base_color: prim.base_color_factor,
            material,
            emissive,
            params,
            expression,
            decal_rect,
            eye: [eye_center[0], eye_center[1], 0.0, 0.0],
            morph_info: [vertex_count as f32, morph_target_count as f32, 0.0, 0.0],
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
                    resource: wgpu::BindingResource::TextureView(base_color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: skin_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(normal_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(metallic_roughness_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(occlusion_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(emissive_view),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(decal_view),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: morph_buffer.as_entire_binding(),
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
            material_kind,
            is_face,
            is_eye,
            eye_center,
            vertex_count,
            morph_target_count,
        });
    }
    result.sort_by_key(|primitive| primitive.alpha_mode == AlphaMode::Blend);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blink_curve_closes_and_opens_smoothly() {
        assert_eq!(blink_curve(-0.1), 0.0);
        assert!(blink_curve(0.04) > 0.0 && blink_curve(0.04) < 1.0);
        assert_eq!(blink_curve(0.1), 1.0);
        assert!((blink_curve(0.215) - 0.5).abs() < 1e-6);
        assert_eq!(blink_curve(0.4), 0.0);
        assert!(blink_curve(0.05) < blink_curve(0.075));
        assert!(blink_curve(0.18) > blink_curve(0.25));
    }

    #[test]
    fn speech_mouth_stays_within_its_gate() {
        for i in 0..1000 {
            let open = speech_open(i as f32 * 0.013);
            assert!((0.0..=0.78).contains(&open), "open={open}");
        }
    }

    #[test]
    fn material_kind_classifies_aemeath_materials() {
        assert_eq!(
            MaterialKind::classify("MI_R2T1AimisiMd10011Bangs", AlphaMode::Opaque, 0.0),
            MaterialKind::Hair
        );
        assert_eq!(
            MaterialKind::classify("MI_R2T1AimisiMd10011Hair", AlphaMode::Opaque, 0.0),
            MaterialKind::Hair
        );
        assert_eq!(
            MaterialKind::classify("MI_R2T1AimisiMd10011Face", AlphaMode::Opaque, 0.0),
            MaterialKind::Face
        );
        assert_eq!(
            MaterialKind::classify("MI_R2T1AimisiMd10011Eye", AlphaMode::Opaque, 0.0),
            MaterialKind::Eye
        );
        assert_eq!(
            MaterialKind::classify("MI_R2T1AimisiMd10011Item", AlphaMode::Opaque, 0.25),
            MaterialKind::Metal
        );
        assert_eq!(
            MaterialKind::classify("MI_R2T1AimisiMd10011Fx01", AlphaMode::Blend, 0.0),
            MaterialKind::Fx
        );
        assert_eq!(
            MaterialKind::classify("MI_R2T1AimisiMd10011Up01", AlphaMode::Opaque, 0.06),
            MaterialKind::Cloth
        );
        assert!(!MaterialKind::Eye.casts_outline());
        assert!(!MaterialKind::Fx.casts_outline());
        assert!(MaterialKind::Hair.casts_outline());
    }
}
