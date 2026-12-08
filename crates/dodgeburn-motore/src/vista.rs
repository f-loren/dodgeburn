//! Come la scena diventa schermo: JPEG e PNG vanno così come sono (R41, «passthrough»); i RAW passano da una
//! sigmoide, portata dal modulo `sigmoid` di darktable 5.6 (src/iop/sigmoid.c) con i suoi valori di serie:
//! contrasto 1,5, inclinazione 0, bianco 100 %, nero 0,0152 %, per canale, tinta conservata al 100 %, nessun
//! inset né rotazione delle primarie. Lavora in Rec. 2020 lineare, come il giudice (SPEC §4).

use crate::colore::Rgb;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Vista {
    #[default]
    Passthrough,
    Sigmoide,
}

impl Vista {
    /// Il colore della scena (Rec. 2020 lineare) come lo mostra lo schermo (stesso spazio, 0..1).
    pub fn applica(self, p: Rgb) -> Rgb {
        match self {
            Vista::Passthrough => p,
            Vista::Sigmoide => sigmoide().colore(p),
        }
    }
}

/// Per lo shader: 0 passthrough, 1 sigmoide, con i cinque parametri della curva (bianco, esposizione della carta,
/// nebbia, potenza del film, potenza della carta; zeri per il passthrough). Lo shader fa lo stesso calcolo di `applica`.
pub(crate) fn per_la_gpu(v: Vista) -> (u32, [f32; 5]) {
    match v {
        Vista::Passthrough => (0, [0.0; 5]),
        Vista::Sigmoide => {
            let s = sigmoide();
            (
                1,
                [
                    s.bianco as f32,
                    s.esposizione_carta as f32,
                    s.nebbia as f32,
                    s.potenza_film as f32,
                    s.potenza_carta as f32,
                ],
            )
        }
    }
}

const GRIGIO: f64 = 0.1845;
const VOCI: usize = 4096;

struct Sigmoide {
    bianco: f64,
    esposizione_carta: f64,
    nebbia: f64,
    potenza_film: f64,
    potenza_carta: f64,
    /// la curva per canale in funzione di `u = x / (x + grigio)`, per non fare due `powf` a canale a ogni pixel
    tabella: Vec<f32>,
}

fn sigmoide() -> &'static Sigmoide {
    static S: OnceLock<Sigmoide> = OnceLock::new();
    S.get_or_init(Sigmoide::nuova)
}

/// La logistica generalizzata di darktable (`_generalized_loglogistic_sigmoid`).
fn logistica(
    x: f64,
    grandezza: f64,
    esp_carta: f64,
    nebbia: f64,
    p_film: f64,
    p_carta: f64,
) -> f64 {
    let film = (nebbia + x.max(0.0)).powf(p_film);
    let r = grandezza * (film / (esp_carta + film)).powf(p_carta);
    if r.is_nan() { grandezza } else { r }
}

impl Sigmoide {
    fn nuova() -> Self {
        let (contrasto, inclinazione, bianco, nero) = (1.5_f64, 0.0_f64, 1.0_f64, 0.000152_f64);
        let delta = 1e-6;
        let pendenza = |g: f64, ep: f64, nebbia: f64, pf: f64, pc: f64| {
            (logistica(GRIGIO + delta, g, ep, nebbia, pf, pc)
                - logistica(GRIGIO - delta, g, ep, nebbia, pf, pc))
                / 2.0
                / delta
        };
        // pendenza di riferimento: nessuna inclinazione, schermo normalizzato
        let ep_rif = GRIGIO.powf(contrasto) * (1.0 / GRIGIO - 1.0);
        let pend_rif = pendenza(1.0, ep_rif, 0.0, contrasto, 1.0);
        let potenza_carta = 5.0_f64.powf(-inclinazione);
        let rel_t = (bianco / GRIGIO).powf(1.0 / potenza_carta) - 1.0;
        let pend_t = pendenza(bianco, GRIGIO * rel_t, 0.0, 1.0, potenza_carta);
        let potenza_film = pend_rif / pend_t;
        let rel_bg = (bianco / GRIGIO).powf(1.0 / potenza_carta) - 1.0;
        let rel_bn = (nero / bianco).powf(-1.0 / potenza_carta) - 1.0;
        let nebbia = GRIGIO * rel_bg.powf(1.0 / potenza_film)
            / (rel_bn.powf(1.0 / potenza_film) - rel_bg.powf(1.0 / potenza_film));
        let esposizione_carta = (nebbia + GRIGIO).powf(potenza_film) * rel_bg;
        let tabella = (0..VOCI)
            .map(|i| {
                let u = i as f64 / (VOCI - 1) as f64;
                let x = if u >= 1.0 {
                    f64::INFINITY
                } else {
                    GRIGIO * u / (1.0 - u)
                };
                logistica(
                    x,
                    bianco,
                    esposizione_carta,
                    nebbia,
                    potenza_film,
                    potenza_carta,
                ) as f32
            })
            .collect();
        Self {
            bianco,
            esposizione_carta,
            nebbia,
            potenza_film,
            potenza_carta,
            tabella,
        }
    }

    /// La curva per canale, per interpolazione sulla tabella.
    fn canale(&self, x: f32) -> f32 {
        let u = x / (x + GRIGIO as f32);
        let t = u * (VOCI - 1) as f32;
        let i = (t as usize).min(VOCI - 2);
        let f = t - i as f32;
        self.tabella[i] + f * (self.tabella[i + 1] - self.tabella[i])
    }

