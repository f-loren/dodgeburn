//! Ritaglio e raddrizzatura (S2, L1): convenzioni, geometria, e parità fra GPU e riferimento su CPU.
//! Foto sintetiche, nessuna foto vera. Nelle azioni di GitHub DODGEBURN_SOFTWARE=1.

use dodgeburn_motore::immagine::Immagine;
use dodgeburn_motore::ritaglio::{Rapporto, Ritaglio};
use dodgeburn_motore::vista::Vista;
use dodgeburn_motore::{Motore, software_da_ambiente};

fn immagine(l: u32, a: u32, f: impl Fn(u32, u32) -> [f32; 3]) -> Immagine {
    let rgb = (0..a)
        .flat_map(|y| (0..l).flat_map(move |x| [x, y]))
        .collect::<Vec<_>>();
    let rgb = rgb.chunks_exact(2).flat_map(|c| f(c[0], c[1])).collect();
    Immagine {
        larghezza: l,
        altezza: a,
        rgb,
        avviso: None,
        vista: Vista::Passthrough,
        bianco: None,
    }
}

/// Ogni pixel ha un valore suo: l'identità e i quarti si riconoscono pixel per pixel.
fn numerata(l: u32, a: u32) -> Immagine {
    immagine(l, a, |x, y| [x as f32, y as f32, (y * l + x) as f32])
}

fn al_pixel(img: &Immagine, x: u32, y: u32) -> [f32; 3] {
    let i = ((y * img.larghezza + x) * 3) as usize;
    [img.rgb[i], img.rgb[i + 1], img.rgb[i + 2]]
}

#[test]
fn il_ritaglio_intero_non_cambia_nulla() {
    let foto = numerata(13, 7);
    let r = Ritaglio::intero(13, 7);
    assert!(r.e_intero(13, 7));
    let fuori = r.applica(&foto);
    assert_eq!((fuori.larghezza, fuori.altezza), (13, 7));
    assert_eq!(fuori.rgb, foto.rgb);
}

#[test]
fn un_rettangolo_dritto_copia_i_pixel() {
    let foto = numerata(20, 12);
    let r = Ritaglio {
        cx: 8.0,
        cy: 5.0,
        larghezza: 6.0,
        altezza: 4.0,
        ..Ritaglio::intero(20, 12)
    };
    let fuori = r.applica(&foto);
    assert_eq!((fuori.larghezza, fuori.altezza), (6, 4));
    // angolo in alto a sinistra: (8 − 3, 5 − 2) = (5, 3)
    assert_eq!(al_pixel(&fuori, 0, 0), al_pixel(&foto, 5, 3));
    assert_eq!(al_pixel(&fuori, 5, 3), al_pixel(&foto, 10, 6));
}

#[test]
fn i_quarti_girano_in_senso_orario_e_in_modo_esatto() {
    let foto = numerata(5, 3);
    let mut r = Ritaglio::intero(5, 3);
    r.ruota(1);
    assert_eq!(r.dimensioni(), (3, 5));
    let uno = r.applica(&foto);
    assert_eq!((uno.larghezza, uno.altezza), (3, 5));
    // in alto a sinistra della foto va in alto a destra, in basso a sinistra va in alto a sinistra
    assert_eq!(al_pixel(&uno, 2, 0), al_pixel(&foto, 0, 0));
    assert_eq!(al_pixel(&uno, 0, 0), al_pixel(&foto, 0, 2));
    assert_eq!(al_pixel(&uno, 2, 4), al_pixel(&foto, 4, 0));
    // quattro quarti sono l'identità, −1 è tre quarti
    r.ruota(3);
    assert_eq!(r.quarti, 0);
    assert_eq!(r.applica(&foto).rgb, foto.rgb);
    r.ruota(-1);
    assert_eq!(r.quarti, 3);
    let tre = r.applica(&foto);
    assert_eq!(al_pixel(&tre, 0, 4), al_pixel(&foto, 0, 0));
}

