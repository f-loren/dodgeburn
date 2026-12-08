// Ritaglio e raddrizzatura di Dodgeburn su GPU: lo stesso calcolo di `Ritaglio::applica` (ritaglio.rs).
// Un thread per pixel d'uscita; la foto è una texture Rgba32Float letta con textureLoad (non filtrabile
// senza una funzione facoltativa), quindi l'interpolazione bilineare si fa qui.

struct Params {
    ow: u32, oh: u32, y0: u32, righe: u32,
    cx: f32, cy: f32,
    m00: f32, m01: f32, m10: f32, m11: f32,
    _riempi0: u32, _riempi1: u32,
}

@group(0) @binding(0) var<storage, read> p: Params;
@group(0) @binding(1) var foto: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> fuori: array<f32>;

fn px(x: i32, y: i32) -> vec3f {
    let d = vec2i(textureDimensions(foto));
    return textureLoad(foto, vec2i(clamp(x, 0, d.x - 1), clamp(y, 0, d.y - 1)), 0).rgb;
}

@compute @workgroup_size(8, 8)
fn ritaglia(@builtin(global_invocation_id) id: vec3u) {
    if (id.x >= p.ow || id.y >= p.righe) { return; }
    let dx = f32(id.x) + 0.5 - f32(p.ow) / 2.0;
    let dy = f32(id.y + p.y0) + 0.5 - f32(p.oh) / 2.0;
    let x = p.cx + p.m00 * dx + p.m01 * dy - 0.5;
    let y = p.cy + p.m10 * dx + p.m11 * dy - 0.5;
    let fx = x - floor(x);
    let fy = y - floor(y);
    let x0 = i32(floor(x));
    let y0 = i32(floor(y));
    let alto = mix(px(x0, y0), px(x0 + 1, y0), fx);
    let basso = mix(px(x0, y0 + 1), px(x0 + 1, y0 + 1), fx);
    let c = mix(alto, basso, fy);
    let i = (id.y * p.ow + id.x) * 3u;
    fuori[i] = c.r;
    fuori[i + 1u] = c.g;
    fuori[i + 2u] = c.b;
}
