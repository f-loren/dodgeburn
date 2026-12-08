//! Il bilanciamento del bianco dei RAW in kelvin veri (SPEC §3.2): dalla matrice colore e dai coefficienti scritti
//! nel file si ricava quale luce la fotocamera aveva considerato neutra («Fotocamera», R43), e un cambio di
//! temperatura o tinta diventa il rifacimento esatto della conversione con i moltiplicatori di quella luce:
//! una sola matrice 3×3 sulla foto già convertita in Rec. 2020 lineare, `C · diag(g / g₀) · R`.
//! shortcut: una sola matrice colore (D65, o l'altra del file portata a D65 con Bradford) per ogni luce, mentre il
//! DNG ne interpola due secondo la temperatura; la luce è sul luogo del corpo nero (Krystek) più uno scarto Duv.

use crate::colore::{Mat3, Rgb, per, prodotto};
use rawler::imgop::matrix::{multiply, normalize, pseudo_inverse};

const IDENTITA: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Quanto Duv vale a tinta piena (±100 sul cursore).
const DUV_PIENO: f32 = 0.03;
/// L'intervallo del cursore Temperatura, in kelvin.
pub const KELVIN_MIN: f32 = 2000.0;
pub const KELVIN_MAX: f32 = 10000.0;

#[derive(Clone, Debug)]
pub struct Bianco {
    xyz_a_camera: Mat3,
    pub camera_a_rec2020: Mat3,
    rec2020_a_camera: Mat3,
    /// moltiplicatori del file, R/G, 1, B/G
    file: [f32; 3],
    /// la luce che la fotocamera ha scelto: kelvin e Duv (`None` se i coefficienti non tornano con la matrice)
    pub di_partenza: Option<(f32, f32)>,
}

/// Chiarezza (u, v) del corpo nero a `t` kelvin, formula di Krystek (1985), valida da 1000 a 15000 K.
fn corpo_nero_uv(t: f32) -> (f32, f32) {
    let u = (0.860_117_76 + 1.541_182_5e-4 * t + 1.286_412e-7 * t * t)
        / (1.0 + 8.424_202_4e-4 * t + 7.081_451_6e-7 * t * t);
    let v = (0.317_398_73 + 4.228_062_4e-5 * t + 4.204_816_9e-8 * t * t)
        / (1.0 - 2.897_418_2e-5 * t + 1.614_560_5e-7 * t * t);
    (u, v)
}

/// Il bianco XYZ (Y = 1) della luce a `kelvin` con scarto `duv` dal corpo nero (positivo = verso il verde).
fn luce_xyz(kelvin: f32, duv: f32) -> Rgb {
    let (u, v) = corpo_nero_uv(kelvin);
    let (u1, v1) = corpo_nero_uv(kelvin + 1.0);
    let (du, dv) = (u1 - u, v1 - v);
    let n = (du * du + dv * dv).sqrt();
    // la normale al luogo, dalla parte del verde (v più alto)
    let (u, v) = (u - dv / n * duv, v + du / n * duv);
    let d = 2.0 * u - 8.0 * v + 4.0;
    let (x, y) = (3.0 * u / d, 2.0 * v / d);
    [x / y, 1.0, (1.0 - x - y) / y]
}

/// Da kelvin a scarto relativo (−100 a +100, 0 al `centro`), su scala logaritmica come i cursori.
pub fn relativa_da_kelvin(centro: f32, kelvin: f32) -> f32 {
    let k = kelvin.clamp(KELVIN_MIN, KELVIN_MAX);
    let (estremo, verso) = if k >= centro {
        (KELVIN_MAX, 100.0)
    } else {
        (KELVIN_MIN, -100.0)
    };
    verso * (k / centro).ln() / (estremo / centro).ln()
}

/// Il contrario di `relativa_da_kelvin`.
pub fn kelvin_da_relativa(centro: f32, relativa: f32) -> f32 {
    let estremo = if relativa >= 0.0 {
        KELVIN_MAX
    } else {
        KELVIN_MIN
    };
    let k = centro * (relativa.abs().min(100.0) / 100.0 * (estremo / centro).ln()).exp();
    k.clamp(KELVIN_MIN, KELVIN_MAX)
}

/// Il centro del cursore per le foto senza un bianco proprio (JPEG, PNG).
pub const CENTRO_DI_SERIE: f32 = 5350.0;