#[test]
fn un_angolo_positivo_gira_il_contenuto_in_senso_orario() {
    // un punto chiaro a destra del centro scende
    let foto = immagine(101, 101, |x, y| {
        let v = if (x as i32 - 80).abs() <= 2 && (y as i32 - 50).abs() <= 2 {
            1.0
        } else {
            0.0
        };
        [v; 3]
    });
    let mut r = Ritaglio::intero(101, 101);
    r.angolo = 10.0;
    let fuori = r.applica(&foto);
    // baricentro delle righe del punto: a 30 pixel dal centro, 10° lo portano 5 pixel più in basso
    let (mut somma, mut peso) = (0.0, 0.0);
    for y in 0..101 {
        for x in 60..101 {
            let v = al_pixel(&fuori, x, y)[0];
            somma += v * y as f32;
            peso += v;
        }
    }
    let y_medio = somma / peso;
    assert!(
        (y_medio - 55.2).abs() < 0.5,
        "il punto doveva scendere a 55,2, è a {y_medio}"
    );
}

#[test]
fn un_piano_inclinato_si_campiona_esattamente() {
    // l'interpolazione bilineare di una funzione lineare è esatta: ogni pixel d'uscita deve valere la funzione
    // nel punto della foto che gli spetta, calcolato qui con seno e coseno
    let f = |x: f32, y: f32| 0.5 + 0.01 * x - 0.007 * y;
    let foto = immagine(120, 90, |x, y| [f(x as f32 + 0.5, y as f32 + 0.5); 3]);
    let r = Ritaglio {
        cx: 60.0,
        cy: 45.0,
        larghezza: 50.0,
        altezza: 30.0,
        angolo: 12.0,
        quarti: 0,
        rapporto: Rapporto::Libero,
    };
    let fuori = r.applica(&foto);
    let (s, c) = 12f32.to_radians().sin_cos();
    for (u, v) in [(0, 0), (49, 0), (10, 20), (49, 29), (25, 15)] {
        let (dx, dy) = (u as f32 + 0.5 - 25.0, v as f32 + 0.5 - 15.0);
        // la foto ruota in senso orario di 12°: l'uscita campiona la foto ruotata all'indietro
        let (x, y) = (60.0 + c * dx + s * dy, 45.0 - s * dx + c * dy);
        let atteso = f(x, y);
        let dato = al_pixel(&fuori, u, v)[0];
        assert!(
            (dato - atteso).abs() < 1e-4,
            "({u},{v}): {dato} invece di {atteso}"
        );
    }
}

#[test]
fn il_rettangolo_massimo_sta_dentro_ed_e_il_piu_grande() {
    for (l, a) in [(6000, 4000), (4000, 6000), (1000, 1000)] {
        for angolo in [0.0, 1.8, -7.5, 30.0, 45.0, -45.0] {
            for rapporto in [
                Rapporto::Libero,
                Rapporto::Fisso(1.5),
                Rapporto::Fisso(1.0),
                Rapporto::Fisso(16.0 / 9.0),
            ] {
                let r = Ritaglio::massimo(l, a, angolo, rapporto);
                assert!(r.dentro(l, a), "{l}×{a} a {angolo}° con {rapporto:?}");
                let mut piu = r;
                piu.larghezza *= 1.01;
                piu.altezza *= 1.01;
                assert!(
                    !piu.dentro(l, a),
                    "non è il più grande: {l}×{a} a {angolo}° con {rapporto:?}"
                );
                if let Rapporto::Fisso(f) = rapporto {
                    assert!((r.larghezza / r.altezza - f).abs() < 1e-4);
                }
            }
        }
    }
}

#[test]
fn raddrizzare_riporta_il_rettangolo_dentro_e_tiene_il_rapporto() {
    let mut r = Ritaglio::intero(300, 200);
    r.imposta_rapporto(Rapporto::Fisso(1.5));
    r.imposta_angolo(20.0, 300, 200);
    assert!(r.dentro(300, 200));
    assert!((r.larghezza / r.altezza - 1.5).abs() < 1e-4);
    // fuori misura: si limita a ±45°; NaN vale zero
    r.imposta_angolo(80.0, 300, 200);
    assert_eq!(r.angolo, 45.0);
    r.imposta_angolo(f32::NAN, 300, 200);
    assert_eq!(r.angolo, 0.0);
}

