struct Globals {
    view_proj: mat4x4<f32>,
    /// Direction from the character toward the key light (normalized).
    light_dir: vec4<f32>,
    eye: vec4<f32>,
    // x = ambient multiplier, y = overlay opacity, z = blink closure, w = outline strength.
    params: vec4<f32>,
    // xy = smoothed eye gaze (-1..1), z = outline thickness scale, w = elapsed time.
    gaze_params: vec4<f32>,
    // xyz = character forward direction in world space (used to keep anime face lighting clean).
    head_forward: vec4<f32>,
    // Morph target weights 0..3: blink_L, blink_R, happy_L, happy_R.
    morph_weights_0: vec4<f32>,
    // Morph target weights 4..7: wide_eyes, angry_eyes, sad_eyes, unused.
    morph_weights_1: vec4<f32>,
    // x = cheek blush (0..1), y = upper-face gloom (0..1), z = unused, w = eye sparkle (0..1).
    face_fx: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var tex_sampler: sampler;

struct ModelData {
    model: mat4x4<f32>,
    base_color: vec4<f32>,
    /// metallic, roughness, alpha cutoff, alpha mode (0 opaque, 1 mask, 2 blend).
    material: vec4<f32>,
    /// emissive rgb, texture flag bits (normal, mr, occlusion, emissive).
    emissive: vec4<f32>,
    /// x = normal scale, y = occlusion strength, z = material kind (0 cloth, 1 face, 2 hair, 3 eye, 4 metal, 5 fx), w = eye flag.
    params: vec4<f32>,
    /// Expression decal: layer a, layer b, blend, strength.
    expression: vec4<f32>,
    /// Expression decal rectangle in face UV space: u0, v0, u1, v1.
    decal_rect: vec4<f32>,
    /// Eye centre in model space: x = distance from the centre line, y = height.
    /// Only meaningful when params.w is 1 (the eye primitive).
    eye: vec4<f32>,
    /// Morph target metadata: x = vertex_count, y = morph_target_count (0..8).
    morph_info: vec4<f32>,
};

@group(1) @binding(0) var<uniform> model_data: ModelData;
@group(1) @binding(1) var base_tex: texture_2d<f32>;
@group(1) @binding(2) var<storage, read> joint_matrices: array<mat4x4<f32>>;
@group(1) @binding(3) var normal_tex: texture_2d<f32>;
@group(1) @binding(4) var mr_tex: texture_2d<f32>;
@group(1) @binding(5) var occlusion_tex: texture_2d<f32>;
@group(1) @binding(6) var emissive_tex: texture_2d<f32>;
@group(1) @binding(7) var decal_tex: texture_2d<f32>;
@group(1) @binding(8) var<storage, read> morph_deltas: array<vec4<f32>>;

const DECAL_LAYERS: f32 = 7.0;

const MAT_CLOTH: u32 = 0u;
const MAT_FACE: u32 = 1u;
const MAT_HAIR: u32 = 2u;
const MAT_EYE: u32 = 3u;
const MAT_METAL: u32 = 4u;
const MAT_FX: u32 = 5u;

fn sample_decal(layer: f32, local: vec2<f32>) -> vec4<f32> {
    // The decal atlas is a vertical stack of square tiles. Clamp the local
    // coordinate so bilinear filtering never pulls in a neighbouring tile.
    let v = (layer + clamp(local.y, 0.0, 1.0)) / DECAL_LAYERS;
    return textureSampleLevel(
        decal_tex,
        tex_sampler,
        vec2<f32>(clamp(local.x, 0.0, 1.0), v),
        0.0,
    );
}

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @location(5) joints1: vec4<u32>,
    @location(6) weights1: vec4<f32>,
    @location(7) tangent: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) world_pos: vec3<f32>,
    @location(3) world_tangent: vec4<f32>,
};

struct OutlineVsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

