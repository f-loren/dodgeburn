//! Toni della v0.1 (SPEC §3.2, blocco «Luce»): alte luci, ombre, contrasto, punto nero e luminosità.
//! Riferimento su CPU portato da CalibRaw (Duecki1/CalibRaw, commit 52a00b1, GPL 3 o successiva):
//! `tone_analysis.wgsl` e `tonemap.wgsl`. Lo shader dovrà darne lo stesso (prova di parità, C3).
//!
//! Alte luci e ombre non sono puntuali: leggono statistiche della foto. `analizza` le misura una volta
//! (percentili del livello di luce in EV e una «guida» a celle di 4 px, sfocata senza attraversare i
//! contorni); poi ogni pixel ne usa il valore bilineare. Contrasto, alte luci e ombre lavorano in Rec. 2020
//! lineare di scena, punto nero e luminosità sul display. Per JPEG e PNG la vista è «passthrough»
//! (proposta in attesa del sì): il bianco del display è 1,0.

use crate::colore::{Rgb, smoothstep};

const GRIGIO: f32 = 0.1845;
const EV_MIN: f32 = -16.0;
const EV_MAX: f32 = 12.0;
const BIN: usize = 256;
/// Lato delle celle della guida, in pixel (TONE_GUIDE_CELL_SIZE di CalibRaw).
const CELLA: usize = 4;
/// Raggio della sfocatura della guida, in celle, a 1080 px di lato corto (TONE_GUIDE_RADIUS_CELLS).
const RAGGIO_CELLE: f32 = 5.0;
const RAGGIO_MAX: i32 = 16;
const LUMA: Rgb = [0.262_700_2, 0.677_998_1, 0.059_301_7];

fn luminanza(rgb: Rgb) -> f32 {
    (rgb[0] * LUMA[0] + rgb[1] * LUMA[1] + rgb[2] * LUMA[2]).max(1e-6)
}

/// Livello di luce di un pixel in stop rispetto al grigio medio. I negativi si portano a zero.
fn ev_del_pixel(p: &[f32]) -> f32 {
    let l = luminanza([p[0].max(0.0), p[1].max(0.0), p[2].max(0.0)]);
    (l / GRIGIO).log2().clamp(EV_MIN, EV_MAX)
}