#[test]
fn rapporto_fisso_e_libero() {
    let mut r = Ritaglio::intero(400, 300);
    r.imposta_rapporto(Rapporto::Fisso(1.0));
    assert_eq!((r.larghezza, r.altezza), (300.0, 300.0));
    assert_eq!((r.cx, r.cy), (200.0, 150.0));
    r.imposta_larghezza(100.0);
    assert_eq!(r.altezza, 100.0);
    r.imposta_rapporto(Rapporto::Libero);
    r.imposta_altezza(50.0);
    assert_eq!((r.larghezza, r.altezza), (100.0, 50.0));
    // un rettangolo spinto fuori dal bordo rientra senza cambiare misura
    r.cx = 9999.0;
    r.riporta_dentro(400, 300);
    assert_eq!((r.cx, r.larghezza), (350.0, 100.0));
}

#[test]
fn le_coordinate_seguono_la_scala_della_foto() {
    // L1: la stessa regione sulla foto intera e sulla copia ridotta alla metà
    let r = Ritaglio {
        cx: 100.0,
        cy: 80.0,
        larghezza: 60.0,
        altezza: 40.0,
        angolo: 5.0,
        ..Ritaglio::intero(200, 160)
    };
    let m = r.in_scala(0.5);
    assert_eq!(
        (m.cx, m.cy, m.larghezza, m.altezza, m.angolo),
        (50.0, 40.0, 30.0, 20.0, 5.0)
    );
}

fn motore() -> Motore {
    Motore::nuovo(software_da_ambiente()).expect("nessun adattatore wgpu")
}

#[test]
fn la_gpu_da_lo_stesso_della_cpu() {
    let motore = motore();
    // foto con dettaglio fine e luci alte, così gli errori d'interpolazione si vedono
    let foto = immagine(97, 83, |x, y| {
        let s = ((x * 7 + y * 13) % 17) as f32 / 16.0;
        [x as f32 / 96.0 * 4.0, y as f32 / 82.0 + s, s * 0.3]
    });
    let casi = [
        ("intero", Ritaglio::intero(97, 83)),
        (
            "rettangolo",
            Ritaglio {
                cx: 40.0,
                cy: 30.0,
                larghezza: 31.0,
                altezza: 22.0,
                ..Ritaglio::intero(97, 83)
            },
        ),
        (
            "quarti",
            Ritaglio {
                quarti: 3,
                ..Ritaglio::intero(97, 83)
            },
        ),
        (
            "angolo",
            Ritaglio {
                angolo: 17.3,
                ..Ritaglio::massimo(97, 83, 17.3, Rapporto::Libero)
            },
        ),
        (
            "angolo e quarti",
            Ritaglio {
                quarti: 1,
                ..Ritaglio::massimo(97, 83, -23.0, Rapporto::Fisso(1.5))
            },
        ),
        (
            "oltre i bordi",
            Ritaglio {
                angolo: 30.0,
                ..Ritaglio::intero(97, 83)
            },
        ),
    ];
    for (nome, r) in casi {
        let cpu = r.applica(&foto);
        for (tetto, bande) in [
            (u64::MAX / 4, "una banda"),
            (97 * 12 * 5, "bande di 5 righe"),
        ] {
            let gpu = motore.ritaglia_a_bande(&foto, &r, tetto).unwrap();
            assert_eq!(
                (gpu.larghezza, gpu.altezza),
                (cpu.larghezza, cpu.altezza),
                "{nome}, {bande}"
            );
            let peggio = gpu
                .rgb
                .iter()
                .zip(&cpu.rgb)
                .map(|(g, c)| (g - c).abs() / c.abs().max(1.0))
                .fold(0.0, f32::max);
            assert!(peggio < 1e-4, "{nome}, {bande}: scarto {peggio}");
        }
    }
}