impl Bianco {
    /// `xyz_a_camera`: la matrice del file portata a D65; `wb`: i moltiplicatori R, G, B scritti nel file.
    pub fn nuovo(xyz_a_camera: Mat3, wb: [f32; 3]) -> Self {
        let rec2020_a_camera = normalize(multiply(&xyz_a_camera, &crate::colore::REC2020_A_XYZ));
        let camera_a_rec2020 = pseudo_inverse(rec2020_a_camera);
        let file = [wb[0] / wb[1], 1.0, wb[2] / wb[1]];
        let mut b = Self {
            xyz_a_camera,
            camera_a_rec2020,
            rec2020_a_camera,
            file,
            di_partenza: None,
        };
        b.di_partenza = b.cerca(file);
        b
    }

    /// I moltiplicatori R, G=1, B che rendono neutra la luce data.
    fn guadagni(&self, kelvin: f32, duv: f32) -> [f32; 3] {
        let c = per(&self.xyz_a_camera, luce_xyz(kelvin, duv));
        [c[1] / c[0], 1.0, c[1] / c[2]]
    }

    /// Quale luce (kelvin, Duv) dà i moltiplicatori `file`: griglia a due passi, il secondo più fine attorno al migliore.
    /// `None` se anche la migliore è lontana (coefficienti mancanti o matrice sbagliata).
    fn cerca(&self, file: [f32; 3]) -> Option<(f32, f32)> {
        if file.iter().any(|v| !v.is_finite() || *v <= 0.0) {
            return None;
        }
        let errore = |k: f32, d: f32| {
            let g = self.guadagni(k, d);
            (g[0] / file[0]).ln().powi(2) + (g[2] / file[2]).ln().powi(2)
        };
        let mut migliore = (f32::MAX, 5000.0_f32, 0.0_f32);
        let prova = |m: &mut (f32, f32, f32), k: f32, d: f32| {
            let e = errore(k, d);
            if e < m.0 {
                *m = (e, k, d);
            }
        };
        let mut k = 1500.0_f32;
        while k <= 15000.0 {
            for i in -25..=25 {
                prova(&mut migliore, k, i as f32 * 0.002);
            }
            k *= 1.01;
        }
        for (dk, dd) in [(8.0, 0.0004), (1.0, 0.00005)] {
            let (_, k0, d0) = migliore;
            for ik in -10..=10 {
                for id in -10..=10 {
                    prova(&mut migliore, k0 + ik as f32 * dk, d0 + id as f32 * dd);
                }
            }
        }
        (migliore.0 < 4e-4).then_some((migliore.1, migliore.2))
    }

    /// La matrice, da applicare alla foto già in Rec. 2020 lineare con i coefficienti del file, che porta il bianco
    /// alla luce `kelvin`/`duv`.
    pub fn matrice(&self, kelvin: f32, duv: f32) -> Mat3 {
        let g = self.guadagni(kelvin, duv);
        let d: Mat3 = std::array::from_fn(|i| {
            std::array::from_fn(|j| if i == j { g[i] / self.file[i] } else { 0.0 })
        });
        prodotto(
            &self.camera_a_rec2020,
            &prodotto(&d, &self.rec2020_a_camera),
        )
    }

    /// Il kelvin al centro del cursore: quello della fotocamera, tenuto dentro l'intervallo del cursore.
    pub fn centro(&self) -> f32 {
        self.di_partenza
            .map_or(CENTRO_DI_SERIE, |(k, _)| k)
            .clamp(KELVIN_MIN * 1.05, KELVIN_MAX * 0.95)
    }

    /// Da kelvin a scarto relativo (−100 a +100, 0 al centro).
    pub fn relativa_da_kelvin(&self, kelvin: f32) -> f32 {
        relativa_da_kelvin(self.centro(), kelvin)
    }

    pub fn kelvin_da_relativa(&self, relativa: f32) -> f32 {
        kelvin_da_relativa(self.centro(), relativa)
    }

    /// La matrice per i cursori Temperatura e Tinta come scarti relativi; l'identità se sono a zero (così la
    /// partenza è esattamente la conversione «Fotocamera»). Tinta positiva = verso il magenta, come il cursore.
    pub fn matrice_relativa(&self, temperatura: f32, tinta: f32) -> Mat3 {
        if temperatura.abs() < 1e-6 && tinta.abs() < 1e-6 {
            return IDENTITA;
        }
        let (k0, duv0) = self.di_partenza.unwrap_or((5350.0, 0.0));
        let kelvin = if temperatura.abs() < 1e-6 {
            k0
        } else {
            self.kelvin_da_relativa(temperatura)
        };
        self.matrice(
            kelvin,
            duv0 - tinta.clamp(-100.0, 100.0) / 100.0 * DUV_PIENO,
        )
    }
}

#[cfg(test)]
mod prove {
    use super::*;

    /// Una matrice XYZ→camera verosimile (di una reflex con filtri Bayer), non di una fotocamera in particolare.
    fn matrice_prova() -> Mat3 {
        [
            [0.86, -0.30, -0.08],
            [-0.52, 1.30, 0.18],
            [-0.04, 0.16, 0.62],
        ]
    }

