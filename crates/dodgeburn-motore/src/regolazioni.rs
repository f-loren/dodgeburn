//! Regolazioni della v0.1 che agiscono sui colori della scena (SPEC §3.2): bilanciamento del bianco
//! come scarto relativo, esposizione, saturazione e vividezza. Riferimento su CPU, portato da
//! `basic_adjustments.wgsl` di CalibRaw (Duecki1/CalibRaw, commit 52a00b1, GPL 3 o successiva).
//! Lo shader della GPU dovrà darne lo stesso (prova di parità, C3).
//!
//! Ordine provvisorio: bianco, esposizione, saturazione e vividezza. CalibRaw applica saturazione e
//! vividezza su un ramo a parte (`apply_scene_effects_node`) e lo ricongiunge con i toni in un punto
//! che qui non è ancora verificato; si rivede quando entrano contrasto, luci e ombre.

use crate::colore::*;

/// Valori dei cursori. Tutti a zero = nessun effetto.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Regolazioni {
    /// da −100 (fredda) a +100 (calda)
    pub temperatura: f32,
    /// da −100 (verde) a +100 (magenta)
    pub tinta: f32,
    /// in stop, moltiplica la luce per 2^valore
    pub esposizione: f32,
    /// da −100 a +100
    pub saturazione: f32,
    /// da −100 a +100
    pub vividezza: f32,
}

/// Curva dei cursori di colore: un po' più dolce vicino allo zero.
fn controllo_percettivo(valore: f32) -> f32 {
    let n = (valore / 100.0).clamp(-1.0, 1.0);
    let m = n.abs();
    n.signum() * (0.78 * m + 0.22 * m * m)
}

/// Un cursore a 0 non cambia niente (e `signum(0)` non è 0): lo si dice prima.
fn nullo(v: f32) -> bool {
    v.abs() < 1e-6
}

pub fn bilanciamento(rgb: Rgb, temperatura: f32, tinta: f32) -> Rgb {
    let t = (temperatura / 100.0).clamp(-1.0, 1.0);
    let n = (tinta / 100.0).clamp(-1.0, 1.0);
    if nullo(t) && nullo(n) {
        return rgb;
    }
    let guadagni = [0.22 * t + 0.08 * n, -0.24 * n, -0.34 * t + 0.08 * n].map(f32::exp2);
    let adatta = |xyz: Rgb| {
        let b = per(&XYZ_A_BRADFORD, xyz);
        per(&BRADFORD_A_XYZ, std::array::from_fn(|i| b[i] * guadagni[i]))
    };
    let normalizzazione = 1.0 / adatta(D65_XYZ)[1].max(1e-6);
    let xyz = adatta(per(&REC2020_A_XYZ, rgb));
    per(&XYZ_A_REC2020, xyz).map(|c| c * normalizzazione)
}

pub fn esposizione(rgb: Rgb, stop: f32) -> Rgb {
    rgb.map(|c| c * stop.exp2())
}

/// Aumento massimo del croma di OKLab, in stop, a cursore pieno.
const AUMENTO_CROMA: f32 = 0.72;

pub fn saturazione_e_vividezza(rgb: Rgb, saturazione: f32, vividezza: f32) -> Rgb {
    let sat = if nullo(saturazione) {
        0.0
    } else {
        controllo_percettivo(saturazione)
    };
    let viv = if nullo(vividezza) {
        0.0
    } else {
        controllo_percettivo(vividezza)
    };
    if nullo(sat) && nullo(viv) {
        return rgb;
    }
    let lab = rec2020_a_oklab(rgb);
    let croma = lab[1].hypot(lab[2]);
    if croma < 1e-9 {
        return rgb;
    }
    let tinta = (lab[2].atan2(lab[1]) / (2.0 * std::f32::consts::PI) + 1.0).fract();
    let protezione_pelle = 1.0 - smoothstep(0.032, 0.145, distanza_tinta(tinta, 0.12));
    let croma_relativo = croma / (0.030 + 0.40 * lab[0].max(0.0)).max(0.045);
    let contenuto = croma_relativo.clamp(0.0, 1.0);

    let fattore_sat = if sat > 0.0 {
        (sat * AUMENTO_CROMA).exp2()
    } else {
        (1.0 + sat).max(0.0)
    };
    let fattore_viv = if viv >= 0.0 {
        // il peso è pieno sui colori spenti e arriva a zero dove un colore già pare saturo
        let spento = 1.0 - smoothstep(0.08, 0.50, croma_relativo);
        let guardia_neutri = smoothstep(0.0025, 0.014, croma);
        let guardia_toni = smoothstep(0.018, 0.13, lab[0].max(0.0))
            * (1.0 - 0.18 * smoothstep(0.92, 1.28, lab[0]));
        let peso = spento * guardia_neutri * guardia_toni * (1.0 - 0.46 * protezione_pelle);
        (viv * peso * AUMENTO_CROMA).exp2()
    } else {
        let mix = 0.90 + (0.97 - 0.90) * contenuto.powf(0.68);
        (1.0 - (-viv) * mix).max(0.0)
    };
    let f = fattore_sat * fattore_viv;
    comprimi_gamut_rec2020(per(
        &SRGB_A_REC2020,
        oklab_a_srgb_lineare([lab[0], lab[1] * f, lab[2] * f]),
    ))
}

