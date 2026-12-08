// Regolazioni e toni di Dodgeburn su GPU: stessa catena di `regolazioni.rs`, `colore.rs` e `toni.rs`
// (da CalibRaw, GPL 3 o successiva). Una prova di parità li confronta con il riferimento su CPU.
// Rec. 2020 lineare, tre f32 per pixel. Percentili e guida arrivano già misurati dalla CPU.

struct M { a: vec3f, b: vec3f, c: vec3f }
fn mv(m: M, v: vec3f) -> vec3f { return vec3f(dot(m.a, v), dot(m.b, v), dot(m.c, v)); }

const M_REC2020_A_SRGB = M(vec3f(1.660491, -0.5876411, -0.0728499), vec3f(-0.1245505, 1.1328999, -0.0083494), vec3f(-0.0181508, -0.1005789, 1.1187297));
const M_SRGB_A_REC2020 = M(vec3f(0.6274039, 0.329283, 0.0433131), vec3f(0.0690973, 0.9195404, 0.0113623), vec3f(0.0163914, 0.0880133, 0.8955953));
const M_REC2020_A_XYZ = M(vec3f(0.636958, 0.1446169, 0.1688809), vec3f(0.2627002, 0.6779981, 0.0593017), vec3f(0.0, 0.0280727, 1.0609851));
const M_XYZ_A_REC2020 = M(vec3f(1.7166512, -0.3556708, -0.2533663), vec3f(-0.6666844, 1.6164812, 0.0157685), vec3f(0.0176399, -0.0427706, 0.9421031));
const M_XYZ_A_BRADFORD = M(vec3f(0.8951, 0.2664, -0.1614), vec3f(-0.7502, 1.7135, 0.0367), vec3f(0.0389, -0.0685, 1.0296));
const M_BRADFORD_A_XYZ = M(vec3f(0.9869929, -0.1470543, 0.1599627), vec3f(0.4323053, 0.5183603, 0.0492912), vec3f(-0.0085287, 0.0400428, 0.9684867));
const D65_XYZ = vec3f(0.9504559, 1.0, 1.0890578);
const LUMA = vec3f(0.2627002, 0.6779981, 0.0593017);
const GRIGIO: f32 = 0.1845;
const EV_MIN: f32 = -16.0;
const EV_MAX: f32 = 12.0;
const PI: f32 = 3.14159265358979;
const AUMENTO_CROMA: f32 = 0.72;

struct Params {
    larghezza: u32, altezza: u32, y0: u32, righe: u32,
    celle_l: u32, celle_a: u32, con_analisi: u32, vista: u32,
    temperatura: f32, tinta: f32, esposizione: f32, saturazione: f32, vividezza: f32,
    contrasto: f32, alte_luci: f32, ombre: f32, punto_nero: f32, luminosita: f32,
    p05: f32, p50: f32, p95: f32, esposizione_limitata: f32,
    s_bianco: f32, s_ec: f32, s_nebbia: f32, s_pf: f32, s_pc: f32,
}

@group(0) @binding(0) var<storage, read> p: Params;
@group(0) @binding(1) var<storage, read> guida: array<f32>;
@group(0) @binding(2) var<storage, read> ingresso: array<f32>;
@group(0) @binding(3) var<storage, read_write> uscita: array<f32>;

fn nullo(v: f32) -> bool { return abs(v) < 1e-6; }
fn cbrt(x: f32) -> f32 { return select(0.0, sign(x) * pow(abs(x), 1.0 / 3.0), x != 0.0); }
fn lisciata(e0: f32, e1: f32, v: f32) -> f32 {
    let x = clamp((v - e0) / max(e1 - e0, 1e-4), 0.0, 1.0);
    return x * x * (3.0 - 2.0 * x);
}
fn estremi(c: vec3f) -> vec2f { return vec2f(min(c.x, min(c.y, c.z)), max(c.x, max(c.y, c.z))); }

// ---- colore.rs ----