fn compute_skin_matrix(in: VsIn) -> mat4x4<f32> {
    if dot(in.weights, in.weights) + dot(in.weights1, in.weights1) <= 0.000001 {
        return mat4x4<f32>(
            vec4<f32>(1.0, 0.0, 0.0, 0.0),
            vec4<f32>(0.0, 1.0, 0.0, 0.0),
            vec4<f32>(0.0, 0.0, 1.0, 0.0),
            vec4<f32>(0.0, 0.0, 0.0, 1.0)
        );
    }
    return joint_matrices[in.joints.x] * in.weights.x
        + joint_matrices[in.joints.y] * in.weights.y
        + joint_matrices[in.joints.z] * in.weights.z
        + joint_matrices[in.joints.w] * in.weights.w
        + joint_matrices[in.joints1.x] * in.weights1.x
        + joint_matrices[in.joints1.y] * in.weights1.y
        + joint_matrices[in.joints1.z] * in.weights1.z
        + joint_matrices[in.joints1.w] * in.weights1.w;
}

/// Evaluate up to 8 GPU glTF morph targets (shape keys) for this vertex.
fn apply_morphs(position: vec3<f32>, vid: u32) -> vec3<f32> {
    let target_count = u32(model_data.morph_info.y + 0.5);
    if target_count == 0u {
        return position;
    }
    let vert_count = u32(model_data.morph_info.x + 0.5);
    let w0 = globals.morph_weights_0;
    let w1 = globals.morph_weights_1;
    var weights = array<f32, 8>(w0.x, w0.y, w0.z, w0.w, w1.x, w1.y, w1.z, w1.w);
    var p = position;
    let limit = min(target_count, 8u);
    for (var t: u32 = 0u; t < limit; t = t + 1u) {
        let w = weights[t];
        if abs(w) > 0.0005 {
            p += morph_deltas[t * vert_count + vid].xyz * w;
        }
    }
    return p;
}

/// Apply subtle eye-gaze iris shift in model space. When true 3D eyelid morph
/// targets are present, eyelids close naturally via `apply_morphs` instead of
/// squashing the eyeball. Fallback squash is kept only for custom models with no morphs.
fn eye_transform(position: vec3<f32>, vid: u32) -> vec3<f32> {
    var p = apply_morphs(position, vid);
    if model_data.params.w < 0.5 {
        return p;
    }
    let is_pos_x = position.x >= 0.0;
    let has_morphs = model_data.morph_info.y > 0.5;
    let side_closed = select(
        max(globals.morph_weights_0.y, globals.morph_weights_0.w),
        max(globals.morph_weights_0.x, globals.morph_weights_0.z),
        is_pos_x,
    );
    let closure = clamp(max(globals.params.z, side_closed), 0.0, 1.0);

    // Subtle iris tracking while the eye is open.
    let gaze_fade = 1.0 - closure;
    let gx = clamp(globals.gaze_params.x, -1.0, 1.0);
    let gy = clamp(globals.gaze_params.y, -1.0, 1.0);
    p.x += gx * 0.0020 * gaze_fade;
    p.y += -gy * 0.0012 * gaze_fade;
    p.z += (abs(gx) + abs(gy)) * 0.00025 * gaze_fade;

    if !has_morphs {
        // Legacy fallback blink for custom models without eyelid shape keys.
        let centre_x = select(-model_data.eye.x, model_data.eye.x, is_pos_x);
        let centre = vec2<f32>(centre_x, model_data.eye.y);
        let squash = mix(1.0, 0.02, clamp(globals.params.z, 0.0, 1.0));
        p.y = centre.y + (p.y - centre.y) * squash;
    }
    return p;
}

@vertex
fn vs_main(in: VsIn, @builtin(vertex_index) vid: u32) -> VsOut {
    var out: VsOut;
    let skin_matrix = compute_skin_matrix(in);
    let skinned_position = skin_matrix * vec4<f32>(eye_transform(in.position, vid), 1.0);
    let skinned_normal = (skin_matrix * vec4<f32>(in.normal, 0.0)).xyz;
    let skinned_tangent = (skin_matrix * vec4<f32>(in.tangent.xyz, 0.0)).xyz;
    let world = model_data.model * skinned_position;
    out.world_pos = world.xyz;
    out.world_normal = normalize((model_data.model * vec4<f32>(skinned_normal, 0.0)).xyz);
    out.world_tangent = vec4<f32>(
        normalize((model_data.model * vec4<f32>(skinned_tangent, 0.0)).xyz),
        in.tangent.w
    );
    out.clip = globals.view_proj * world;
    out.uv = in.uv;
    return out;
}

