struct Globals {
    view_proj: mat4x4<f32>,
    /// Direction from the character toward the key light (normalized).
    light_dir: vec4<f32>,
    eye: vec4<f32>,
    // x = ambient multiplier, y = overlay opacity, z = blink closure, w unused.
    params: vec4<f32>,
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
    /// normal scale, occlusion strength, unused.
    params: vec4<f32>,
    /// Expression decal: layer a, layer b, blend, strength.
    expression: vec4<f32>,
    /// Expression decal rectangle in face UV space: u0, v0, u1, v1.
    decal_rect: vec4<f32>,
    /// Eye centre in model space: x = distance from the centre line, y = height.
    /// Only meaningful when params.w is 1 (the eye primitive).
    eye: vec4<f32>,
};

@group(1) @binding(0) var<uniform> model_data: ModelData;
@group(1) @binding(1) var base_tex: texture_2d<f32>;
@group(1) @binding(2) var<storage, read> joint_matrices: array<mat4x4<f32>>;
@group(1) @binding(3) var normal_tex: texture_2d<f32>;
@group(1) @binding(4) var mr_tex: texture_2d<f32>;
@group(1) @binding(5) var occlusion_tex: texture_2d<f32>;
@group(1) @binding(6) var emissive_tex: texture_2d<f32>;
@group(1) @binding(7) var decal_tex: texture_2d<f32>;

const DECAL_LAYERS: f32 = 7.0;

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