fn srgb_lineare_a_oklab(rgb: vec3f) -> vec3f {
    let lms = vec3f(
        dot(vec3f(0.41222146, 0.53633255, 0.05144599), rgb),
        dot(vec3f(0.2119035, 0.6806995, 0.10739696), rgb),
        dot(vec3f(0.08830246, 0.28171885, 0.6299787), rgb));
    let r = vec3f(cbrt(lms.x), cbrt(lms.y), cbrt(lms.z));
    return vec3f(
        dot(vec3f(0.21045426, 0.7936178, -0.00407205), r),
        dot(vec3f(1.9779985, -2.4285922, 0.4505937), r),
        dot(vec3f(0.02590404, 0.78277177, -0.80867577), r));
}

fn oklab_a_srgb_lineare(lab: vec3f) -> vec3f {
    let r = vec3f(
        dot(vec3f(1.0, 0.39633778, 0.21580376), lab),
        dot(vec3f(1.0, -0.10556135, -0.06385417), lab),
        dot(vec3f(1.0, -0.08948418, -1.2914855), lab));
    let c = r * r * r;
    return vec3f(
        dot(vec3f(4.0767417, -3.3077116, 0.23096994), c),
        dot(vec3f(-1.268438, 2.6097574, -0.3413194), c),
        dot(vec3f(-0.00419609, -0.7034186, 1.7076147), c));
}

fn rec2020_a_oklab(rgb: vec3f) -> vec3f { return srgb_lineare_a_oklab(mv(M_REC2020_A_SRGB, rgb)); }
fn rec2020_da_oklab(lab: vec3f) -> vec3f { return mv(M_SRGB_A_REC2020, oklab_a_srgb_lineare(lab)); }
fn non_negativo(c: vec3f) -> bool { return c.x >= -1e-7 && c.y >= -1e-7 && c.z >= -1e-7; }

fn croma_morbido(richiesto: f32, confine: f32) -> f32 {
    if confine <= 1e-8 { return 0.0; }
    let croma = max(richiesto, 0.0);
    let gomito = confine * 0.90;
    if croma <= gomito { return croma; }
    let tratto = max(confine - gomito, 1e-8);
    return min(gomito + tratto * (1.0 - exp(-(croma - gomito) / tratto)), confine * 0.99995);
}

fn confine_rec2020(luminosita: f32, tinta: vec2f, richiesto: f32) -> f32 {
    var basso = 0.0;
    var alto = max(richiesto, 0.04);
    for (var i = 0; i < 8; i++) {
        if non_negativo(rec2020_da_oklab(vec3f(max(luminosita, 0.0), tinta * alto))) {
            basso = alto;
            alto *= 2.0;
        }
    }
    for (var i = 0; i < 11; i++) {
        let medio = 0.5 * (basso + alto);
        if non_negativo(rec2020_da_oklab(vec3f(max(luminosita, 0.0), tinta * medio))) {
            basso = medio;
        } else {
            alto = medio;
        }
    }
    return basso;
}

fn da_oklab_non_negativo(luminosita: f32, tinta: vec2f, richiesto: f32) -> vec3f {
    let l = max(luminosita, 0.0);
    let lunghezza = length(tinta);
    if richiesto <= 1e-9 || lunghezza <= 1e-9 { return rec2020_da_oklab(vec3f(l, 0.0, 0.0)); }
    let d = tinta / lunghezza;
    let candidato = rec2020_da_oklab(vec3f(l, d * richiesto));
    let sonda = rec2020_da_oklab(vec3f(l, d * (richiesto / 0.90)));
    if non_negativo(candidato) && non_negativo(sonda) { return candidato; }
    let confine = confine_rec2020(l, d, richiesto);
    return rec2020_da_oklab(vec3f(l, d * croma_morbido(richiesto, confine)));
}

