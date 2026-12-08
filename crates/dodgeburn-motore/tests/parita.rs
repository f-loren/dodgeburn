//! Parità fra la GPU e il riferimento su CPU (prova C3 della SPEC, per le regolazioni): la stessa foto sviluppata
//! dallo shader e da `Regolazioni::applica` deve dare lo stesso colore. Nelle azioni di GitHub DODGEBURN_SOFTWARE=1.

use dodgeburn_motore::colore::{REC2020_A_SRGB, per, srgb_codifica};
use dodgeburn_motore::immagine::Immagine;
use dodgeburn_motore::istogramma::Istogramma;
use dodgeburn_motore::regolazioni::Regolazioni;
use dodgeburn_motore::{Motore, software_da_ambiente};

/// Foto di prova senza foto vere: una gamma di tinte, croma e luce da −7 a +2 stop, con grigi, neri e bianchi.
fn foto() -> Immagine {
    foto_di(97, 83)
}

fn foto_di(l: usize, a: usize) -> Immagine {
    let mut seme = 12345u32;
    let mut rgb = Vec::with_capacity(l * a * 3);
    for y in 0..a {
        for x in 0..l {
            seme = seme.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let rumore = (seme >> 16) as f32 / 65535.0;
            let luce = 0.1845 * (-7.0 + 9.0 * (x as f32 / (l - 1) as f32) + 0.4 * rumore).exp2();
            let tinta = y as f32 / a as f32 * std::f32::consts::TAU;
            let croma = if y % 11 == 0 {
                0.0
            } else {
                0.9 * (y % 7) as f32 / 6.0
            };
            let c = |fase: f32| (luce * (1.0 + croma * (tinta + fase).cos())).max(0.0);
            rgb.extend([c(0.0), c(2.094), c(4.188)]);
        }
    }
    Immagine {
        larghezza: l as u32,
        altezza: a as u32,
        rgb,
        avviso: None,
        vista: dodgeburn_motore::vista::Vista::Passthrough,
        bianco: None,
    }
}

/// Differenza massima in livelli a 8 bit sRGB: ciò che vedrebbe chi guarda la foto.
fn scarto(a: &[f32], b: &[f32]) -> (f32, f32) {
    let enc = |p: &[f32]| {
        per(&REC2020_A_SRGB, [p[0], p[1], p[2]]).map(|v| 255.0 * srgb_codifica(v.clamp(0.0, 1.0)))
    };
    let d: Vec<f32> = a
        .chunks_exact(3)
        .zip(b.chunks_exact(3))
        .flat_map(|(x, y)| {
            let (p, q) = (enc(x), enc(y));
            [
                (p[0] - q[0]).abs(),
                (p[1] - q[1]).abs(),
                (p[2] - q[2]).abs(),
            ]
        })
        .collect();
    (
        d.iter().copied().fold(0.0, f32::max),
        d.iter().sum::<f32>() / d.len() as f32,
    )
}