    /// La stessa curva senza tabella (per le prove).
    #[cfg(test)]
    fn esatta(&self, x: f64) -> f64 {
        logistica(
            x,
            self.bianco,
            self.esposizione_carta,
            self.nebbia,
            self.potenza_film,
            self.potenza_carta,
        )
    }

    fn colore(&self, p: Rgb) -> Rgb {
        // i negativi si portano verso il grigio finché sono a zero (`_desaturate_negative_values`)
        let media = ((p[0] + p[1] + p[2]) / 3.0).max(0.0);
        let min = p[0].min(p[1]).min(p[2]);
        let k = if min < 0.0 {
            -media / (min - media)
        } else {
            1.0
        };
        let p = p.map(|c| media + k * (c - media));

        let per_canale = p.map(|c| self.canale(c));
        // tinta conservata al 100 % (`_preserve_hue_and_energy` con hue_preservation = 1)
        let mut ordine = [0usize, 1, 2];
        ordine.sort_by(|&a, &b| p[b].total_cmp(&p[a]));
        let [max, mid, min] = ordine;
        let croma = p[max] - p[min];
        let scala_mid = if croma != 0.0 {
            (p[mid] - p[min]) / croma
        } else {
            0.0
        };
        let mid_tinta = per_canale[min] + (per_canale[max] - per_canale[min]) * scala_mid;
        let energia_canale = per_canale[0] + per_canale[1] + per_canale[2];
        let energia_tinta = per_canale[min] + mid_tinta + per_canale[max];
        let somma = p[min] + p[mid];
        let fusione = if somma != 0.0 {
            2.0 * p[min] / somma
        } else {
            0.0
        };
        let energia = fusione * energia_canale + (1.0 - fusione) * energia_tinta;
        let mut out = [0.0; 3];
        if mid_tinta <= per_canale[mid] {
            let m = (scala_mid * per_canale[max] + (1.0 - scala_mid) * (energia - per_canale[max]))
                / (1.0 + (1.0 - scala_mid));
            out[min] = energia - per_canale[max] - m;
            out[mid] = m;
            out[max] = per_canale[max];
        } else {
            let m = (per_canale[min] * (1.0 - scala_mid) + scala_mid * (energia - per_canale[min]))
                / (1.0 + scala_mid);
            out[min] = per_canale[min];
            out[mid] = m;
            out[max] = energia - per_canale[min] - m;
        }
        out
    }
}

#[cfg(test)]
mod prove {
    use super::*;

    #[test]
    fn la_curva_passa_per_i_tre_punti_dichiarati() {
        let s = sigmoide();
        // f(0) = nero, f(grigio) = grigio, f(∞) = bianco (commento di commit_params in sigmoid.c)
        assert!((s.esatta(0.0) - 0.000152).abs() < 1e-7);
        assert!(
            (s.esatta(GRIGIO) - GRIGIO).abs() < 1e-6,
            "{}",
            s.esatta(GRIGIO)
        );
        assert!((s.esatta(1e9) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn la_tabella_segue_la_curva_esatta() {
        let s = sigmoide();
        let mut peggio = 0.0_f64;
        for i in 0..4000 {
            let x = 2f64.powf(-18.0 + i as f64 * 0.0075); // da 2^-18 a 2^12
            peggio = peggio.max((s.canale(x as f32) as f64 - s.esatta(x)).abs());
        }
        assert!(peggio < 2e-5, "scarto massimo {peggio}");
    }

    #[test]
    fn i_grigi_restano_grigi_e_il_nero_resta_nero() {
        for v in [0.0, 0.01, 0.1845, 1.0, 8.0] {
            let [r, g, b] = Vista::Sigmoide.applica([v; 3]);
            assert!(
                (r - g).abs() < 1e-5 && (g - b).abs() < 1e-5,
                "{v}: {r} {g} {b}"
            );
        }
        assert!(Vista::Sigmoide.applica([0.0; 3])[0] < 0.0003);
    }

    #[test]
    fn e_monotona_resta_sotto_il_bianco_e_non_inverte_l_ordine_dei_canali() {
        let mut prima = -1.0;
        for i in 0..200 {
            let x = 2f32.powf(-12.0 + i as f32 * 0.08);
            let [y, _, _] = Vista::Sigmoide.applica([x; 3]);
            assert!(y >= prima && y <= 1.0 + 1e-6);
            prima = y;
        }
        let [r, g, b] = Vista::Sigmoide.applica([4.0, 0.5, 0.1]);
        assert!(r > g && g > b && r <= 1.0, "{r} {g} {b}");
    }

    #[test]
    fn i_negativi_non_danno_numeri_strani() {
        let [r, g, b] = Vista::Sigmoide.applica([-0.2, 0.3, 0.1]);
        assert!(
            [r, g, b]
                .iter()
                .all(|v| v.is_finite() && *v >= -1e-4 && *v <= 1.0001),
            "{r} {g} {b}"
        );
    }

    #[test]
    fn passthrough_non_cambia_niente() {
        assert_eq!(
            Vista::Passthrough.applica([0.2, 3.0, -1.0]),
            [0.2, 3.0, -1.0]
        );
    }
}