fn comprimi_gamut_rec2020(rgb: vec3f) -> vec3f {
    let lab = rec2020_a_oklab(rgb);
    let croma = length(lab.yz);
    if croma <= 1e-9 { return rec2020_da_oklab(vec3f(max(lab.x, 0.0), 0.0, 0.0)); }
    let l = max(lab.x, 0.0);
    let t = lab.yz / croma;
    let sonda = rec2020_da_oklab(vec3f(l, t * (croma / 0.90)));
    if lab.x >= 0.0 && non_negativo(rgb) && non_negativo(sonda) { return rgb; }
    return da_oklab_non_negativo(l, t, croma);
}

// ---- regolazioni.rs ----

fn controllo_percettivo(valore: f32) -> f32 {
    let n = clamp(valore / 100.0, -1.0, 1.0);
    let m = abs(n);
    return sign(n) * (0.78 * m + 0.22 * m * m);
}

fn bilanciamento(rgb: vec3f, temperatura: f32, tinta: f32) -> vec3f {
    let t = clamp(temperatura / 100.0, -1.0, 1.0);
    let n = clamp(tinta / 100.0, -1.0, 1.0);
    if nullo(t) && nullo(n) { return rgb; }
    let g = exp2(vec3f(0.22 * t + 0.08 * n, -0.24 * n, -0.34 * t + 0.08 * n));
    let bianco = mv(M_BRADFORD_A_XYZ, mv(M_XYZ_A_BRADFORD, D65_XYZ) * g);
    let normalizzazione = 1.0 / max(bianco.y, 1e-6);
    let adattato = mv(M_BRADFORD_A_XYZ, mv(M_XYZ_A_BRADFORD, mv(M_REC2020_A_XYZ, rgb)) * g);
    return mv(M_XYZ_A_REC2020, adattato) * normalizzazione;
}

fn distanza_tinta(a: f32, b: f32) -> f32 {
    let d = abs(a - b);
    return min(d, 1.0 - d);
}

fn saturazione_e_vividezza(rgb: vec3f, saturazione: f32, vividezza: f32) -> vec3f {
    var sat = 0.0;
    if !nullo(saturazione) { sat = controllo_percettivo(saturazione); }
    var viv = 0.0;
    if !nullo(vividezza) { viv = controllo_percettivo(vividezza); }
    if nullo(sat) && nullo(viv) { return rgb; }
    let lab = rec2020_a_oklab(rgb);
    let croma = length(lab.yz);
    if croma < 1e-9 { return rgb; }
    let tinta = fract(atan2(lab.z, lab.y) / (2.0 * PI) + 1.0);
    let protezione_pelle = 1.0 - smoothstep(0.032, 0.145, distanza_tinta(tinta, 0.12));
    let croma_relativo = croma / max(0.030 + 0.40 * max(lab.x, 0.0), 0.045);
    let contenuto = clamp(croma_relativo, 0.0, 1.0);

    var fattore_sat: f32;
    if sat > 0.0 { fattore_sat = exp2(sat * AUMENTO_CROMA); } else { fattore_sat = max(1.0 + sat, 0.0); }
    var fattore_viv: f32;
    if viv >= 0.0 {
        let spento = 1.0 - smoothstep(0.08, 0.50, croma_relativo);
        let guardia_neutri = smoothstep(0.0025, 0.014, croma);
        let guardia_toni = smoothstep(0.018, 0.13, max(lab.x, 0.0)) * (1.0 - 0.18 * smoothstep(0.92, 1.28, lab.x));
        let peso = spento * guardia_neutri * guardia_toni * (1.0 - 0.46 * protezione_pelle);
        fattore_viv = exp2(viv * peso * AUMENTO_CROMA);
    } else {
        let mix_ = 0.90 + (0.97 - 0.90) * pow(contenuto, 0.68);
        fattore_viv = max(1.0 - (-viv) * mix_, 0.0);
    }
    let f = fattore_sat * fattore_viv;
    return comprimi_gamut_rec2020(mv(M_SRGB_A_REC2020, oklab_a_srgb_lineare(vec3f(lab.x, lab.yz * f))));
}

// ---- toni.rs ----

