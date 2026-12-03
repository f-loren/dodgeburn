//! Matematica del colore del motore: matrici, OKLab, compressione del gamut, sRGB.
//! Portata da CalibRaw (Duecki1/CalibRaw, commit 52a00b1, GPL 3 o successiva):
//! `calibraw-core/src/color_math.rs` e `calibraw-gpu/src/shaders/color.wgsl`.
//! Tutto in Rec. 2020 lineare, virgola mobile. È il riferimento su CPU delle prove: lo shader deve darne lo stesso.

pub type Mat3 = [[f32; 3]; 3];
pub type Rgb = [f32; 3];

pub fn per(m: &Mat3, v: Rgb) -> Rgb {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
}

pub fn prodotto(a: &Mat3, b: &Mat3) -> Mat3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

pub const REC2020_A_SRGB: Mat3 = [
    [1.660_491, -0.587_641_1, -0.072_849_9],
    [-0.124_550_5, 1.132_899_9, -0.008_349_4],
    [-0.018_150_8, -0.100_578_9, 1.118_729_7],
];
pub const SRGB_A_REC2020: Mat3 = [
    [0.627_403_9, 0.329_283, 0.043_313_1],
    [0.069_097_3, 0.919_540_4, 0.011_362_3],
    [0.016_391_4, 0.088_013_3, 0.895_595_3],
];
pub const P3_A_REC2020: Mat3 = [
    [0.753_833, 0.198_597_3, 0.047_569_7],
    [0.045_743_8, 0.941_777_2, 0.012_478_9],
    [-0.001_210_3, 0.017_601_7, 0.983_608_6],
];
pub const REC2020_A_XYZ: Mat3 = [
    [0.636_958, 0.144_616_9, 0.168_880_9],
    [0.262_700_2, 0.677_998_1, 0.059_301_7],
    [0.0, 0.028_072_7, 1.060_985_1],
];
pub const XYZ_A_REC2020: Mat3 = [
    [1.716_651_2, -0.355_670_8, -0.253_366_3],
    [-0.666_684_4, 1.616_481_2, 0.015_768_5],
    [0.017_639_9, -0.042_770_6, 0.942_103_1],
];
pub const XYZ_A_BRADFORD: Mat3 = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];
pub const BRADFORD_A_XYZ: Mat3 = [
    [0.986_992_9, -0.147_054_3, 0.159_962_7],
    [0.432_305_3, 0.518_360_3, 0.049_291_2],
    [-0.008_528_7, 0.040_042_8, 0.968_486_7],
];
/// Bianco D65 con Y = 1.
pub const D65_XYZ: Rgb = [0.950_455_9, 1.0, 1.089_057_8];

pub fn srgb_codifica(lineare: f32) -> f32 {
    let m = lineare.abs();
    let e = if m <= 0.003_130_8 {
        m * 12.92
    } else {
        1.055 * m.powf(1.0 / 2.4) - 0.055
    };
    e.copysign(lineare)
}

pub fn srgb_decodifica(codificato: f32) -> f32 {
    let m = codificato.abs();
    let l = if m <= 0.040_45 {
        m / 12.92
    } else {
        ((m + 0.055) / 1.055).powf(2.4)
    };
    l.copysign(codificato)
}

pub fn srgb_lineare_a_oklab(rgb: Rgb) -> Rgb {
    let lms = per(
        &[
            [0.412_221_46, 0.536_332_55, 0.051_445_99],
            [0.211_903_5, 0.680_699_5, 0.107_396_96],
            [0.088_302_46, 0.281_718_85, 0.629_978_7],
        ],
        rgb,
    )
    .map(f32::cbrt);
    per(
        &[
            [0.210_454_26, 0.793_617_8, -0.004_072_05],
            [1.977_998_5, -2.428_592_2, 0.450_593_7],
            [0.025_904_04, 0.782_771_77, -0.808_675_77],
        ],
        lms,
    )
}

pub fn oklab_a_srgb_lineare(lab: Rgb) -> Rgb {
    let radice = per(
        &[
            [1.0, 0.396_337_78, 0.215_803_76],
            [1.0, -0.105_561_35, -0.063_854_17],
            [1.0, -0.089_484_18, -1.291_485_5],
        ],
        lab,
    );
    per(
        &[
            [4.076_741_7, -3.307_711_6, 0.230_969_94],
            [-1.268_438, 2.609_757_4, -0.341_319_4],
            [-0.004_196_09, -0.703_418_6, 1.707_614_7],
        ],
        radice.map(|v| v * v * v),
    )
}

pub fn rec2020_a_oklab(rgb: Rgb) -> Rgb {
    srgb_lineare_a_oklab(per(&REC2020_A_SRGB, rgb))
}

fn rec2020_da_oklab(lab: Rgb) -> Rgb {
    per(&SRGB_A_REC2020, oklab_a_srgb_lineare(lab))
}

/// Distanza fra due tinte in giri ([0, 1)), con il giro che si chiude.
pub fn distanza_tinta(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(1.0 - d)
}

pub fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn non_negativo(rgb: Rgb) -> bool {
    rgb.iter().all(|&c| c >= -1e-7)
}

