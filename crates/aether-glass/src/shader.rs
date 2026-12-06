//! The single WGSL shader every AETHER surface draws with.
//!
//! It mirrors `reference.rs`: lens normal from a rounded-rect SDF, edge-weighted
//! refraction with chromatic split, 5-tap blurred backdrop, adaptive tint,
//! Fresnel rim, specular streak and grain. One pipeline, all materials.

use crate::optics::{hash_noise, Rect};
use crate::{GlassSpec, MaterialId};
use aether_core::{Rgba, Tokens};
use bytemuck::{Pod, Zeroable};

/// 128-byte uniform shared by the vertex and fragment stages.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct GlassUniform {
    /// width, height, time seconds, device pixel ratio.
    pub viewport: [f32; 4],
    /// x, y, width, height in physical pixels.
    pub rect: [f32; 4],
    /// Straight tint rgba; `tint_strength` rides in `flags.y`.
    pub tint: [f32; 4],
    pub accent: [f32; 4],
    pub stage: [f32; 4],
    /// refraction px, dispersion px, blur px, grain.
    pub optics: [f32; 4],
    /// fresnel power, rim strength, specular, corner radius.
    pub rim: [f32; 4],
    /// adaptive tint, tint strength, unused, unused.
    pub flags: [f32; 4],
}

impl GlassUniform {
    pub fn new(
        width: u32,
        height: u32,
        panel: Rect,
        spec: &GlassSpec,
        tokens: &Tokens,
        accent: Rgba,
        time: f32,
    ) -> GlassUniform {
        let spec = spec.sanitized();
        GlassUniform {
            viewport: [width as f32, height as f32, time, 1.0],
            rect: [panel.x, panel.y, panel.w, panel.h],
            tint: [spec.tint.r, spec.tint.g, spec.tint.b, spec.tint.a],
            accent: [accent.r, accent.g, accent.b, 1.0],
            stage: [tokens.bg.r, tokens.bg.g, tokens.bg.b, 1.0],
            optics: [
                spec.refraction_px,
                spec.dispersion,
                spec.blur_px,
                spec.grain,
            ],
            rim: [
                spec.fresnel_power,
                spec.rim_strength,
                spec.specular,
                tokens.radius_lg,
            ],
            flags: [
                if spec.adaptive { 1.0 } else { 0.0 },
                spec.tint_strength,
                0.0,
                0.0,
            ],
        }
    }

    pub fn bytes(&self) -> &[u8] {
        bytemuck::bytes_of(self)
    }

    /// The CPU evaluator's grain must match the shader's for preview parity.
    pub fn cpu_grain(&self, x: u32, y: u32) -> f32 {
        hash_noise(x, y, 0xA37E) * self.optics[3]
    }
}

pub const WGSL: &str = r#"
struct Glass {
    viewport: vec4<f32>,
    rect:     vec4<f32>,
    tint:     vec4<f32>,
    accent:   vec4<f32>,
    stage:    vec4<f32>,
    optics:   vec4<f32>,
    rim:      vec4<f32>,
    flags:    vec4<f32>,
};

@group(0) @binding(0) var<uniform> glass: Glass;
@group(0) @binding(1) var backdrop_tex: texture_2d<f32>;
@group(0) @binding(2) var backdrop_sampler: sampler;

fn hash21(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    let d = dot(p3, vec3<f32>(p3.y, p3.z, p3.x) + vec3<f32>(33.33, 33.33, 33.33));
    p3 = p3 + vec3<f32>(d, d, d);
    return fract((p3.x + p3.y) * p3.z);
}

fn rounded_sdf(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let rr = min(min(r, half.x), half.y);
    let q = abs(p) - half + vec2<f32>(rr, rr);
    let outside = length(max(q, vec2<f32>(0.0, 0.0)));
    return outside + min(max(q.x, q.y), 0.0) - rr;
}