fn luminanza(rgb: vec3f) -> f32 { return max(dot(rgb, LUMA), 1e-6); }

fn guida_ev(x: u32, y: u32) -> f32 {
    let fx = (f32(x) + 0.5) / 4.0 - 0.5;
    let fy = (f32(y) + 0.5) / 4.0 - 0.5;
    let bx = floor(fx);
    let by = floor(fy);
    let tx = fx - bx;
    let ty = fy - by;
    let cmax = vec2i(i32(p.celle_l) - 1, i32(p.celle_a) - 1);
    let x0 = clamp(i32(bx), 0, cmax.x);
    let x1 = clamp(i32(bx) + 1, 0, cmax.x);
    let y0 = clamp(i32(by), 0, cmax.y);
    let y1 = clamp(i32(by) + 1, 0, cmax.y);
    let l = i32(p.celle_l);
    let sopra = guida[y0 * l + x0] * (1.0 - tx) + guida[y0 * l + x1] * tx;
    let sotto = guida[y1 * l + x0] * (1.0 - tx) + guida[y1 * l + x1] * tx;
    return sopra * (1.0 - ty) + sotto * ty;
}

fn controllo_basso(valore: f32) -> f32 {
    let n = clamp(valore / 100.0, -1.0, 1.0);
    let m = abs(n);
    return sign(n) * m * (1.45 - 0.45 * m);
}

fn luci_e_ombre(rgb: vec3f, ev_guida: f32) -> vec3f {
    if nullo(p.alte_luci) && nullo(p.ombre) { return rgb; }
    let alte = clamp(p.alte_luci / 100.0, -1.0, 1.0);
    let ombre = controllo_basso(p.ombre);
    let ev_pixel = clamp(log2(luminanza(rgb) / GRIGIO), EV_MIN, EV_MAX);
    let scarto = abs(ev_pixel - ev_guida);
    let guida_limitata = ev_pixel + clamp(ev_guida - ev_pixel, -1.25, 0.75);
    let peso = 0.42 + (0.22 - 0.42) * smoothstep(0.50, 3.00, scarto);
    let ev_basso = ev_pixel + (guida_limitata - ev_pixel) * peso;
    let maschera_ombre = 1.0 - lisciata(p.p05 - 0.90, p.p50 + 1.35, ev_basso);
    var ev_ombre = 0.0;
    if !nullo(ombre) {
        let limite = 0.64 * max(p.p50 + 1.35 - (p.p05 - 0.90), 0.25);
        ev_ombre = sign(ombre) * min(abs(ombre) * 2.20, limite) * maschera_ombre;
    }
    let maschera_luci = lisciata(p.p50 - 0.60, p.p95 + 0.45, ev_guida);
    var ev_luci = alte * 1.00 * maschera_luci;
    if alte < 0.0 { ev_luci = alte * 1.35 * maschera_luci; }
    return rgb * exp2(clamp(ev_ombre + ev_luci, -6.5, 6.5));
}

fn blocca_tinta(rgb: vec3f, r: vec2f, nuovo: vec2f) -> vec3f {
    let estensione = r.y - r.x;
    if estensione <= 0.0 { return vec3f(nuovo.y); }
    return vec3f(nuovo.x) + (rgb - vec3f(r.x)) / estensione * (nuovo.y - nuovo.x);
}

fn guadagno_contrasto(l: f32, q: f32) -> f32 {
    let ev = log2(l / GRIGIO);
    let relativo = ev - (p.p50 + 0.12);
    let punta = 1.0 - exp2(-max(-relativo, 0.0) / 1.65);
    let spalla = 1.0 - exp2(-max(relativo, 0.0) / 1.85);
    var fine_punta = 1.70;
    var fine_spalla = 0.95;
    if q >= 0.0 { fine_punta = 5.80; fine_spalla = 0.85; }
    let regolato = ev + q * (spalla * fine_spalla - punta * fine_punta);
    return clamp(GRIGIO * exp2(regolato) / l, 0.0, 64.0);
}