impl Regolazioni {
    pub fn e_neutra(&self) -> bool {
        *self == Self::default()
    }

    /// Un pixel della scena, in Rec. 2020 lineare.
    pub fn applica(&self, rgb: Rgb) -> Rgb {
        let rgb = bilanciamento(rgb, self.temperatura, self.tinta);
        let rgb = esposizione(rgb, self.esposizione);
        saturazione_e_vividezza(rgb, self.saturazione, self.vividezza)
    }
}

#[cfg(test)]
mod prove {
    use super::*;

    const CAMPIONI: [Rgb; 5] = [
        [0.18, 0.18, 0.18],
        [0.5, 0.3, 0.2],
        [0.05, 0.4, 0.1],
        [0.9, 0.9, 0.1],
        [0.02, 0.02, 0.2],
    ];

    fn luminanza(rgb: Rgb) -> f32 {
        per(&REC2020_A_XYZ, rgb)[1]
    }

    #[test]
    fn tutto_a_zero_non_cambia_nulla() {
        let r = Regolazioni::default();
        assert!(r.e_neutra());
        for c in CAMPIONI {
            assert_eq!(r.applica(c), c);
        }
    }

    #[test]
    fn l_esposizione_e_in_stop() {
        let r = Regolazioni {
            esposizione: 1.0,
            ..Default::default()
        };
        assert_eq!(r.applica([0.1, 0.2, 0.3]), [0.2, 0.4, 0.6]);
        let r = Regolazioni {
            esposizione: -2.0,
            ..Default::default()
        };
        assert_eq!(r.applica([0.4, 0.8, 0.2]), [0.1, 0.2, 0.05]);
    }

    #[test]
    fn il_bianco_cambia_la_tinta_e_mantiene_la_luminanza_del_bianco() {
        let grigio = [0.4; 3];
        let caldo = bilanciamento(grigio, 60.0, 0.0);
        assert!(caldo[0] > caldo[1] && caldo[1] > caldo[2], "{caldo:?}");
        let freddo = bilanciamento(grigio, -60.0, 0.0);
        assert!(freddo[2] > freddo[1] && freddo[1] > freddo[0], "{freddo:?}");
        let magenta = bilanciamento(grigio, 0.0, 60.0);
        assert!(
            magenta[1] < magenta[0] && magenta[1] < magenta[2],
            "{magenta:?}"
        );
        // il bianco D65 esce con la stessa luminanza: la normalizzazione lo garantisce
        let l = luminanza(bilanciamento([1.0; 3], 80.0, -30.0));
        assert!((l - 1.0).abs() < 1e-3, "{l}");
    }

    #[test]
    fn saturazione_zero_nei_grigi_e_piena_sui_colori() {
        let r = Regolazioni {
            saturazione: 100.0,
            ..Default::default()
        };
        let g = r.applica([0.3; 3]);
        assert!(
            g.iter().all(|&c| (c - 0.3).abs() < 1e-5),
            "i grigi non hanno croma: {g:?}"
        );
        let c = [0.5, 0.3, 0.2];
        let croma = |v: Rgb| rec2020_a_oklab(v)[1].hypot(rec2020_a_oklab(v)[2]);
        assert!(croma(r.applica(c)) > croma(c) * 1.3);
        let meno = Regolazioni {
            saturazione: -100.0,
            ..Default::default()
        };
        assert!(croma(meno.applica(c)) < 1e-3, "−100 toglie tutto il colore");
    }

    #[test]
    fn la_vividezza_spinge_di_piu_i_colori_spenti() {
        let r = Regolazioni {
            vividezza: 100.0,
            ..Default::default()
        };
        let croma = |v: Rgb| rec2020_a_oklab(v)[1].hypot(rec2020_a_oklab(v)[2]);
        let spento = [0.30, 0.34, 0.40];
        let vivo = [0.05, 0.40, 0.10];
        let (a, b) = (
            croma(r.applica(spento)) / croma(spento),
            croma(r.applica(vivo)) / croma(vivo),
        );
        assert!(a > b, "spento ×{a}, vivo ×{b}");
    }

    #[test]
    fn il_risultato_resta_in_gamut() {
        let r = Regolazioni {
            saturazione: 100.0,
            vividezza: 100.0,
            esposizione: 0.5,
            ..Default::default()
        };
        for c in CAMPIONI {
            assert!(
                r.applica(c).iter().all(|&v| v >= -1e-6 && v.is_finite()),
                "{c:?}"
            );
        }
    }
}