fn croma_morbido(richiesto: f32, confine: f32) -> f32 {
    if confine <= 1e-8 {
        return 0.0;
    }
    let croma = richiesto.max(0.0);
    let gomito = confine * 0.90;
    if croma <= gomito {
        return croma;
    }
    let tratto = (confine - gomito).max(1e-8);
    (gomito + tratto * (1.0 - (-(croma - gomito) / tratto).exp())).min(confine * 0.99995)
}

fn confine_rec2020(luminosita: f32, tinta: [f32; 2], richiesto: f32) -> f32 {
    let (mut basso, mut alto) = (0.0_f32, richiesto.max(0.04));
    let prova = |c: f32| rec2020_da_oklab([luminosita.max(0.0), tinta[0] * c, tinta[1] * c]);
    for _ in 0..8 {
        if non_negativo(prova(alto)) {
            basso = alto;
            alto *= 2.0;
        }
    }
    for _ in 0..11 {
        let medio = 0.5 * (basso + alto);
        if non_negativo(prova(medio)) {
            basso = medio;
        } else {
            alto = medio;
        }
    }
    basso
}

fn da_oklab_non_negativo(luminosita: f32, tinta: [f32; 2], croma_richiesto: f32) -> Rgb {
    let l = luminosita.max(0.0);
    let lunghezza = tinta[0].hypot(tinta[1]);
    if croma_richiesto <= 1e-9 || lunghezza <= 1e-9 {
        return rec2020_da_oklab([l, 0.0, 0.0]);
    }
    let d = [tinta[0] / lunghezza, tinta[1] / lunghezza];
    let candidato = rec2020_da_oklab([l, d[0] * croma_richiesto, d[1] * croma_richiesto]);
    let c = croma_richiesto / 0.90;
    let sonda = rec2020_da_oklab([l, d[0] * c, d[1] * c]);
    if non_negativo(candidato) && non_negativo(sonda) {
        return candidato;
    }
    let confine = confine_rec2020(l, d, croma_richiesto);
    let croma = croma_morbido(croma_richiesto, confine);
    rec2020_da_oklab([l, d[0] * croma, d[1] * croma])
}

/// Porta dentro Rec. 2020 un colore che ne esce, tenendo luminosità e tinta di OKLab.
/// Un colore già dentro resta com'è, bit per bit.
pub fn comprimi_gamut_rec2020(rgb: Rgb) -> Rgb {
    let lab = rec2020_a_oklab(rgb);
    let croma = lab[1].hypot(lab[2]);
    if croma <= 1e-9 {
        return rec2020_da_oklab([lab[0].max(0.0), 0.0, 0.0]);
    }
    let l = lab[0].max(0.0);
    let t = [lab[1] / croma, lab[2] / croma];
    let c = croma / 0.90;
    let sonda = rec2020_da_oklab([l, t[0] * c, t[1] * c]);
    if lab[0] >= 0.0 && non_negativo(rgb) && non_negativo(sonda) {
        return rgb;
    }
    da_oklab_non_negativo(l, t, croma)
}

#[cfg(test)]
mod prove {
    use super::*;

    fn vicini(a: Rgb, b: Rgb, tol: f32) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol)
    }

    #[test]
    fn matrici_inverse_fra_loro() {
        let i = prodotto(&REC2020_A_SRGB, &SRGB_A_REC2020);
        let j = prodotto(&XYZ_A_REC2020, &REC2020_A_XYZ);
        let k = prodotto(&BRADFORD_A_XYZ, &XYZ_A_BRADFORD);
        for m in [i, j, k] {
            for (r, riga) in m.iter().enumerate() {
                for (c, v) in riga.iter().enumerate() {
                    assert!((v - f32::from(u8::from(r == c))).abs() < 2e-4, "{m:?}");
                }
            }
        }
    }

    #[test]
    fn il_bianco_resta_bianco() {
        assert!(vicini(per(&REC2020_A_SRGB, [1.0; 3]), [1.0; 3], 1e-4));
        assert!(vicini(per(&REC2020_A_XYZ, [1.0; 3]), D65_XYZ, 1e-4));
        assert!(vicini(per(&P3_A_REC2020, [1.0; 3]), [1.0; 3], 1e-4));
    }

    #[test]
    fn oklab_va_e_torna() {
        for rgb in [
            [0.2, 0.5, 0.1],
            [0.9, 0.1, 0.3],
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
        ] {
            assert!(vicini(
                oklab_a_srgb_lineare(srgb_lineare_a_oklab(rgb)),
                rgb,
                1e-4
            ));
        }
    }

    #[test]
    fn srgb_va_e_torna_anche_sotto_zero() {
        for v in [-0.2, -0.001, 0.0, 0.002, 0.18, 1.0, 1.7] {
            assert!((srgb_decodifica(srgb_codifica(v)) - v).abs() < 1e-5);
        }
    }

    #[test]
    fn il_gamut_compresso_non_tocca_cio_che_sta_dentro() {
        let dentro = [0.3, 0.5, 0.2];
        assert_eq!(comprimi_gamut_rec2020(dentro), dentro);
    }

    #[test]
    fn il_gamut_compresso_porta_dentro_cio_che_esce() {
        let fuori = [-0.05, 0.6, 0.1];
        let r = comprimi_gamut_rec2020(fuori);
        assert!(r.iter().all(|&c| c >= -1e-6), "{r:?}");
        // luminosità di OKLab mantenuta
        assert!((rec2020_a_oklab(r)[0] - rec2020_a_oklab(fuori)[0]).abs() < 5e-3);
    }
}