fn contrasto(rgb: vec3f) -> vec3f {
    let q = clamp(p.contrasto / 100.0, -1.0, 1.0);
    if nullo(q) { return rgb; }
    let e = estremi(rgb);
    return blocca_tinta(rgb, e, vec2f(e.x * guadagno_contrasto(max(e.x, 1e-6), q), e.y * guadagno_contrasto(max(e.y, 1e-6), q)));
}

fn guadagno_neri(l: f32, quantita: f32) -> f32 {
    if quantita >= 0.0 {
        let riparo = 1.0 - lisciata(0.35, 1.0, l);
        if riparo <= 0.0 { return 1.0; }
        return exp2(quantita * 1.75 * exp2(-l / 0.035) * riparo);
    }
    var codificato = 0.0;
    if l > 0.0 { codificato = pow(l, 1.0 / 2.4); }
    let fine = pow(0.9, 1.0 / 2.4);
    if codificato >= fine { return 1.0; }
    let sotto = fine - codificato;
    let rampa = sotto * sotto / (sotto + 0.05 * fine);
    let punta = 0.80 * codificato;
    let linea = 0.20 * rampa;
    let scurimento = 0.80 * linea / length(vec2f(punta, linea));
    return pow(1.0 + quantita * scurimento, 2.4);
}

fn punto_nero(rgb: vec3f) -> vec3f {
    let q = controllo_basso(p.punto_nero);
    if nullo(q) { return rgb; }
    let e = estremi(rgb);
    return blocca_tinta(rgb, e, vec2f(e.x * guadagno_neri(max(e.x, 0.0), q), e.y * guadagno_neri(max(e.y, 0.0), q)));
}

fn chiarezza(relativa: f32) -> f32 {
    if relativa <= 216.0 / 24389.0 { return relativa * (24389.0 / 27.0) / 100.0; }
    return (116.0 * cbrt(relativa) - 16.0) / 100.0;
}

fn luminanza_da_chiarezza(c: f32) -> f32 {
    if c <= 0.08 { return c * 100.0 * (27.0 / 24389.0); }
    let r = (100.0 * c + 16.0) / 116.0;
    return r * r * r;
}

fn luminosita(rgb: vec3f) -> vec3f {
    let q = clamp(p.luminosita / 100.0, -3.0, 3.0);
    if abs(q) < 1e-7 { return rgb; }
    let l = dot(rgb, LUMA);
    if l <= 0.0 || l >= 1.0 { return rgb; }
    let c = chiarezza(l);
    let k = exp2(-1.22 * q);
    let l_nuova = luminanza_da_chiarezza(c / (c + (1.0 - c) * k));
    let scalato = rgb * (l_nuova / l);
    if l_nuova <= l { return scalato; }
    let margine = 1.0 - l_nuova;
    if margine <= 1e-6 { return vec3f(l_nuova); }
    let massimo = max(scalato.x, max(scalato.y, scalato.z));
    let quota = (massimo - l_nuova) / margine;
    let prima = (max(rgb.x, max(rgb.y, rgb.z)) - l) / (1.0 - l);
    let ginocchio = max(0.8, prima);
    if quota <= ginocchio { return scalato; }
    let spazio = max(1.0 - ginocchio, 1e-6);
    let oltre = (quota - ginocchio) / spazio;
    let compressa = ginocchio + spazio * oltre / (1.0 + oltre);
    return vec3f(l_nuova) + (scalato - vec3f(l_nuova)) * (compressa / quota);
}

// ---- vista.rs: la sigmoide di darktable per i RAW, scena → schermo ----

fn canale_sigmoide(x: f32) -> f32 {
    let film = pow(p.s_nebbia + max(x, 0.0), p.s_pf);
    return p.s_bianco * pow(1.0 / (1.0 + p.s_ec / film), p.s_pc);
}

// i canali stanno in array, non in vec3f: scrivere un vettore con un indice variabile non si compila con FXC (Windows)
alias Tre = array<f32, 3>;