#[test]
fn la_gpu_da_lo_stesso_della_cpu() {
    let motore = Motore::nuovo(software_da_ambiente()).expect("nessun adattatore wgpu");
    let neutra = Regolazioni::default();
    let casi = [
        ("neutra", neutra),
        (
            "bianco ed esposizione",
            Regolazioni {
                temperatura: 40.0,
                tinta: -25.0,
                esposizione: 0.8,
                ..neutra
            },
        ),
        (
            "colore",
            Regolazioni {
                saturazione: 60.0,
                vividezza: 80.0,
                ..neutra
            },
        ),
        (
            "colore in meno",
            Regolazioni {
                saturazione: -50.0,
                vividezza: -70.0,
                ..neutra
            },
        ),
        (
            "luci e ombre",
            Regolazioni {
                alte_luci: -70.0,
                ombre: 80.0,
                ..neutra
            },
        ),
        (
            "contrasto",
            Regolazioni {
                contrasto: 65.0,
                ..neutra
            },
        ),
        (
            "contrasto in meno",
            Regolazioni {
                contrasto: -65.0,
                ..neutra
            },
        ),
        (
            "punto nero",
            Regolazioni {
                punto_nero: -60.0,
                ..neutra
            },
        ),
        (
            "punto nero in più",
            Regolazioni {
                punto_nero: 70.0,
                ..neutra
            },
        ),
        (
            "luminosità",
            Regolazioni {
                luminosita: 55.0,
                ..neutra
            },
        ),
        (
            "tutto insieme",
            Regolazioni {
                temperatura: -20.0,
                tinta: 10.0,
                esposizione: -0.5,
                saturazione: 30.0,
                vividezza: 40.0,
                contrasto: 35.0,
                alte_luci: -40.0,
                ombre: 50.0,
                punto_nero: -20.0,
                luminosita: 25.0,
            },
        ),
    ];
    for (nome, r) in casi {
        let mut cpu = foto();
        cpu.regola(&r);
        let gpu = motore.sviluppa(&foto(), &r).unwrap();
        assert_eq!(gpu.len(), cpu.rgb.len());
        // la prova non vale se la regolazione non cambia nulla: il riferimento deve muovere la foto
        if nome != "neutra" {
            let (mosso, _) = scarto(&foto().rgb, &cpu.rgb);
            assert!(
                mosso >= 5.0,
                "{nome}: il riferimento muove la foto di soli {mosso} livelli"
            );
        }
        let (massimo, medio) = scarto(&cpu.rgb, &gpu);
        println!("{nome}: scarto massimo {massimo:.3} livelli, medio {medio:.4}");
        assert!(
            massimo <= 1.0 && medio < 0.05,
            "{nome}: scarto massimo {massimo}, medio {medio}"
        );
    }
}

/// Le bande di righe non cambiano il risultato: guida e posizione restano quelle della foto intera.
#[test]
fn le_bande_danno_lo_stesso_della_foto_intera() {
    let motore = Motore::nuovo(software_da_ambiente()).expect("nessun adattatore wgpu");
    let r = Regolazioni {
        ombre: 60.0,
        alte_luci: -50.0,
        contrasto: 30.0,
        saturazione: 20.0,
        ..Default::default()
    };
    let intera = motore.sviluppa(&foto(), &r).unwrap();
    // 97 pixel × 12 byte × 7 righe: bande da 7 righe, l'ultima più corta
    let analisi = dodgeburn_motore::toni::analizza(&foto().rgb, 97, 83);
    let a_bande = motore
        .sviluppa_a_bande(&foto(), &r, Some(&analisi), 97 * 12 * 7)
        .unwrap();
    assert_eq!(intera, a_bande);
}

/// Pixel che il conto della GPU mette in un codice diverso dal riferimento (al massimo un codice più in là,
/// per un arrotondamento al confine): metà della distanza fra i due istogrammi, canale per canale.
fn spostati(a: &Istogramma, b: &Istogramma) -> usize {
    a.canali
        .iter()
        .zip(&b.canali)
        .map(|(x, y)| {
            x.iter()
                .zip(y)
                .map(|(p, q)| p.abs_diff(*q) as usize)
                .sum::<usize>()
                / 2
        })
        .max()
        .unwrap()
}

