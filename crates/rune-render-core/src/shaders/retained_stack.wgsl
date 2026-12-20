// Blend into the attachment in the original order; composing in floats before the store
// changes byte rounding, including along the rounded foreground edges.
struct Globals { viewport: vec2<f32>, pad: vec2<f32>, flags: vec4<f32> };
@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var soft: texture_2d<f32>;
@group(0) @binding(2) var sharp: texture_2d<f32>;
@group(1) @binding(2) var front: texture_2d<f32>;

struct Varyings {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) role: u32,
    @location(1) @interpolate(flat) rect: vec4<f32>,
    @location(2) @interpolate(flat) tint: vec4<f32>,
    @location(3) @interpolate(flat) weight: f32,
};

@vertex fn vs_stack(@builtin(vertex_index) v: u32, @location(0) base: vec4<f32>,
    @location(1) sheet: vec4<f32>, @location(2) cut: vec4<f32>, @location(3) tint: vec4<f32>,
    @location(4) params: vec4<f32>) -> Varyings {
    let quad = v / 6u;
    var edges = vec4(sheet.xy, sheet.xy + sheet.zw);
    if quad < 8u {
        switch quad % 4u {
            case 0u: { edges = vec4(0., 0., g.viewport.x, cut.y); }
            case 1u: { edges = vec4(0., cut.w, g.viewport); }
            case 2u: { edges = vec4(0., cut.y, cut.x, cut.w); }
            default: { edges = vec4(cut.z, cut.y, g.viewport.x, cut.w); }
        }
    }
    let corner = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u)[v % 6u];
    let p = select(edges.xy, edges.zw, vec2<bool>((corner & 1u) != 0u, corner >= 2u));
    let pos = vec4(p.x / g.viewport.x * 2. - 1., 1. - p.y / g.viewport.y * 2., 0., 1.);
    var color = tint;
    if g.flags.y > 0.5 && tint.a > 0. && tint.a < 1. {
        color = round(clamp(tint, vec4(0.), vec4(1.)) * 255.) / 255.;
    }
    return Varyings(pos, quad / 4u, select(base, sheet, quad == 8u), color, params.x);
}

@fragment fn fs_stack(i: Varyings) -> @location(0) vec4<f32> {
    if i.role == 1u { return i.tint; }
    let p = i.pos.xy - i.rect.xy;
    if i.role == 2u { return textureLoad(front, vec2<i32>(floor(p)), 0); }
    let dims = vec2<i32>(textureDimensions(soft));
    let q = clamp(p / i.rect.zw * vec2<f32>(dims) - 0.5, vec2(0.), vec2<f32>(dims - 1));
    let a = vec2<i32>(floor(q));
    let b = min(a + 1, dims - 1);
    let f = fract(q);
    let blur = mix(mix(textureLoad(soft, a, 0), textureLoad(soft, vec2(b.x,a.y), 0), f.x),
                   mix(textureLoad(soft, vec2(a.x,b.y), 0), textureLoad(soft, b, 0), f.x), f.y);
    return mix(textureLoad(sharp, vec2<i32>(floor(p)), 0), blur, i.weight);
}