// il posto di `i` nell'ordine decrescente, a parità l'indice più basso prima (come l'ordinamento stabile su CPU)
fn rango(q: Tre, i: u32) -> u32 {
    var r = 0u;
    for (var j = 0u; j < 3u; j++) {
        if j != i && (q[j] > q[i] || (q[j] == q[i] && j < i)) { r++; }
    }
    return r;
}

fn vista_sigmoide(c: vec3f) -> vec3f {
    // i negativi si portano verso il grigio finché sono a zero
    let media = max((c.x + c.y + c.z) / 3.0, 0.0);
    let minimo = min(c.x, min(c.y, c.z));
    var k = 1.0;
    if minimo < 0.0 { k = -media / (minimo - media); }
    let qv = vec3f(media) + k * (c - vec3f(media));
    let q = Tre(qv.x, qv.y, qv.z);
    let pc = Tre(canale_sigmoide(qv.x), canale_sigmoide(qv.y), canale_sigmoide(qv.z));
    // tinta conservata al 100 %
    var ordine = array<u32, 3>(0u, 0u, 0u);
    for (var i = 0u; i < 3u; i++) { ordine[rango(q, i)] = i; }
    let mx = ordine[0]; let md = ordine[1]; let mn = ordine[2];
    let croma = q[mx] - q[mn];
    var scala_mid = 0.0;
    if croma != 0.0 { scala_mid = (q[md] - q[mn]) / croma; }
    let mid_tinta = pc[mn] + (pc[mx] - pc[mn]) * scala_mid;
    let energia_canale = pc[0] + pc[1] + pc[2];
    let energia_tinta = pc[mn] + mid_tinta + pc[mx];
    let somma = q[mn] + q[md];
    var fusione = 0.0;
    if somma != 0.0 { fusione = 2.0 * q[mn] / somma; }
    let energia = fusione * energia_canale + (1.0 - fusione) * energia_tinta;
    var o = Tre(0.0, 0.0, 0.0);
    if mid_tinta <= pc[md] {
        let m = (scala_mid * pc[mx] + (1.0 - scala_mid) * (energia - pc[mx])) / (1.0 + (1.0 - scala_mid));
        o[mn] = energia - pc[mx] - m;
        o[md] = m;
        o[mx] = pc[mx];
    } else {
        let m = (pc[mn] * (1.0 - scala_mid) + scala_mid * (energia - pc[mn])) / (1.0 + scala_mid);
        o[mn] = pc[mn];
        o[md] = m;
        o[mx] = energia - pc[mn] - m;
    }
    return vec3f(o[0], o[1], o[2]);
}

// Un pixel in Rec. 2020 lineare, come `Regolazioni::applica`; lo usa anche la composizione dei livelli.
fn regola(ingresso_rgb: vec3f, x: u32, y: u32) -> vec3f {
    var rgb = bilanciamento(ingresso_rgb, p.temperatura, p.tinta);
    rgb = rgb * exp2(p.esposizione);
    if p.con_analisi != 0u {
        rgb = luci_e_ombre(rgb, guida_ev(x, y) + p.esposizione_limitata);
        rgb = contrasto(rgb);
    }
    rgb = saturazione_e_vividezza(rgb, p.saturazione, p.vividezza);
    return luminosita(punto_nero(rgb));
}

@compute @workgroup_size(8, 8, 1)
fn sviluppa(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= p.larghezza || id.y >= p.righe { return; }
    let i = (id.y * p.larghezza + id.x) * 3u;
    var rgb = regola(vec3f(ingresso[i], ingresso[i + 1u], ingresso[i + 2u]), id.x, p.y0 + id.y);
    // la vista vale solo per lo schermo: la composizione dei livelli resta in scena lineare
    if p.vista == 1u { rgb = vista_sigmoide(rgb); }
    uscita[i] = rgb.x;
    uscita[i + 1u] = rgb.y;
    uscita[i + 2u] = rgb.z;
}
