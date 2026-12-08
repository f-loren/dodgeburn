// Istogramma della foto come si vede in finestra: i codici a 8 bit sRGB di rosso, verde, blu e luminanza
// (stessa conversione di `Immagine::in_8bit`). Ingresso: Rec. 2020 lineare, tre f32 per pixel.
// Uscita: 4 × 256 contatori (canale * 256 + codice). Ogni gruppo conta prima in memoria locale, poi somma
// nei contatori comuni: pochi accessi atomici alla memoria globale anche con una foto liscia.

@group(0) @binding(0) var<storage, read> pixel: array<f32>;
@group(0) @binding(1) var<storage, read_write> totale: array<atomic<u32>, 1024>;

var<workgroup> locale: array<atomic<u32>, 1024>;

const FILI: u32 = 256u;
const PER_FILO: u32 = 16u;

fn codifica(v: f32) -> f32 {
    let x = clamp(v, 0.0, 1.0);
    return select(1.055 * pow(x, 1.0 / 2.4) - 0.055, 12.92 * x, x <= 0.0031308);
}

fn codice(v: f32) -> u32 { return min(u32(floor(v * 255.0 + 0.5)), 255u); }

@compute @workgroup_size(256)
fn istogramma(@builtin(workgroup_id) g: vec3u, @builtin(local_invocation_index) i: u32) {
    for (var k = i; k < 1024u; k += FILI) { atomicStore(&locale[k], 0u); }
    workgroupBarrier();
    let n = arrayLength(&pixel) / 3u;
    for (var j = 0u; j < PER_FILO; j++) {
        let p = (g.x * PER_FILO + j) * FILI + i;
        if p < n {
            let c = vec3f(pixel[3u * p], pixel[3u * p + 1u], pixel[3u * p + 2u]);
            let s = vec3f(
                dot(vec3f(1.660491, -0.5876411, -0.0728499), c),
                dot(vec3f(-0.1245505, 1.1328999, -0.0083494), c),
                dot(vec3f(-0.0181508, -0.1005789, 1.1187297), c));
            let e = vec3f(codifica(s.x), codifica(s.y), codifica(s.z));
            let l = dot(vec3f(0.2126, 0.7152, 0.0722), e);
            atomicAdd(&locale[codice(e.x)], 1u);
            atomicAdd(&locale[256u + codice(e.y)], 1u);
            atomicAdd(&locale[512u + codice(e.z)], 1u);
            atomicAdd(&locale[768u + codice(l)], 1u);
        }
    }
    workgroupBarrier();
    for (var k = i; k < 1024u; k += FILI) {
        let c = atomicLoad(&locale[k]);
        if c > 0u { atomicAdd(&totale[k], c); }
    }
}