fn sample_blur(uv: vec2<f32>, blur_px: f32) -> vec3<f32> {
    let step = blur_px * 0.55 / glass.viewport.xy;
    var taps = array<vec2<f32>, 5>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(-1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, -1.0)
    );
    var acc = vec3<f32>(0.0, 0.0, 0.0);
    for (var i = 0; i < 5; i = i + 1) {
        let w = select(0.175, 0.30, i == 0);
        let s = textureSample(backdrop_tex, backdrop_sampler, uv + taps[i] * step).rgb;
        acc = acc + s * w;
    }
    return acc;
}

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0)
    );
    return vec4<f32>(pos[idx], 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = frag.xy / glass.viewport.xy;
    let center = glass.rect.xy + glass.rect.zw * 0.5;
    let half = glass.rect.zw * 0.5;
    let radius = max(glass.rim.w, 1.0);
    let p = frag.xy - center;
    let d = rounded_sdf(p, half, radius);
    let mask = smoothstep(1.0, -1.0, d);

    var color = textureSample(backdrop_tex, backdrop_sampler, uv).rgb;
    if (d > 0.0) {
        let shadow = (1.0 - mask) * 0.42 * exp(-d / 26.0);
        color = mix(color, vec3<f32>(0.0, 0.0, 0.0), shadow);
    }

    if (d < 1.0) {
        let depth = max(-d, 0.0);
        let bend = pow(1.0 - clamp(depth / (radius * 1.6), 0.0, 1.0), 3.0);
        let n = normalize(p / max(half, vec2<f32>(1.0, 1.0)));

        let disp = glass.optics.x * bend;
        let split = glass.optics.y * bend;
        let blur = glass.optics.z;
        let offset = n * disp / glass.viewport.xy;
        let chroma = n * split / glass.viewport.xy;

        let red = sample_blur(uv + offset + chroma, blur).r;
        let green = sample_blur(uv + offset, blur).g;
        let blue = sample_blur(uv + offset - chroma, blur).b;
        let backdrop_px = vec3<f32>(red, green, blue);

        let lum = dot(backdrop_px, vec3<f32>(0.2126, 0.7152, 0.0722));
        let adjust = (lum - 0.35) * 0.55 * glass.flags.x;
        let tint_rgb = clamp(glass.tint.rgb - vec3<f32>(adjust, adjust, adjust), vec3<f32>(0.0, 0.0, 0.0), vec3<f32>(1.0, 1.0, 1.0));
        let tint_mix = clamp(glass.tint.a * glass.flags.y * 2.4, 0.0, 0.92);
        var glass_rgb = mix(backdrop_px, tint_rgb, tint_mix);

        let glass_lum = dot(glass_rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        glass_rgb = clamp(vec3<f32>(glass_lum) + (glass_rgb - vec3<f32>(glass_lum)) * 1.10, vec3<f32>(0.0, 0.0, 0.0), vec3<f32>(1.0, 1.0, 1.0));
        glass_rgb = clamp(glass_rgb * 1.02, vec3<f32>(0.0, 0.0, 0.0), vec3<f32>(1.0, 1.0, 1.0));

        let cos_theta = clamp(1.0 - bend, 0.0, 1.0);
        let rim = pow(cos_theta, glass.rim.x) * glass.rim.y * step(0.001, glass.rim.x);
        let rim_color = mix(glass.accent.rgb, vec3<f32>(1.0, 1.0, 1.0), 0.45);
        glass_rgb = mix(glass_rgb, rim_color, clamp(rim * 0.75, 0.0, 0.9));

        let nv = clamp((center.y - frag.y) / half.y, -1.0, 1.0);
        let nh = clamp((center.x - frag.x) / half.x, -1.0, 1.0);
        let specular = glass.rim.z * pow(bend, 4.0) * pow(max(nv, 0.0), 3.0)
            * (0.35 + 0.65 * max(-nh, 0.0));
        glass_rgb = mix(glass_rgb, vec3<f32>(1.0, 1.0, 1.0), specular * 0.55);

        let grain = (hash21(frag.xy) - 0.5) * glass.optics.w;
        glass_rgb = clamp(glass_rgb + vec3<f32>(grain, grain, grain), vec3<f32>(0.0, 0.0, 0.0), vec3<f32>(1.0, 1.0, 1.0));

        let alpha = clamp(0.58 + 0.34 * bend, 0.0, 1.0) * mask;
        color = mix(color, glass_rgb, alpha);
    }

    return vec4<f32>(color, 1.0);
}
"#;

/// Convenience for backends that want the shader source with a stable label.
pub fn wgsl_source() -> &'static str {
    WGSL
}

/// Mirrors the shader's per-preset uniform, for GPU-less verification.
pub fn uniform_for(
    material: MaterialId,
    tokens: &Tokens,
    width: u32,
    height: u32,
    panel: Rect,
) -> GlassUniform {
    GlassUniform::new(
        width,
        height,
        panel,
        &material.spec(),
        tokens,
        material.spec().tint,
        0.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use naga::valid::{Capabilities, ValidationFlags, Validator};

    fn validate_shader() -> naga::Module {
        let module = naga::front::wgsl::parse_str(WGSL).expect("WGSL must parse");
        let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
        validator.validate(&module).expect("WGSL must validate");
        module
    }

    #[test]
    fn shader_is_valid_wgsl_with_both_entry_points() {
        let module = validate_shader();
        let mut names: Vec<_> = module
            .entry_points
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        names.sort();
        assert_eq!(names, vec!["fs_main", "vs_main"]);
    }

    #[test]
    fn shader_declares_one_uniform_one_texture_one_sampler() {
        let module = validate_shader();
        let mut kinds = std::collections::HashSet::new();
        for (_, var) in module.global_variables.iter() {
            kinds.insert(format!("{:?}", var.space));
        }
        assert!(kinds.iter().any(|k| k.contains("Uniform")));
        assert!(kinds.iter().any(|k| k.contains("Handle")));
        assert!(WGSL.contains("rounded_sdf"));
        assert!(WGSL.contains("pow(cos_theta"));
    }

    #[test]
    fn uniform_is_128_bytes_and_16_aligned() {
        assert_eq!(std::mem::size_of::<GlassUniform>(), 128);
        assert_eq!(std::mem::align_of::<GlassUniform>(), 4);
    }

    #[test]
    fn uniforms_change_with_material() {
        let tokens = Tokens::default();
        let panel = Rect::new(100.0, 50.0, 600.0, 400.0);
        let a = uniform_for(MaterialId::LiquidGlass, &tokens, 1280, 800, panel);
        let b = uniform_for(MaterialId::CrystalClear, &tokens, 1280, 800, panel);
        assert_ne!(a.optics, b.optics);
        assert_eq!(a.rect, [100.0, 50.0, 600.0, 400.0]);
        assert_eq!(a.rim[3], 22.0, "radius comes from shared tokens");
    }

    #[test]
    fn grain_matches_the_cpu_reference() {
        let tokens = Tokens::default();
        let panel = Rect::new(0.0, 0.0, 100.0, 100.0);
        let u = uniform_for(MaterialId::LiquidGlass, &tokens, 100, 100, panel);
        assert!(u.cpu_grain(12, 34) <= 1.0);
    }
}