@vertex
fn vs_outline(in: VsIn, @builtin(vertex_index) vid: u32) -> OutlineVsOut {
    var out: OutlineVsOut;
    let skin_matrix = compute_skin_matrix(in);
    let skinned_position = skin_matrix * vec4<f32>(apply_morphs(in.position, vid), 1.0);
    let skinned_normal = (skin_matrix * vec4<f32>(in.normal, 0.0)).xyz;
    let world = model_data.model * skinned_position;
    let world_n = normalize((model_data.model * vec4<f32>(skinned_normal, 0.0)).xyz);

    let kind = u32(model_data.params.z + 0.5);
    var base_width = 0.00105;
    if kind == MAT_FACE {
        // Keep facial contour ultra-delicate so chin/jaw lines never look heavy.
        base_width = 0.00058;
    } else if kind == MAT_HAIR {
        base_width = 0.00125;
    } else if kind == MAT_METAL {
        base_width = 0.00095;
    }

    // Scale softly with camera distance so outlines stay crisp in Full, Perch, and Face views.
    let dist = length(globals.eye.xyz - world.xyz);
    let dist_scale = clamp(dist / 5.4, 0.32, 1.35);
    let width = base_width * dist_scale * globals.gaze_params.z;

    let extruded = vec4<f32>(world.xyz + world_n * width, 1.0);
    var clip = globals.view_proj * extruded;
    // Depth push keeps outlines strictly behind front-facing seams and avoids stippling.
    clip.z += 0.00022 * clip.w;
    out.clip = clip;
    out.uv = in.uv;
    return out;
}

@fragment
fn fs_outline(in: OutlineVsOut) -> @location(0) vec4<f32> {
    let base_sample = textureSample(base_tex, tex_sampler, in.uv);
    let albedo = base_sample * model_data.base_color;
    let alpha_mode = u32(model_data.material.w + 0.5);
    if alpha_mode == 1u && albedo.a < model_data.material.z {
        discard;
    }
    let kind = u32(model_data.params.z + 0.5);
    // Modern anime outline: tinted dark albedo instead of harsh pure black.
    var dark_factor = 0.24;
    var tint = vec3<f32>(0.025, 0.015, 0.04);
    if kind == MAT_FACE {
        dark_factor = 0.42;
        tint = vec3<f32>(0.09, 0.04, 0.045);
    } else if kind == MAT_HAIR {
        dark_factor = 0.28;
        tint = vec3<f32>(0.03, 0.02, 0.055);
    }
    let outline_rgb = clamp(albedo.rgb * dark_factor + tint, vec3<f32>(0.0), vec3<f32>(1.0));
    let a = clamp(globals.params.y * globals.params.w, 0.0, 1.0);
    return vec4<f32>(outline_rgb * a, a);
}

fn fresnel_schlick(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    return f0 + (vec3<f32>(1.0) - f0) * pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
}