/// L'istogramma contato dalla GPU è quello dei pixel sviluppati (stessi codici a 8 bit di `in_8bit`), anche a
/// bande, e con più gruppi di calcolo (foto più grande di 4096 pixel).
#[test]
fn l_istogramma_della_gpu_torna_con_il_riferimento() {
    let motore = Motore::nuovo(software_da_ambiente()).expect("nessun adattatore wgpu");
    let r = Regolazioni {
        esposizione: 0.7,
        contrasto: 30.0,
        saturazione: 40.0,
        ..Default::default()
    };
    for (l, a) in [(97, 83), (640, 480)] {
        let foto = foto_di(l, a);
        let analisi = dodgeburn_motore::toni::analizza(&foto.rgb, l, a);
        let (pixel, h) = motore
            .sviluppa_con_istogramma(&foto, &r, Some(&analisi))
            .unwrap();
        assert_eq!(
            pixel,
            motore.sviluppa_con(&foto, &r, Some(&analisi)).unwrap()
        );
        for canale in &h.canali {
            assert_eq!(
                canale.iter().sum::<u32>() as usize,
                l * a,
                "ogni pixel conta una volta"
            );
        }
        let cpu = Istogramma::da_pixel(&pixel);
        let diversi = spostati(&h, &cpu);
        println!("{l}×{a}: {diversi} pixel su {} in un codice vicino", l * a);
        assert!(
            diversi * 500 <= l * a,
            "{diversi} pixel su {} cambiano codice",
            l * a
        );
        // a bande (7 righe alla volta) si conta lo stesso
        let (_, a_bande) = motore
            .sviluppa_con_istogramma_a_bande(&foto, &r, Some(&analisi), (l * 12 * 7) as u64)
            .unwrap();
        assert_eq!(a_bande, h, "le bande non cambiano il conteggio");
    }
}

/// La sigmoide dei RAW fatta dallo shader dà lo stesso colore di `Vista::Sigmoide::applica`, anche con luci
/// molto sopra 1, neri e canali negativi, e l'istogramma conta la foto con la vista già applicata.
#[test]
fn la_vista_sigmoide_della_gpu_torna_con_la_cpu() {
    use dodgeburn_motore::vista::Vista;
    let motore = Motore::nuovo(software_da_ambiente()).expect("nessun adattatore wgpu");
    let mut foto = foto_di(97, 83);
    foto.vista = Vista::Sigmoide;
    for (i, v) in foto.rgb.iter_mut().enumerate() {
        *v *= 4.0;
        // un pixel su 50 ha un canale negativo, uno su 77 è nero e uno su 91 è oltre il bianco
        if i % 150 == 0 {
            *v = -0.05 * (1 + i % 3) as f32;
        } else if i % 231 == 0 {
            *v = 0.0;
        } else if i % 273 == 0 {
            *v = 30.0;
        }
    }
    for r in [
        Regolazioni::default(),
        Regolazioni {
            esposizione: 0.7,
            contrasto: 20.0,
            saturazione: 30.0,
            ..Default::default()
        },
    ] {
        let mut cpu = foto_con(&foto);
        cpu.regola(&r);
        let attesa: Vec<f32> = cpu
            .rgb
            .chunks_exact(3)
            .flat_map(|p| Vista::Sigmoide.applica([p[0], p[1], p[2]]))
            .collect();
        let analisi = dodgeburn_motore::toni::analizza(&foto.rgb, 97, 83);
        let (gpu, h) = motore
            .sviluppa_con_istogramma(&foto, &r, Some(&analisi))
            .unwrap();
        let (massimo, medio) = scarto(&attesa, &gpu);
        println!("sigmoide: scarto massimo {massimo:.3} livelli, medio {medio:.4}");
        assert!(massimo <= 1.0 && medio < 0.05, "{massimo} {medio}");
        // la vista cambia davvero la foto, e l'istogramma segue i pixel mostrati
        let (mosso, _) = scarto(&cpu.rgb, &gpu);
        assert!(mosso >= 20.0, "la sigmoide muove la foto di soli {mosso}");
        let diversi = spostati(&h, &Istogramma::da_pixel(&gpu));
        assert!(diversi * 500 <= 97 * 83, "{diversi} pixel cambiano codice");
    }
}

fn foto_con(f: &Immagine) -> Immagine {
    Immagine {
        larghezza: f.larghezza,
        altezza: f.altezza,
        rgb: f.rgb.clone(),
        avviso: None,
        vista: f.vista,
        bianco: None,
    }
}