/// Squash the iris toward the eye centre while blinking. The face texture
/// already has painted eyelids underneath, so collapsing the separate eye
/// primitive reads as a real blink instead of a pair of missing eyeballs.
fn blink_position(position: vec3<f32>) -> vec3<f32> {
    if model_data.params.w < 0.5 {
        return position;
    }
    let blink = clamp(globals.params.z, 0.0, 1.0);
    let centre_x = select(-model_data.eye.x, model_data.eye.x, position.x >= 0.0);
    let centre = vec2<f32>(centre_x, model_data.eye.y);
    let squash = mix(1.0, 0.02, blink);
    var p = position;
    p.y = centre.y + (position.y - centre.y) * squash;
    p.x = centre.x + (position.x - centre.x) * mix(1.0, 0.90, blink);
    return p;
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    let skin = joint_matrices[in.joints.x] * in.weights.x
        + joint_matrices[in.joints.y] * in.weights.y
        + joint_matrices[in.joints.z] * in.weights.z
        + joint_matrices[in.joints.w] * in.weights.w
        + joint_matrices[in.joints1.x] * in.weights1.x
        + joint_matrices[in.joints1.y] * in.weights1.y
        + joint_matrices[in.joints1.z] * in.weights1.z
        + joint_matrices[in.joints1.w] * in.weights1.w;
    var skin_matrix = skin;
    if dot(in.weights, in.weights) + dot(in.weights1, in.weights1) <= 0.000001 {
        skin_matrix = mat4x4<f32>(
            vec4<f32>(1.0, 0.0, 0.0, 0.0),
            vec4<f32>(0.0, 1.0, 0.0, 0.0),
            vec4<f32>(0.0, 0.0, 1.0, 0.0),
            vec4<f32>(0.0, 0.0, 0.0, 1.0)
        );
    }
    let skinned_position = skin_matrix * vec4<f32>(blink_position(in.position), 1.0);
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

fn fresnel_schlick(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    return f0 + (vec3<f32>(1.0) - f0) * pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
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
    let flags = u32(model_data.emissive.w + 0.5);
    let alpha_mode = u32(model_data.material.w + 0.5);

    let n0 = normalize(in.world_normal);
    var n = n0;
    if (flags & 1u) != 0u {
        var t = cross(n0, vec3<f32>(0.0, 1.0, 0.0));
        if abs(n0.y) > 0.9 {
            t = cross(n0, vec3<f32>(1.0, 0.0, 0.0));
        }
        t = normalize(t);
        let raw_t = in.world_tangent.xyz - n0 * dot(n0, in.world_tangent.xyz);
        if length(raw_t) > 1e-5 {
            t = normalize(raw_t);
        }
        let b = cross(n0, t) * in.world_tangent.w;
        let raw_normal = textureSample(normal_tex, tex_sampler, in.uv).xyz;
        var mapped: vec3<f32>;
        if (raw_normal.z < 0.2) {
            // Some game assets store tangent normals as two channels (BC5 style)
            // with the blue channel unused. Rebuild the Z component.
            let xy = raw_normal.xy * 2.0 - vec2<f32>(1.0, 1.0);
            mapped = vec3<f32>(xy, sqrt(max(1.0 - dot(xy, xy), 0.0)));
        } else {
            mapped = raw_normal * 2.0 - vec3<f32>(1.0);
        }
        mapped = normalize(vec3<f32>(
            mapped.xy * model_data.params.x,
            max(mapped.z, 1e-3)
        ));
        n = normalize(t * mapped.x + b * mapped.y + n0 * mapped.z);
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
        let sample = textureSample(occlusion_tex, tex_sampler, in.uv).r;
        occlusion = 1.0 - clamp(model_data.params.y, 0.0, 1.0) * (1.0 - sample);
    }

    var emissive = model_data.emissive.rgb;
    if (flags & 8u) != 0u {
        emissive = emissive * textureSample(emissive_tex, tex_sampler, in.uv).rgb;
    }

    let view_dir = normalize(globals.eye.xyz - in.world_pos);
    let key_dir = normalize(globals.light_dir.xyz);
    let fill_dir = normalize(vec3<f32>(0.55, 0.08, 0.55));
    let rim_dir = normalize(vec3<f32>(-0.25, 0.5, -0.9));

    let n_dot_l = max(dot(n, key_dir), 0.0);
    let n_dot_v = max(dot(n, view_dir), 0.0);
    let half_lambert = pow(clamp(dot(n, key_dir) * 0.5 + 0.5, 0.0, 1.0), 2.0);
    let key_diffuse = mix(n_dot_l, half_lambert, 0.4);
    let fill_diffuse = max(dot(n, fill_dir), 0.0) * 0.22;

    let hemi = mix(
        vec3<f32>(0.11, 0.09, 0.08),
        vec3<f32>(0.30, 0.34, 0.44),
        n.y * 0.5 + 0.5
    );
    let diffuse_albedo = albedo.rgb * (1.0 - metallic);
    var color = diffuse_albedo * (hemi * 0.58 + key_diffuse + fill_diffuse);

    // A small specular lobe gives metal trim and eyes a readable highlight
    // without making the stylized cloth look wet.
    let half_dir = normalize(key_dir + view_dir);
    let shininess = mix(96.0, 8.0, roughness);
    let specular = pow(max(dot(n, half_dir), 0.0), shininess)
        * mix(0.035, 0.42, metallic)
        * n_dot_l;
    let f0 = mix(vec3<f32>(0.04), albedo.rgb, metallic);
    color += fresnel_schlick(n_dot_v, f0) * specular;

    let rim = pow(1.0 - n_dot_v, 3.0)
        * max(dot(n, rim_dir), 0.0)
        * (0.16 + 0.20 * (1.0 - roughness));
    color += vec3<f32>(0.85, 0.80, 1.0) * rim;

    // A soft contact-darkening term keeps recessed cloth folds grounded.
    color *= mix(1.0, occlusion, 0.65);
    color += emissive;

    // Gentle filmic shoulder: the character is usually over a bright desktop,
    // so clipping the brightest fabric highlights avoids a washed-out look.
    color = color / (color + vec3<f32>(0.85)) * 1.35;

    if alpha_mode == 1u && albedo.a < model_data.material.z {
        discard;
    }
    if alpha_mode == 2u {
        let a = clamp(albedo.a * globals.params.y, 0.0, 1.0);
        return vec4<f32>(color * a, a);
    }
    return vec4<f32>(color, globals.params.y);
}