/// Filmic ACES-like curve tuned for anime colors: keeps skin and pastel cloth
/// luminous and saturated without clipping harshly over bright desktops.
fn tone_map_stylized(x: vec3<f32>) -> vec3<f32> {
    let a = 2.45;
    let b = 0.03;
    let c = 2.38;
    let d = 0.59;
    let e = 0.14;
    let mapped = clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
    // Gentle saturation lift preserves anime vibrancy in highlights.
    let luma = dot(mapped, vec3<f32>(0.2126, 0.7152, 0.0722));
    return clamp(mix(vec3<f32>(luma), mapped, 1.07), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_main(in: VsOut, @builtin(front_facing) is_front: bool) -> @location(0) vec4<f32> {
    var base_sample = textureSample(base_tex, tex_sampler, in.uv);
    let decal_strength = model_data.expression.w;
    if decal_strength > 0.0001 {
        let rect = model_data.decal_rect;
        let local = (in.uv - rect.xy) / max(rect.zw - rect.xy, vec2<f32>(1e-5));
        if all(local >= vec2<f32>(0.0)) && all(local <= vec2<f32>(1.0)) {
            let a = sample_decal(model_data.expression.x, local);
            let b = sample_decal(model_data.expression.y, local);
            let decal = mix(a, b, clamp(model_data.expression.z, 0.0, 1.0));
            let weight = clamp(decal.a * decal_strength, 0.0, 1.0);
            base_sample = vec4<f32>(
                mix(base_sample.rgb, decal.rgb, weight),
                base_sample.a
            );
        }
    }

    let albedo = base_sample * model_data.base_color;
    let alpha_mode = u32(model_data.material.w + 0.5);
    if alpha_mode == 1u && albedo.a < model_data.material.z {
        discard;
    }

    let flags = u32(model_data.emissive.w + 0.5);
    let kind = u32(model_data.params.z + 0.5);

    // Flip normal on back-facing double-sided cloth/hair triangles so undersides shade cleanly.
    var n0 = normalize(in.world_normal);
    if !is_front {
        n0 = -n0;
    }

    // Build stable tangent frame (used both for normal mapping and anisotropic hair highlight).
    var t = cross(n0, vec3<f32>(0.0, 1.0, 0.0));
    if abs(n0.y) > 0.9 {
        t = cross(n0, vec3<f32>(1.0, 0.0, 0.0));
    }
    t = normalize(t);
    let raw_t = in.world_tangent.xyz - n0 * dot(n0, in.world_tangent.xyz);
    if length(raw_t) > 1e-5 {
        t = normalize(raw_t);
    }
    let b_frame = normalize(cross(n0, t) * in.world_tangent.w);

    var n = n0;
    if (flags & 1u) != 0u {
        let raw_normal = textureSample(normal_tex, tex_sampler, in.uv).xyz;
        var mapped: vec3<f32>;
        if raw_normal.z < 0.2 {
            // Two-channel BC5-style tangent normals: reconstruct Z.
            let xy = raw_normal.xy * 2.0 - vec2<f32>(1.0, 1.0);
            mapped = vec3<f32>(xy, sqrt(max(1.0 - dot(xy, xy), 0.0)));
        } else {
            mapped = raw_normal * 2.0 - vec3<f32>(1.0);
        }
        // Soften normal map intensity slightly on anime materials so cel borders stay smooth.
        let normal_strength = select(model_data.params.x * 0.72, model_data.params.x * 0.45, kind == MAT_HAIR);
        mapped = normalize(vec3<f32>(
            mapped.xy * normal_strength,
            max(mapped.z, 1e-3)
        ));
        n = normalize(t * mapped.x + b_frame * mapped.y + n0 * mapped.z);
    }

    var metallic = model_data.material.x;
    var roughness = clamp(model_data.material.y, 0.04, 1.0);
    if (flags & 2u) != 0u {
        let mr = textureSample(mr_tex, tex_sampler, in.uv);
        roughness = clamp(roughness * mr.g, 0.04, 1.0);
        metallic = clamp(metallic * mr.b, 0.0, 1.0);
    }

    var occlusion = 1.0;
    if (flags & 4u) != 0u {
        let occ = textureSample(occlusion_tex, tex_sampler, in.uv).r;
        occlusion = 1.0 - clamp(model_data.params.y, 0.0, 1.0) * (1.0 - occ);
    }

    var emissive = model_data.emissive.rgb;
    if (flags & 8u) != 0u {
        emissive = emissive * textureSample(emissive_tex, tex_sampler, in.uv).rgb;
    }

    let view_dir = normalize(globals.eye.xyz - in.world_pos);
    let key_dir = normalize(globals.light_dir.xyz);
    let fill_dir = normalize(vec3<f32>(0.60, 0.14, 0.50));
    let rim_dir = normalize(vec3<f32>(-0.30, 0.48, -0.82));

    let raw_ndotl = dot(n, key_dir);
    let n_dot_l = max(raw_ndotl, 0.0);
    let n_dot_v = max(dot(n, view_dir), 0.0);
    let half_dir = normalize(key_dir + view_dir);

    // Subtle vertical sky/ground ambient bounce.
    let sky_bounce = mix(
        vec3<f32>(0.90, 0.86, 0.94),
        vec3<f32>(1.04, 1.03, 1.08),
        n.y * 0.5 + 0.5
    );

    var color: vec3<f32>;

    if kind == MAT_FACE {
        // Stylized anime face: blend normal with smoothed forward direction so
        // nose/cheek geometry never casts harsh dark PBR creases.
        let head_fwd = normalize(globals.head_forward.xyz);
        let smooth_n = normalize(mix(n, head_fwd, 0.52));
        let face_ndotl = dot(smooth_n, key_dir);
        let cel = smoothstep(-0.22, 0.32, face_ndotl);

        // Warm rose-peach shadow tint keeps skin lively and healthy.
        let shadow_tint = vec3<f32>(0.88, 0.74, 0.76);
        let lit_tint = vec3<f32>(1.05, 1.02, 1.00);
        let ramp = mix(shadow_tint, lit_tint, cel);

        // Subtle subsurface scattering band right along the shadow terminator.
        let sss_band = exp(-pow((face_ndotl - 0.04) * 3.8, 2.0)) * 0.12;
        let sss = vec3<f32>(1.0, 0.46, 0.40) * sss_band;

        // Dynamic anime cheek blush calibrated to Aemeath's cheek UV centres (0.32, 0.39) & (0.68, 0.39).
        var face_albedo = albedo.rgb;
        let blush_amt = clamp(globals.face_fx.x, 0.0, 1.0);
        if blush_amt > 0.01 {
            let dl = (in.uv - vec2<f32>(0.32, 0.39)) / vec2<f32>(0.092, 0.046);
            let dr = (in.uv - vec2<f32>(0.68, 0.39)) / vec2<f32>(0.092, 0.046);
            let cheek_glow = max(exp(-dot(dl, dl) * 1.45), exp(-dot(dr, dr) * 1.45));
            // Delicate diagonal anime blush lines appear on strong blush (Shy / Affection).
            let hatch_core = max(exp(-dot(dl, dl) * 3.6), exp(-dot(dr, dr) * 3.6));
            let stripe = pow(0.5 + 0.5 * sin((in.uv.x * 165.0 + in.uv.y * 55.0)), 6.0);
            let hatch = hatch_core * stripe * smoothstep(0.42, 0.95, blush_amt) * 0.34;
            let blush_weight = clamp(cheek_glow * blush_amt * 0.54 + hatch, 0.0, 0.68);
            let blush_color = vec3<f32>(0.98, 0.32, 0.42);
            face_albedo = mix(face_albedo, blush_color, blush_weight);
        }

        // Subtle anime upper-face gloom gradient for Sad, Angry, and Sleepy moods.
        let gloom_amt = clamp(globals.face_fx.y, 0.0, 1.0);
        if gloom_amt > 0.01 {
            let u_band = smoothstep(0.14, 0.26, in.uv.x) * (1.0 - smoothstep(0.74, 0.86, in.uv.x));
            let v_band = smoothstep(0.10, 0.22, in.uv.y) * (1.0 - smoothstep(0.28, 0.39, in.uv.y));
            let gloom_mask = u_band * v_band * gloom_amt * 0.26;
            face_albedo = mix(face_albedo, face_albedo * vec3<f32>(0.58, 0.60, 0.78), gloom_mask);
        }

        // Soft cheek/jaw rim light.
        let face_rim = pow(1.0 - n_dot_v, 3.6) * smoothstep(0.0, 0.6, dot(n, rim_dir) + 0.35) * 0.16;
        color = face_albedo * (ramp * mix(vec3<f32>(1.0), sky_bounce, 0.25) + sss)
            + vec3<f32>(1.0, 0.93, 0.95) * face_rim;
    } else if kind == MAT_HAIR {
        // Two-band anime hair cel ramp with saturated cool-lavender shadow tint.
        let cel_main = smoothstep(-0.10, 0.14, raw_ndotl);
        let cel_deep = smoothstep(-0.42, -0.08, raw_ndotl);
        let deep_shadow = vec3<f32>(0.54, 0.50, 0.64);
        let mid_shadow = vec3<f32>(0.76, 0.72, 0.84);
        let lit_color = vec3<f32>(1.06, 1.03, 1.04);
        let ramp = mix(mix(deep_shadow, mid_shadow, cel_deep), lit_color, cel_main);

        // Kajiya-Kay / Angel-Ring anisotropic specular band along hair strands.
        // Blend tangent and bitangent with world-up so strands align vertically even across UV seams.
        let up_proj = normalize(vec3<f32>(0.0, 1.0, 0.0) - n * n.y + vec3<f32>(1e-4, 0.0, 0.0));
        let strand = normalize(mix(b_frame, up_proj, 0.55));
        let shift1 = normalize(strand + n * 0.18);
        let shift2 = normalize(strand - n * 0.14);
        let dot_th1 = dot(shift1, half_dir);
        let dot_th2 = dot(shift2, half_dir);
        let sin_th1 = sqrt(max(1.0 - dot_th1 * dot_th1, 0.0));
        let sin_th2 = sqrt(max(1.0 - dot_th2 * dot_th2, 0.0));

        let angel_primary = pow(sin_th1, 48.0) * smoothstep(-0.05, 0.35, raw_ndotl) * 0.34;
        let angel_secondary = pow(sin_th2, 14.0) * smoothstep(-0.15, 0.25, raw_ndotl) * 0.14;
        let hair_spec = mix(albedo.rgb, vec3<f32>(1.0, 0.97, 1.0), 0.68) * (angel_primary + angel_secondary);

        // Crisp stylized rim light separating hair strands from desktop wallpaper.
        let rim_mask = smoothstep(0.45, 0.88, 1.0 - n_dot_v);
        let hair_rim = rim_mask * (0.20 + 0.28 * max(dot(n, rim_dir), 0.0));
        let rim_color = mix(albedo.rgb * 1.2, vec3<f32>(0.95, 0.88, 1.0), 0.65);

        color = albedo.rgb * ramp * sky_bounce + hair_spec + rim_color * hair_rim;
    } else if kind == MAT_EYE {
        // Luminous anime eyes stay bright and expressive from any angle.
        let gloom = clamp(globals.face_fx.y, 0.0, 1.0);
        let sparkle = clamp(globals.face_fx.w, 0.0, 1.0);
        let soft_lit = mix(0.90, 1.06, smoothstep(-0.35, 0.55, raw_ndotl)) * (1.0 - gloom * 0.14);

        // Tight, sparkling specular catchlights + animated twinkle boost when Excited/Affection/Wink.
        let twinkle = 1.0 + 0.22 * sin(globals.gaze_params.w * 7.5) * sparkle;
        let main_catch = pow(max(dot(n, half_dir), 0.0), 220.0) * (0.42 + 0.36 * sparkle) * twinkle;
        let second_half = normalize(normalize(vec3<f32>(0.45, -0.20, 0.85)) + view_dir);
        let sub_catch = pow(max(dot(n, second_half), 0.0), 140.0) * (0.16 + 0.28 * sparkle);
        let eye_fresnel = pow(1.0 - n_dot_v, 4.5) * (0.08 + 0.10 * sparkle);

        let eye_boost = 1.0 + sparkle * 0.12;
        color = albedo.rgb * soft_lit * eye_boost
            + vec3<f32>(1.0, 0.98, 1.0) * (main_catch + sub_catch + eye_fresnel);
    } else if kind == MAT_METAL {
        // Stylized metallic ornament: crisp cel base + fake studio environment reflection.
        let cel = smoothstep(-0.12, 0.22, raw_ndotl);
        let diffuse_ramp = mix(vec3<f32>(0.48, 0.46, 0.58), vec3<f32>(1.06, 1.04, 1.02), cel);

        let refl = reflect(-view_dir, n);
        let env_grad = mix(
            vec3<f32>(0.36, 0.34, 0.44),
            mix(vec3<f32>(0.96, 0.94, 1.0), vec3<f32>(1.25, 1.20, 1.15), smoothstep(0.15, 0.85, refl.y)),
            smoothstep(-0.35, 0.25, refl.y)
        );
        let f0 = mix(vec3<f32>(0.08), albedo.rgb, clamp(metallic * 1.4, 0.25, 0.95));
        let fresnel = fresnel_schlick(n_dot_v, f0);
        let shininess = mix(128.0, 16.0, roughness);
        let spec = pow(max(dot(n, half_dir), 0.0), shininess) * (0.45 + 0.55 * n_dot_l);

        let rim = smoothstep(0.50, 0.92, 1.0 - n_dot_v) * 0.32;
        color = albedo.rgb * (1.0 - metallic * 0.45) * diffuse_ramp
            + env_grad * fresnel * (0.42 + 0.38 * (1.0 - roughness))
            + mix(albedo.rgb, vec3<f32>(1.0), 0.55) * spec * 0.75
            + vec3<f32>(0.94, 0.90, 1.0) * rim;
    } else if kind == MAT_FX {
        // Clean luminous translucent effects/accessories.
        let soft = mix(0.75, 1.12, raw_ndotl * 0.5 + 0.5);
        let glow = pow(1.0 - n_dot_v, 2.5) * 0.30;
        color = albedo.rgb * soft + mix(albedo.rgb, vec3<f32>(0.95, 0.90, 1.0), 0.5) * glow;
    } else {
        // Cloth & general stylized surface: smooth anime cel shading with warm-cool contrast.
        let cel_main = smoothstep(-0.10, 0.20, raw_ndotl);
        let cel_deep = smoothstep(-0.45, -0.05, raw_ndotl);
        let shadow_deep = vec3<f32>(0.54, 0.51, 0.65);
        let shadow_mid = vec3<f32>(0.76, 0.73, 0.84);
        let lit = vec3<f32>(1.06, 1.04, 1.03);
        let ramp = mix(mix(shadow_deep, shadow_mid, cel_deep), lit, cel_main);

        let fill = max(dot(n, fill_dir), 0.0) * 0.14 * vec3<f32>(0.92, 0.95, 1.04);
        let diffuse_albedo = albedo.rgb * (1.0 - metallic * 0.6);

        // Subtle crisp cloth/trim specular.
        let shininess = mix(72.0, 12.0, roughness);
        let spec = pow(max(dot(n, half_dir), 0.0), shininess)
            * mix(0.05, 0.48, metallic)
            * smoothstep(0.0, 0.25, raw_ndotl);
        let f0 = mix(vec3<f32>(0.04), albedo.rgb, metallic);

        // Soft stylized rim light along the silhouette edge.
        let rim_edge = smoothstep(0.42, 0.90, 1.0 - n_dot_v);
        let rim_strength = rim_edge * (0.14 + 0.22 * max(dot(n, rim_dir), 0.0)) * (0.65 + 0.35 * (1.0 - roughness));
        let rim_tint = mix(albedo.rgb * 1.15, vec3<f32>(0.92, 0.88, 1.0), 0.65);

        color = diffuse_albedo * (ramp * sky_bounce + fill)
            + fresnel_schlick(n_dot_v, f0) * spec
            + rim_tint * rim_strength;
    }

    // Soft contact-darkening in recessed folds (stronger on cloth, gentler on face/eyes).
    let occ_weight = select(0.55, 0.18, kind == MAT_FACE || kind == MAT_EYE);
    color *= mix(1.0, occlusion, occ_weight);
    color += emissive;
    color = tone_map_stylized(color);

    if alpha_mode == 2u {
        let a = clamp(albedo.a * globals.params.y, 0.0, 1.0);
        return vec4<f32>(color * a, a);
    }
    return vec4<f32>(color, globals.params.y);
}