    fn bianco_di(kelvin: f32, duv: f32) -> Bianco {
        let b = Bianco::nuovo(matrice_prova(), [1.0, 1.0, 1.0]);
        let g = b.guadagni(kelvin, duv);
        Bianco::nuovo(matrice_prova(), g)
    }

    #[test]
    fn la_luce_della_fotocamera_si_ritrova_dai_moltiplicatori() {
        for (k, d) in [
            (3200.0, 0.004),
            (5200.0, 0.0),
            (6500.0, -0.006),
            (8500.0, 0.010),
        ] {
            let (k1, d1) = bianco_di(k, d).di_partenza.expect("deve tornare");
            assert!((k1 - k).abs() < 0.01 * k, "{k} K → {k1} K");
            assert!((d1 - d).abs() < 0.002, "duv {d} → {d1}");
        }
    }

    #[test]
    fn dei_moltiplicatori_assurdi_non_danno_un_kelvin() {
        assert!(
            Bianco::nuovo(matrice_prova(), [f32::NAN, 1.0, 1.0])
                .di_partenza
                .is_none()
        );
        assert!(
            Bianco::nuovo(matrice_prova(), [30.0, 1.0, 0.05])
                .di_partenza
                .is_none()
        );
    }

    #[test]
    fn a_zero_la_matrice_non_cambia_niente_e_il_grigio_resta_grigio() {
        let b = bianco_di(4300.0, 0.002);
        assert_eq!(b.matrice_relativa(0.0, 0.0), IDENTITA);
        for (t, n) in [(40.0, 0.0), (-60.0, 20.0), (10.0, -80.0)] {
            let g = per(&b.matrice_relativa(t, n), [1.0; 3]);
            assert!(g.iter().all(|v| v.is_finite() && *v > 0.0), "{g:?}");
        }
    }

    #[test]
    fn la_luce_scelta_diventa_neutra() {
        // con la luce a 3000 K la foto «Fotocamera» (bilanciata per 6500 K) è calda; dire che la luce è a 3000 K la
        // rende di nuovo neutra: il bianco di quella luce, visto dalla fotocamera, deve uscire grigio
        let b = bianco_di(6500.0, 0.0);
        let cam_luce = per(&b.xyz_a_camera, luce_xyz(3000.0, 0.0));
        let come_scattato = per(
            &b.camera_a_rec2020,
            [
                cam_luce[0] * b.file[0],
                cam_luce[1] * b.file[1],
                cam_luce[2] * b.file[2],
            ],
        );
        assert!(
            come_scattato[0] > 1.3 * come_scattato[2],
            "{come_scattato:?}"
        );
        let corretto = per(&b.matrice(3000.0, 0.0), come_scattato);
        assert!(
            (corretto[0] - corretto[2]).abs() < 1e-3 * corretto[1],
            "{corretto:?}"
        );
        assert!(
            (corretto[0] - corretto[1]).abs() < 1e-3 * corretto[1],
            "{corretto:?}"
        );
    }

    #[test]
    fn piu_kelvin_scalda_la_foto_e_piu_magenta_la_tinge() {
        let b = bianco_di(5000.0, 0.0);
        let freddo = per(&b.matrice_relativa(-50.0, 0.0), [1.0; 3]);
        let caldo = per(&b.matrice_relativa(50.0, 0.0), [1.0; 3]);
        assert!(
            caldo[0] / caldo[2] > 1.0 && freddo[0] / freddo[2] < 1.0,
            "{caldo:?} {freddo:?}"
        );
        let magenta = per(&b.matrice_relativa(0.0, 60.0), [1.0; 3]);
        assert!(
            magenta[1] < magenta[0] && magenta[1] < magenta[2],
            "{magenta:?}"
        );
    }

    #[test]
    fn i_kelvin_vanno_e_tornano_attorno_al_centro_della_fotocamera() {
        let b = bianco_di(3800.0, 0.0);
        assert!((b.centro() - 3800.0).abs() < 40.0);
        assert!(b.relativa_da_kelvin(b.centro()).abs() < 1e-3);
        for k in [2000.0, 2900.0, 3800.0, 6500.0, 10000.0] {
            let torna = b.kelvin_da_relativa(b.relativa_da_kelvin(k));
            assert!((torna - k).abs() < 0.5, "{k} → {torna}");
        }
        assert!((b.relativa_da_kelvin(10000.0) - 100.0).abs() < 1e-3);
        assert!((b.relativa_da_kelvin(2000.0) + 100.0).abs() < 1e-3);
    }
}
