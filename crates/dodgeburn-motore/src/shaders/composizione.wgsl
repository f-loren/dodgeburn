// Composizione dei livelli su GPU: stessa matematica di `livelli.rs` (riferimento su CPU).
// Si compila insieme a regolazioni.wgsl (ne usa `regola` e i suoi legami del gruppo 0):
// un passo per livello, da `ingresso` (ciò che sta sotto) a `uscita`, a bande di righe.

struct Strato {
    tipo: u32,        // 0 regolazione, 1 pixel
    fusione: u32,     // l'ordine di `Fusione`
    opacita: f32,
    larghezza_l: u32, // dimensioni dell'immagine del livello di pixel
    altezza_l: u32,
    a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, // dal pixel del documento a quello dell'immagine
    con_maschera: u32,
}

@group(1) @binding(0) var<storage, read> s: Strato;
@group(1) @binding(1) var immagine_l: texture_2d<f32>;
@group(1) @binding(2) var<storage, read> maschera_l: array<f32>; // la banda, un valore per pixel; un solo valore se manca

fn liv_canale(modo: u32, cb: f32, cs: f32) -> f32 {
    switch modo {
        case 1u: { return cb * cs; }
        case 2u: { return cb + cs - cb * cs; }
        case 3u: {
            if cb <= 0.5 { return cs * 2.0 * cb; }
            let b = 2.0 * cb - 1.0;
            return cs + b - cs * b;
        }
        case 4u: {
            if cs <= 0.5 { return cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb); }
            var d = sqrt(cb);
            if cb <= 0.25 { d = ((16.0 * cb - 12.0) * cb + 4.0) * cb; }
            return cb + (2.0 * cs - 1.0) * (d - cb);
        }
        case 5u: { return max(cb, cs); }
        case 6u: { return min(cb, cs); }
        default: { return cs; }
    }
}

fn liv_fondi(modo: u32, cb: vec3f, cs: vec3f) -> vec3f {
    var x = cb;
    var y = cs;
    if modo != 0u {
        x = clamp(cb, vec3f(0.0), vec3f(1.0));
        y = clamp(cs, vec3f(0.0), vec3f(1.0));
    }
    return vec3f(liv_canale(modo, x.x, y.x), liv_canale(modo, x.y, y.y), liv_canale(modo, x.z, y.z));
}

// Un punto dell'immagine del livello, premoltiplicato: fuori dall'immagine è zero.
fn liv_punto(x: i32, y: i32) -> vec4f {
    if x < 0 || y < 0 || x >= i32(s.larghezza_l) || y >= i32(s.altezza_l) { return vec4f(0.0); }
    return vec4f(textureLoad(immagine_l, vec2i(x, y), 0).rgb, 1.0);
}

@compute @workgroup_size(8, 8, 1)
fn compone(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= p.larghezza || id.y >= p.righe { return; }
    let i = (id.y * p.larghezza + id.x) * 3u;
    let cb = vec3f(ingresso[i], ingresso[i + 1u], ingresso[i + 2u]);
    var cs = cb;
    var alfa = s.opacita;
    if s.tipo == 0u {
        cs = regola(cb, id.x, p.y0 + id.y);
    } else {
        let px = f32(id.x) + 0.5;
        let py = f32(p.y0 + id.y) + 0.5;
        let u = s.a * px + s.b * py + s.c - 0.5;
        let v = s.d * px + s.e * py + s.f - 0.5;
        let bx = floor(u);
        let by = floor(v);
        let tx = u - bx;
        let ty = v - by;
        let ix = i32(bx);
        let iy = i32(by);
        let somma = liv_punto(ix, iy) * ((1.0 - tx) * (1.0 - ty))
            + liv_punto(ix + 1, iy) * (tx * (1.0 - ty))
            + liv_punto(ix, iy + 1) * ((1.0 - tx) * ty)
            + liv_punto(ix + 1, iy + 1) * (tx * ty);
        if somma.w > 0.0 {
            cs = somma.xyz / somma.w;
            alfa = s.opacita * somma.w;
        } else {
            alfa = 0.0;
        }
    }
    if s.con_maschera != 0u { alfa = alfa * maschera_l[id.y * p.larghezza + id.x]; }
    let r = cb * (1.0 - alfa) + alfa * liv_fondi(s.fusione, cb, cs);
    uscita[i] = r.x;
    uscita[i + 1u] = r.y;
    uscita[i + 2u] = r.z;
}