fn lisciata(e0: f32, e1: f32, v: f32) -> f32 {
    let x = ((v - e0) / (e1 - e0).max(1e-4)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Percentili del livello di luce, in stop: 0,5%, 5%, 50%, 95%, 99,5%.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Percentili {
    pub p005: f32,
    pub p05: f32,
    pub p50: f32,
    pub p95: f32,
    pub p995: f32,
}

/// Ciò che i toni leggono della foto, misurato prima dell'esposizione.
pub struct Analisi {
    percentili: Percentili,
    guida: Vec<f32>,
    celle: (usize, usize),
}

fn raggio_guida(larghezza: usize, altezza: usize) -> f32 {
    // lo stesso tratto di foto a ogni risoluzione: la scala segue il lato corto
    (RAGGIO_CELLE * (larghezza.min(altezza) as f32 / 1080.0).clamp(0.55, 3.0))
        .clamp(1.0, RAGGIO_MAX as f32)
}

/// Una passata di sfocatura che tiene i contorni: peso spaziale per peso di somiglianza.
fn sfuma(guida: &[f32], (w, h): (usize, usize), raggio: f32, verticale: bool) -> Vec<f32> {
    let sigma = raggio * 0.65;
    let punti = raggio.ceil() as i32;
    let (n, passo) = if verticale { (h, w) } else { (w, 1) };
    let mut fuori = vec![0.0; guida.len()];
    for (i, f) in fuori.iter_mut().enumerate() {
        let c = if verticale { i / w } else { i % w };
        let centro = guida[i];
        let (mut somma, mut peso) = (0.0, 0.0);
        for d in -punti..=punti {
            let q = (c as i32 + d).clamp(0, n as i32 - 1) as usize;
            let v = guida[i - c * passo + q * passo];
            let bordo = (raggio + 1.0 - d.abs() as f32).clamp(0.0, 1.0);
            let w_sp = bordo * (-0.5 * (d * d) as f32 / (sigma * sigma)).exp();
            let w_pk = (-1.35 * (v - centro).abs()).exp();
            somma += v * w_sp * w_pk;
            peso += w_sp * w_pk;
        }
        *f = somma / peso.max(1e-6);
    }
    fuori
}

/// Misura percentili e guida di una foto in Rec. 2020 lineare, prima di bianco ed esposizione.
pub fn analizza(rgb: &[f32], larghezza: usize, altezza: usize) -> Analisi {
    let mut istogramma = [0u32; BIN];
    let celle = (larghezza.div_ceil(CELLA), altezza.div_ceil(CELLA));
    let mut guida = vec![0.0; celle.0 * celle.1];
    for (cy, riga) in guida.chunks_mut(celle.0).enumerate() {
        for (cx, g) in riga.iter_mut().enumerate() {
            let (mut somma, mut n) = (0.0, 0.0);
            let mut luminose = [EV_MIN; 4];
            for y in cy * CELLA..((cy + 1) * CELLA).min(altezza) {
                for x in cx * CELLA..((cx + 1) * CELLA).min(larghezza) {
                    let ev = ev_del_pixel(&rgb[(y * larghezza + x) * 3..]);
                    let b = (((ev - EV_MIN) / (EV_MAX - EV_MIN)).clamp(0.0, 0.999_999) * BIN as f32)
                        as usize;
                    istogramma[b.min(BIN - 1)] += 1;
                    somma += ev;
                    n += 1.0;
                    // le quattro più luminose, in ordine decrescente
                    if let Some(i) = luminose.iter().position(|&l| ev > l) {
                        luminose[i..].rotate_right(1);
                        luminose[i] = ev;
                    }
                }
            }
            let k = (n as usize).min(4);
            let robusta = luminose[..k].iter().sum::<f32>() / k.max(1) as f32;
            *g = (somma / f32::max(n, 1.0)).max(robusta - 1.5);
        }
    }
    let raggio = raggio_guida(larghezza, altezza);
    let guida = sfuma(&sfuma(&guida, celle, raggio, false), celle, raggio, true);

    let totale: u32 = istogramma.iter().sum();
    let percentile = |quota: f32, vuoto: f32| {
        let obiettivo = ((totale as f32 * quota).ceil() as u32).max(1);
        let mut somma = 0;
        for (i, &c) in istogramma.iter().enumerate() {
            somma += c;
            if somma >= obiettivo {
                return EV_MIN + (i as f32 + 0.5) * (EV_MAX - EV_MIN) / BIN as f32;
            }
        }
        vuoto
    };
    let percentili = if totale == 0 {
        Percentili {
            p005: -8.0,
            p05: -5.0,
            p50: 0.0,
            p95: 2.5,
            p995: 4.0,
        }
    } else {
        Percentili {
            p005: percentile(0.005, EV_MIN),
            p05: percentile(0.05, EV_MIN),
            p50: percentile(0.50, 0.0),
            p95: percentile(0.95, EV_MAX),
            p995: percentile(0.995, EV_MAX),
        }
    };
    Analisi {
        percentili,
        guida,
        celle,
    }
}

impl Analisi {
    /// Le celle della guida, riga dopo riga, e quante sono (larghezza, altezza): per caricarle sulla GPU.
    pub fn celle(&self) -> (&[f32], (usize, usize)) {
        (&self.guida, self.celle)
    }

    /// Percentili spostati dell'esposizione dell'utente (in stop, entro ±5 come in CalibRaw).
    pub fn percentili(&self, esposizione: f32) -> Percentili {
        let o = esposizione.clamp(-5.0, 5.0);
        let p = self.percentili;
        Percentili {
            p005: p.p005 + o,
            p05: p.p05 + o,
            p50: p.p50 + o,
            p95: p.p95 + o,
            p995: p.p995 + o,
        }
    }

    /// Livello di luce della guida nel pixel (x, y), interpolato fra le celle; senza esposizione.
    pub fn guida(&self, x: usize, y: usize) -> f32 {
        let (cw, ch) = self.celle;
        let fx = (x as f32 + 0.5) / CELLA as f32 - 0.5;
        let fy = (y as f32 + 0.5) / CELLA as f32 - 0.5;
        let (bx, by) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - bx, fy - by);
        let cella = |dx: i32, dy: i32| {
            let cx = (bx as i32 + dx).clamp(0, cw as i32 - 1) as usize;
            let cy = (by as i32 + dy).clamp(0, ch as i32 - 1) as usize;
            self.guida[cy * cw + cx]
        };
        let sopra = cella(0, 0) * (1.0 - tx) + cella(1, 0) * tx;
        let sotto = cella(0, 1) * (1.0 - tx) + cella(1, 1) * tx;
        sopra * (1.0 - ty) + sotto * ty
    }
}

/// Curva dei cursori di ombre e punto nero: più energica vicino allo zero.
fn controllo_basso(valore: f32) -> f32 {
    let n = (valore / 100.0).clamp(-1.0, 1.0);
    let m = n.abs();
    n.signum() * m * (1.45 - 0.45 * m)
}

/// Un cursore fermo non cambia niente (e `signum(0)` non è 0): lo si dice prima.
pub fn fermo(valore: f32) -> bool {
    valore.abs() < 1e-6
}

/// Il guadagno in stop di alte luci e ombre nel pixel.
/// `ev_guida` e `p` includono già l'esposizione; `rgb` è il pixel già esposto.
pub fn luci_e_ombre(rgb: Rgb, alte_luci: f32, ombre: f32, ev_guida: f32, p: &Percentili) -> Rgb {
    if fermo(alte_luci) && fermo(ombre) {
        return rgb;
    }
    let alte = (alte_luci / 100.0).clamp(-1.0, 1.0);
    let ombre = controllo_basso(ombre);

    // la luce di riferimento del pixel: quella sua, tirata verso la guida di un tratto limitato
    let ev_pixel = (luminanza(rgb) / GRIGIO).log2().clamp(EV_MIN, EV_MAX);
    let scarto = (ev_pixel - ev_guida).abs();
    let guida_limitata = ev_pixel + (ev_guida - ev_pixel).clamp(-1.25, 0.75);
    let peso = 0.42 + (0.22 - 0.42) * smoothstep(0.50, 3.00, scarto);
    let ev_basso = ev_pixel + (guida_limitata - ev_pixel) * peso;

    let maschera_ombre = 1.0 - lisciata(p.p05 - 0.90, p.p50 + 1.35, ev_basso);
    let ev_ombre = if fermo(ombre) {
        0.0
    } else {
        // il limite tiene la curva crescente anche quando i percentili sono vicini
        let limite = 0.64 * (p.p50 + 1.35 - (p.p05 - 0.90)).max(0.25);
        ombre.signum() * (ombre.abs() * 2.20).min(limite) * maschera_ombre
    };
    // le alte luci spariscono sotto la mediana: le ombre profonde restano dove sono
    let maschera_luci = lisciata(p.p50 - 0.60, p.p95 + 0.45, ev_guida);
    let ev_luci = alte * if alte >= 0.0 { 1.00 } else { 1.35 } * maschera_luci;
    let g = (ev_ombre + ev_luci).clamp(-6.5, 6.5).exp2();
    rgb.map(|c| c * g)
}

fn estremi(rgb: Rgb) -> (f32, f32) {
    (
        rgb[0].min(rgb[1]).min(rgb[2]),
        rgb[0].max(rgb[1]).max(rgb[2]),
    )
}

/// Il canale più grande e il più piccolo prendono i valori nuovi, il terzo segue la sua posizione
/// fra i due: la tinta non cambia (DNG SDK, RefBaselineRGBTone). Un grigio prende un solo valore.
fn blocca_tinta(rgb: Rgb, (min, max): (f32, f32), (nuovo_min, nuovo_max): (f32, f32)) -> Rgb {
    let estensione = max - min;
    if estensione <= 0.0 {
        return [nuovo_max; 3];
    }
    rgb.map(|c| nuovo_min + (c - min) / estensione * (nuovo_max - nuovo_min))
}

/// Contrasto, da −100 a 100: curva in stop attorno alla mediana, che protegge ombre e luci.
/// `p50` è la mediana già esposta.
pub fn contrasto(rgb: Rgb, valore: f32, p50: f32) -> Rgb {
    let q = (valore / 100.0).clamp(-1.0, 1.0);
    if fermo(q) {
        return rgb;
    }
    let guadagno = |l: f32| {
        let ev = (l / GRIGIO).log2();
        let relativo = ev - (p50 + 0.12);
        let punta = 1.0 - (-(-relativo).max(0.0) / 1.65).exp2();
        let spalla = 1.0 - (-relativo.max(0.0) / 1.85).exp2();
        let (fine_punta, fine_spalla) = if q >= 0.0 { (5.80, 0.85) } else { (1.70, 0.95) };
        let regolato = ev + q * (spalla * fine_spalla - punta * fine_punta);
        (GRIGIO * regolato.exp2() / l).clamp(0.0, 64.0)
    };
    let (min, max) = estremi(rgb);
    let (g_min, g_max) = (guadagno(min.max(1e-6)), guadagno(max.max(1e-6)));
    blocca_tinta(rgb, (min, max), (min * g_min, max * g_max))
}

const NERI_SOLLEVA_EV: f32 = 1.75;
const NERI_SOLLEVA_CALO: f32 = 0.035;
const NERI_GAMMA: f32 = 2.4;
const NERI_FINE: f32 = 0.9;
const NERI_FRAZIONE: f32 = 0.80;
const NERI_STIRO: f32 = 0.20;
const NERI_GIUNTA: f32 = 0.05;

/// Guadagno del punto nero a un livello di display `l` ≥ 0; `quantita` va da −1 a 1.
fn guadagno_neri(l: f32, quantita: f32) -> f32 {
    if quantita >= 0.0 {
        let riparo = 1.0 - lisciata(0.35, 1.0, l);
        if riparo <= 0.0 {
            return 1.0;
        }
        return (quantita * NERI_SOLLEVA_EV * (-l / NERI_SOLLEVA_CALO).exp2() * riparo).exp2();
    }
    let codificato = if l > 0.0 {
        l.powf(1.0 / NERI_GAMMA)
    } else {
        0.0
    };
    let fine = NERI_FINE.powf(1.0 / NERI_GAMMA);
    if codificato >= fine {
        return 1.0;
    }
    let sotto = fine - codificato;
    let rampa = sotto * sotto / (sotto + NERI_GIUNTA * fine);
    let punta = NERI_FRAZIONE * codificato;
    let linea = NERI_STIRO * rampa;
    let scurimento = NERI_FRAZIONE * linea / punta.hypot(linea);
    (1.0 + quantita * scurimento).powf(NERI_GAMMA)
}

/// Punto nero, da −100 a 100, su Rec. 2020 lineare del display.
pub fn punto_nero(rgb: Rgb, valore: f32) -> Rgb {
    let q = controllo_basso(valore);
    if fermo(q) {
        return rgb;
    }
    let (min, max) = estremi(rgb);
    blocca_tinta(
        rgb,
        (min, max),
        (
            min * guadagno_neri(min.max(0.0), q),
            max * guadagno_neri(max.max(0.0), q),
        ),
    )
}

const LUMINOSITA_FORZA: f32 = 1.22;
const LUMINOSITA_LIMITE: f32 = 3.0;
/// Quota di margine verso il bianco oltre la quale l'estensione del colore si comprime.
const LUMINOSITA_GINOCCHIO: f32 = 0.8;

/// Chiarezza CIE L*/100 di una luminanza relativa al bianco, in [0, 1].
fn chiarezza(relativa: f32) -> f32 {
    if relativa <= 216.0 / 24389.0 {
        return relativa * (24389.0 / 27.0) / 100.0;
    }
    (116.0 * relativa.cbrt() - 16.0) / 100.0
}

fn luminanza_da_chiarezza(c: f32) -> f32 {
    if c <= 0.08 {
        return c * 100.0 * (27.0 / 24389.0);
    }
    let r = (100.0 * c + 16.0) / 116.0;
    r * r * r
}

/// Luminosità, da −100 a 100: alza o abbassa i mezzitoni del display tenendo fermi il nero e il bianco
/// (1,0, il bianco del display). Moltiplica le probabilità L/(1−L) della chiarezza per 1/k.
pub fn luminosita(rgb: Rgb, valore: f32) -> Rgb {
    let q = (valore / 100.0).clamp(-LUMINOSITA_LIMITE, LUMINOSITA_LIMITE);
    if q.abs() < 1e-7 {
        return rgb;
    }
    const BIANCO: f32 = 1.0;
    let l = rgb[0] * LUMA[0] + rgb[1] * LUMA[1] + rgb[2] * LUMA[2];
    if l <= 0.0 || l >= BIANCO {
        return rgb;
    }
    let c = chiarezza(l / BIANCO);
    let k = (-LUMINOSITA_FORZA * q).exp2();
    let l_nuova = BIANCO * luminanza_da_chiarezza(c / (c + (1.0 - c) * k));
    let scalato = rgb.map(|v| v * (l_nuova / l));
    if l_nuova <= l {
        return scalato;
    }
    // schiarendo, il canale più forte può superare il bianco: l'estensione si comprime con un ginocchio
    let margine = BIANCO - l_nuova;
    if margine <= 1e-6 * BIANCO {
        return [l_nuova; 3];
    }
    let massimo = scalato[0].max(scalato[1]).max(scalato[2]);
    let quota = (massimo - l_nuova) / margine;
    let prima = (rgb[0].max(rgb[1]).max(rgb[2]) - l) / (BIANCO - l);
    let ginocchio = LUMINOSITA_GINOCCHIO.max(prima);
    if quota <= ginocchio {
        return scalato;
    }
    let spazio = (1.0 - ginocchio).max(1e-6);
    let oltre = (quota - ginocchio) / spazio;
    let compressa = ginocchio + spazio * oltre / (1.0 + oltre);
    scalato.map(|v| l_nuova + (v - l_nuova) * (compressa / quota))
}

#[cfg(test)]
mod prove {
    use super::*;

    const ORIZZONTE: usize = 256;

    /// Sfumatura da −8 a +2 stop attorno al grigio medio, 256×16.
    fn sfumatura() -> (Vec<f32>, usize, usize) {
        let (w, h) = (ORIZZONTE, 16);
        let rgb = (0..w * h)
            .flat_map(|i| [GRIGIO * (-8.0 + 10.0 * (i % w) as f32 / (w - 1) as f32).exp2(); 3])
            .collect();
        (rgb, w, h)
    }

    fn ev(rgb: Rgb) -> f32 {
        (luminanza(rgb) / GRIGIO).log2()
    }

    fn grigio(l: f32) -> Rgb {
        [l; 3]
    }

    #[test]
    fn i_percentili_sono_in_ordine_e_la_mediana_sta_a_meta() {
        let (rgb, w, h) = sfumatura();
        let p = analizza(&rgb, w, h).percentili(0.0);
        assert!(
            p.p005 < p.p05 && p.p05 < p.p50 && p.p50 < p.p95 && p.p95 < p.p995,
            "{p:?}"
        );
        assert!((p.p50 - -3.0).abs() < 0.2, "{p:?}"); // la sfumatura va da −8 a +2: metà è −3
        // l'esposizione sposta tutti i percentili insieme
        let q = analizza(&rgb, w, h).percentili(1.5);
        assert!((q.p50 - p.p50 - 1.5).abs() < 1e-5);
    }

    #[test]
    fn la_guida_resta_vicina_al_livello_di_luce_e_non_attraversa_i_contorni() {
        let (rgb, w, h) = sfumatura();
        let a = analizza(&rgb, w, h);
        for x in [10, 100, 200] {
            let atteso = -8.0 + 10.0 * x as f32 / (w - 1) as f32;
            assert!(
                (a.guida(x, 8) - atteso).abs() < 1.0,
                "x {x}: {} contro {atteso}",
                a.guida(x, 8)
            );
        }
        // metà foto scura (−6 stop), metà chiara (+1): il bordo resta netto, la sfocatura non lo impasta
        let mut rgb = vec![0.0; 64 * 64 * 3];
        for (i, p) in rgb.chunks_exact_mut(3).enumerate() {
            p.fill(GRIGIO * if i % 64 < 32 { (-6.0f32).exp2() } else { 2.0 });
        }
        let a = analizza(&rgb, 64, 64);
        assert!((a.guida(8, 32) - -6.0).abs() < 0.3 && (a.guida(56, 32) - 1.0).abs() < 0.3);
    }

    #[test]
    fn tutto_fermo_non_cambia_nulla() {
        let p = Percentili {
            p005: -8.0,
            p05: -5.0,
            p50: -3.0,
            p95: 1.0,
            p995: 2.0,
        };
        let c = [0.3, 0.2, 0.1];
        assert_eq!(luci_e_ombre(c, 0.0, 0.0, -2.0, &p), c);
        assert_eq!(contrasto(c, 0.0, -3.0), c);
        assert_eq!(punto_nero(c, 0.0), c);
        assert_eq!(luminosita(c, 0.0), c);
    }

    /// Ogni cursore, anche al massimo, tiene la sfumatura crescente: niente inversioni di toni.
    #[test]
    fn nessun_cursore_inverte_i_toni() {
        let (rgb, w, h) = sfumatura();
        let a = analizza(&rgb, w, h);
        let p = a.percentili(0.0);
        for v in [-100.0, -50.0, 50.0, 100.0] {
            let uscite: [(&str, Vec<f32>); 5] = [
                (
                    "alte luci",
                    (0..w)
                        .map(|x| {
                            luminanza(luci_e_ombre(grigio(rgb[x * 3]), v, 0.0, a.guida(x, 8), &p))
                        })
                        .collect(),
                ),
                (
                    "ombre",
                    (0..w)
                        .map(|x| {
                            luminanza(luci_e_ombre(grigio(rgb[x * 3]), 0.0, v, a.guida(x, 8), &p))
                        })
                        .collect(),
                ),
                (
                    "contrasto",
                    (0..w)
                        .map(|x| luminanza(contrasto(grigio(rgb[x * 3]), v, p.p50)))
                        .collect(),
                ),
                (
                    "punto nero",
                    (0..w)
                        .map(|x| luminanza(punto_nero(grigio(rgb[x * 3]), v)))
                        .collect(),
                ),
                (
                    "luminosità",
                    (0..w)
                        .map(|x| luminanza(luminosita(grigio(rgb[x * 3]), v)))
                        .collect(),
                ),
            ];
            for (nome, u) in uscite {
                assert!(
                    u.windows(2).all(|c| c[1] >= c[0] * (1.0 - 1e-4)),
                    "{nome} a {v} inverte i toni"
                );
            }
        }
    }

    #[test]
    fn le_ombre_agiscono_sulle_ombre_e_le_alte_luci_sulle_luci() {
        let (rgb, w, h) = sfumatura();
        let a = analizza(&rgb, w, h);
        let p = a.percentili(0.0);
        let px = |x: usize| (grigio(rgb[x * 3]), a.guida(x, 8));
        let (scuro, g_scuro) = px(40);
        let (chiaro, g_chiaro) = px(235);
        let delta =
            |c: Rgb, g: f32, luci: f32, ombre: f32| ev(luci_e_ombre(c, luci, ombre, g, &p)) - ev(c);
        assert!(
            delta(scuro, g_scuro, 0.0, 100.0) > 0.8,
            "ombre +100 sul pixel scuro"
        );
        assert!(
            delta(chiaro, g_chiaro, 0.0, 100.0).abs() < 0.05,
            "ombre +100 sul pixel chiaro"
        );
        assert!(delta(scuro, g_scuro, 0.0, -100.0) < -0.5);
        assert!(
            delta(chiaro, g_chiaro, -100.0, 0.0) < -0.8,
            "luci −100 sul pixel chiaro"
        );
        assert!(
            delta(scuro, g_scuro, -100.0, 0.0).abs() < 0.05,
            "luci −100 sul pixel scuro"
        );
        assert!(delta(chiaro, g_chiaro, 100.0, 0.0) > 0.3);
    }

    #[test]
    fn luci_e_ombre_non_cambiano_la_tinta() {
        let p = Percentili {
            p005: -8.0,
            p05: -5.0,
            p50: -3.0,
            p95: 1.0,
            p995: 2.0,
        };
        let c = [0.2, 0.1, 0.05];
        let u = luci_e_ombre(c, 40.0, 60.0, -4.0, &p);
        assert!((u[0] / u[1] - 2.0).abs() < 1e-4 && (u[1] / u[2] - 2.0).abs() < 1e-4);
    }

    #[test]
    fn il_contrasto_scurisce_sotto_la_mediana_e_schiarisce_sopra() {
        let p50 = -3.0;
        let mediana = GRIGIO * (p50 + 0.12f32).exp2();
        assert!(
            ev(contrasto(grigio(mediana), 100.0, p50)) - ev(grigio(mediana)) < 1e-3,
            "il perno non si muove"
        );
        assert!(ev(contrasto(grigio(mediana / 8.0), 100.0, p50)) < ev(grigio(mediana / 8.0)) - 0.5);
        assert!(ev(contrasto(grigio(mediana * 4.0), 100.0, p50)) > ev(grigio(mediana * 4.0)) + 0.3);
        // con valore negativo succede il contrario
        assert!(ev(contrasto(grigio(mediana / 8.0), -100.0, p50)) > ev(grigio(mediana / 8.0)));
    }

    // I numeri che seguono sono quelli dichiarati nei commenti di CalibRaw a `display_blacks_gain`
    // e `apply_display_brightness_amount`: se non tornano, il porting è sbagliato.
    #[test]
    fn punto_nero_come_dichiarato_da_calibraw() {
        let su = |l: f32, v: f32| ev(punto_nero(grigio(l), v)) - ev(grigio(l));
        assert!(
            su(GRIGIO, 100.0).abs() < 0.07,
            "grigio medio a +100: {}",
            su(GRIGIO, 100.0)
        );
        assert!(
            (su(GRIGIO, -100.0) - -0.63).abs() < 0.08,
            "grigio medio a −100: {}",
            su(GRIGIO, -100.0)
        );
        assert!(
            (su(0.01, -100.0) - -3.5).abs() < 0.3,
            "Y 0,01 a −100: {}",
            su(0.01, -100.0)
        );
        assert!(su(0.001, 100.0) > 1.0, "solleva il nero a +100");
    }

    #[test]
    fn luminosita_come_dichiarata_da_calibraw() {
        let su = |l: f32, v: f32| ev(luminosita(grigio(l), v)) - ev(grigio(l));
        assert!(
            (su(GRIGIO, 100.0) - 1.14).abs() < 0.1,
            "L* 50 a +100: {}",
            su(GRIGIO, 100.0)
        );
        assert!((su(0.05, 100.0) - 1.6).abs() < 0.15);
        assert!((su(0.5, 100.0) - 0.5).abs() < 0.1);
        assert!((su(0.9, 100.0) - 0.1).abs() < 0.05);
        // −q inverte +q
        let c = luminosita(luminosita(grigio(0.3), 60.0), -60.0);
        assert!((c[0] - 0.3).abs() < 1e-4, "{c:?}");
        // il nero e il bianco restano dove sono, e un colore saturo non esce dal bianco
        assert_eq!(luminosita(grigio(0.0), 100.0), grigio(0.0));
        assert_eq!(luminosita(grigio(1.0), 100.0), grigio(1.0));
        let colorato = luminosita([0.9, 0.3, 0.05], 100.0);
        assert!(colorato.iter().all(|&v| v <= 1.0 + 1e-4), "{colorato:?}");
    }
}
