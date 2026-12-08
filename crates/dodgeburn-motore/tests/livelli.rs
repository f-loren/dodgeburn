//! Prove dei livelli su GPU: C3 (documento con 5 livelli composto su GPU e su CPU, ΔE2000 massimo sotto 1) e L2
//! (ogni metodo di fusione uguale alla formula W3C entro 1 livello su 65 535). Nelle azioni di GitHub DODGEBURN_SOFTWARE=1.

use dodgeburn_motore::colore::{D65_XYZ, REC2020_A_XYZ, Rgb, per};
use dodgeburn_motore::immagine::Immagine;
use dodgeburn_motore::livelli::{Contenuto, Documento, Fusione, Livello, Pixel};
use dodgeburn_motore::maschere::{Forma, Maschera, Operazione, Parte, Tratto};
use dodgeburn_motore::regolazioni::Regolazioni;
use dodgeburn_motore::{Motore, software_da_ambiente};
use std::sync::Arc;

/// Foto senza foto vere: tinte e croma in giro, luce da −7 a +2 stop con un po' di rumore.
fn foto(l: usize, a: usize, seme: u32) -> Immagine {
    let mut seme = seme;
    let mut rgb = Vec::with_capacity(l * a * 3);
    for y in 0..a {
        for x in 0..l {
            seme = seme.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let rumore = (seme >> 16) as f32 / 65535.0;
            let luce = 0.1845 * (-7.0 + 9.0 * (x as f32 / (l - 1) as f32) + 0.4 * rumore).exp2();
            let tinta = y as f32 / a as f32 * std::f32::consts::TAU;
            let croma = 0.9 * (y % 7) as f32 / 6.0;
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

fn lab(rgb: Rgb) -> [f64; 3] {
    let xyz = per(&REC2020_A_XYZ, rgb);
    let f = |t: f32| {
        let t = f64::from(t.max(0.0));
        if t > 216.0 / 24389.0 {
            t.cbrt()
        } else {
            (24389.0 / 27.0 * t + 16.0) / 116.0
        }
    };
    let (x, y, z) = (
        f(xyz[0] / D65_XYZ[0]),
        f(xyz[1] / D65_XYZ[1]),
        f(xyz[2] / D65_XYZ[2]),
    );
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

/// CIEDE2000 (Sharma, Wu, Dalal 2005).
fn de2000(p: [f64; 3], q: [f64; 3]) -> f64 {
    let (l1, a1, b1) = (p[0], p[1], p[2]);
    let (l2, a2, b2) = (q[0], q[1], q[2]);
    let pow7 = |v: f64| v.powi(7);
    let cm = (a1.hypot(b1) + a2.hypot(b2)) / 2.0;
    let g = 0.5 * (1.0 - (pow7(cm) / (pow7(cm) + pow7(25.0))).sqrt());
    let (a1p, a2p) = ((1.0 + g) * a1, (1.0 + g) * a2);
    let (c1, c2) = (a1p.hypot(b1), a2p.hypot(b2));
    let ang = |b: f64, a: f64| {
        if a == 0.0 && b == 0.0 {
            0.0
        } else {
            b.atan2(a).to_degrees().rem_euclid(360.0)
        }
    };
    let (h1, h2) = (ang(b1, a1p), ang(b2, a2p));
    let senza_croma = c1 * c2 == 0.0;
    let dh = if senza_croma {
        0.0
    } else if (h2 - h1).abs() <= 180.0 {
        h2 - h1
    } else if h2 <= h1 {
        h2 - h1 + 360.0
    } else {
        h2 - h1 - 360.0
    };
    let dh_grande = 2.0 * (c1 * c2).sqrt() * (dh.to_radians() / 2.0).sin();
    let (lm, cmp) = ((l1 + l2) / 2.0, (c1 + c2) / 2.0);
    let hm = if senza_croma {
        h1 + h2
    } else if (h1 - h2).abs() <= 180.0 {
        (h1 + h2) / 2.0
    } else if h1 + h2 < 360.0 {
        (h1 + h2 + 360.0) / 2.0
    } else {
        (h1 + h2 - 360.0) / 2.0
    };
    let t = 1.0 - 0.17 * (hm - 30.0).to_radians().cos()
        + 0.24 * (2.0 * hm).to_radians().cos()
        + 0.32 * (3.0 * hm + 6.0).to_radians().cos()
        - 0.20 * (4.0 * hm - 63.0).to_radians().cos();
    let dtheta = 30.0 * (-((hm - 275.0) / 25.0).powi(2)).exp();
    let rc = 2.0 * (pow7(cmp) / (pow7(cmp) + pow7(25.0))).sqrt();
    let sl = 1.0 + 0.015 * (lm - 50.0).powi(2) / (20.0 + (lm - 50.0).powi(2)).sqrt();
    let (sc, sh) = (1.0 + 0.045 * cmp, 1.0 + 0.015 * cmp * t);
    let rt = -(2.0 * dtheta).to_radians().sin() * rc;
    let (x, y, z) = ((l2 - l1) / sl, (c2 - c1) / sc, dh_grande / sh);
    (x * x + y * y + z * z + rt * y * z).sqrt()
}

fn de_massimo(a: &[f32], b: &[f32]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.chunks_exact(3)
        .zip(b.chunks_exact(3))
        .map(|(x, y)| de2000(lab([x[0], x[1], x[2]]), lab([y[0], y[1], y[2]])))
        .fold(0.0, f64::max)
}

#[test]
fn de2000_torna_sui_valori_pubblicati() {
    // Sharma et al., tabella dei dati di prova, coppie 1-3
    for (p, q, atteso) in [
        ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
        ([50.0, 3.1571, -77.2803], [50.0, 0.0, -82.7485], 2.8615),
        ([50.0, 2.8361, -74.0200], [50.0, 0.0, -82.7485], 3.4412),
    ] {
        let d = de2000(p, q);
        assert!((d - atteso).abs() < 1e-3, "{d} invece di {atteso}");
    }
}

fn motore() -> Motore {
    Motore::nuovo(software_da_ambiente()).expect("nessun adattatore wgpu")
}

fn livello(nome: &str, contenuto: Contenuto, opacita: f32, fusione: Fusione) -> Livello {
    Livello {
        opacita,
        fusione,
        ..Livello::nuovo(nome, contenuto)
    }
}

fn pixel(
    l: usize,
    a: usize,
    seme: u32,
    centro: (f32, f32),
    scala: f32,
    rotazione: f32,
) -> Contenuto {
    Contenuto::Pixel(Pixel {
        immagine: Arc::new(foto(l, a, seme)),
        centro,
        scala,
        rotazione,
    })
}

/// Il documento della prova C3: un fondo e cinque livelli (tre di pixel mossi, ruotati e ingranditi, due di regolazione).
fn documento_a_cinque_livelli() -> Documento {
    let mut d = Documento::nuovo(foto(97, 83, 12345));
    d.livelli = vec![
        livello(
            "pixel 1",
            pixel(61, 47, 7, (30.0, 40.0), 1.3, 20.0),
            0.8,
            Fusione::Moltiplica,
        ),
        livello(
            "luce e colore",
            Contenuto::Regolazione(Regolazioni {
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
            }),
            0.9,
            Fusione::Normale,
        ),
        livello(
            "pixel 2",
            pixel(80, 60, 99, (70.0, 30.0), 0.7, -35.0),
            1.0,
            Fusione::LuceSoffusa,
        ),
        livello(
            "colore",
            Contenuto::Regolazione(Regolazioni {
                saturazione: 40.0,
                ..Default::default()
            }),
            1.0,
            Fusione::Sovrapponi,
        ),
        livello(
            "pixel 3",
            pixel(97, 83, 5, (48.5, 41.5), 1.0, 0.0),
            0.5,
            Fusione::Scolora,
        ),
    ];
    d
}

#[test]
fn c3_cinque_livelli_su_gpu_e_su_cpu() {
    let d = documento_a_cinque_livelli();
    let cpu = d.compone();
    let gpu = motore().compone(&d).unwrap();
    assert_eq!(gpu.len(), cpu.len());
    // la prova non vale se i livelli non muovono la foto
    assert!(
        de_massimo(&d.fondo.rgb, &cpu) > 5.0,
        "il riferimento muove la foto di poco"
    );
    let de = de_massimo(&cpu, &gpu);
    println!("5 livelli: ΔE2000 massimo {de:.4}");
    assert!(de < 1.0, "ΔE2000 massimo {de}");
}

#[test]
fn le_bande_danno_lo_stesso_del_documento_intero() {
    let d = documento_a_cinque_livelli();
    let m = motore();
    // 97 pixel × 12 byte × 7 righe: bande da 7 righe, l'ultima più corta
    assert_eq!(
        m.compone(&d).unwrap(),
        m.compone_a_bande(&d, 97 * 12 * 7).unwrap()
    );
}

#[test]
fn senza_livelli_il_documento_e_il_fondo() {
    let d = Documento::nuovo(foto(33, 20, 1));
    assert_eq!(motore().compone(&d).unwrap(), d.fondo.rgb);
}

/// Le formule di W3C Compositing and Blending Level 1, scritte come nel testo (multiply, screen, hard-light).
fn w3c(modo: Fusione, cb: f32, cs: f32) -> f32 {
    let multiply = |cb: f32, cs: f32| cb * cs;
    let screen = |cb: f32, cs: f32| cb + cs - cb * cs;
    let hard_light = |cb: f32, cs: f32| {
        if cs <= 0.5 {
            multiply(cb, 2.0 * cs)
        } else {
            screen(cb, 2.0 * cs - 1.0)
        }
    };
    match modo {
        Fusione::Normale => cs,
        Fusione::Moltiplica => multiply(cb, cs),
        Fusione::Scolora => screen(cb, cs),
        Fusione::Sovrapponi => hard_light(cs, cb),
        Fusione::LuceSoffusa => {
            if cs <= 0.5 {
                cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
            } else {
                let d = if cb <= 0.25 {
                    ((16.0 * cb - 12.0) * cb + 4.0) * cb
                } else {
                    cb.sqrt()
                };
                cb + (2.0 * cs - 1.0) * (d - cb)
            }
        }
        Fusione::Schiarisci => cb.max(cs),
        Fusione::Scurisci => cb.min(cs),
    }
}

#[test]
fn l2_ogni_fusione_e_uguale_alla_formula_di_w3c() {
    // due immagini che fanno incontrare ogni coppia di valori: fondo cresce a destra, livello cresce in basso
    let (l, a) = (64usize, 64usize);
    let valori = |per_colonna: bool, sfasa: f32| -> Vec<f32> {
        (0..l * a)
            .flat_map(|i| {
                let t = if per_colonna { i % l } else { i / l } as f32 / (l - 1) as f32;
                [t, (t + sfasa).fract(), 1.0 - t]
            })
            .collect()
    };
    let immagine = |rgb| Immagine {
        larghezza: l as u32,
        altezza: a as u32,
        rgb,
        avviso: None,
        vista: dodgeburn_motore::vista::Vista::Passthrough,
        bianco: None,
    };
    let m = motore();
    for modo in [
        Fusione::Normale,
        Fusione::Moltiplica,
        Fusione::Scolora,
        Fusione::Sovrapponi,
        Fusione::LuceSoffusa,
        Fusione::Schiarisci,
        Fusione::Scurisci,
    ] {
        let fondo = immagine(valori(true, 0.3));
        let sopra = Arc::new(immagine(valori(false, 0.6)));
        let mut d = Documento::nuovo(fondo);
        let p = Pixel::centrata(sopra.clone(), &d.fondo);
        d.livelli.push(livello("l", Contenuto::Pixel(p), 1.0, modo));
        let gpu = m.compone(&d).unwrap();
        let cpu = d.compone();
        let mut peggiore = 0.0f32;
        for (k, (g, c)) in gpu.iter().zip(&cpu).enumerate() {
            let atteso = w3c(modo, d.fondo.rgb[k], sopra.rgb[k]);
            peggiore = peggiore.max((g - atteso).abs()).max((c - atteso).abs());
        }
        println!("{modo:?}: scarto massimo {peggiore:e}");
        assert_ne!(
            gpu, d.fondo.rgb,
            "{modo:?}: il livello non ha cambiato niente"
        );
        // un livello su 65 535
        assert!(peggiore <= 1.0 / 65535.0, "{modo:?}: scarto {peggiore}");
    }
}

/// Tre maschere diverse, una per livello: pennello con gomma, sfumatura lineare meno un'ellisse, ellisse invertita.
fn con_maschere(mut d: Documento) -> Documento {
    let parte = |forma, operazione| Parte {
        forma,
        operazione,
        inverti: false,
    };
    let tratto = |punti: &[(f32, f32)], gomma| Tratto {
        punti: punti.to_vec(),
        raggio: 0.12,
        morbidezza: 0.5,
        flusso: 0.7,
        gomma,
    };
    let ellisse = Forma::Radiale {
        centro: (0.5, 0.4),
        raggio: (0.3, 0.2),
        rotazione: 25.0,
        morbidezza: 0.3,
    };
    d.livelli[0].maschera = Some(Maschera {
        parti: vec![parte(
            Forma::Pennello(vec![
                tratto(&[(0.1, 0.2), (0.6, 0.5), (0.9, 0.3)], false),
                tratto(&[(0.5, 0.4)], true),
            ]),
            Operazione::Somma,
        )],
        inverti: false,
    });
    d.livelli[1].maschera = Some(Maschera {
        parti: vec![
            parte(
                Forma::Lineare {
                    inizio: (0.0, 0.1),
                    fine: (0.8, 0.7),
                },
                Operazione::Somma,
            ),
            parte(ellisse.clone(), Operazione::Sottrai),
        ],
        inverti: false,
    });
    d.livelli[3].maschera = Some(Maschera {
        parti: vec![parte(ellisse, Operazione::Somma)],
        inverti: true,
    });
    d
}

#[test]
fn maschere_su_gpu_e_su_cpu() {
    let senza = documento_a_cinque_livelli();
    let d = con_maschere(documento_a_cinque_livelli());
    let (cpu, gpu) = (d.compone(), motore().compone(&d).unwrap());
    // la prova non vale se le maschere non cambiano il risultato
    let cambia = de_massimo(&senza.compone(), &cpu);
    assert!(cambia > 3.0, "le maschere muovono il risultato di {cambia}");
    let de = de_massimo(&cpu, &gpu);
    println!("maschere: ΔE2000 massimo {de:.4}, scarto dalle stesse senza maschere {cambia:.2}");
    assert!(de < 1.0, "ΔE2000 massimo {de}");
    // a bande di 7 righe (l'ultima più corta) dà lo stesso della foto intera
    assert_eq!(
        motore().compone(&d).unwrap(),
        motore().compone_a_bande(&d, 97 * 12 * 7).unwrap()
    );
}

/// Maschere che guardano i pixel sotto il livello, mescolate alle geometriche: luminanza con una geometrica prima e
/// una dopo (due piani), colore con inverti, luminanza e colore su un livello di pixel.
fn con_maschere_di_immagine(mut d: Documento) -> Documento {
    let parte = |forma, operazione, inverti| Parte {
        forma,
        operazione,
        inverti,
    };
    let lineare = |x0: f32, x1: f32| Forma::Lineare {
        inizio: (x0, 0.0),
        fine: (x1, 0.0),
    };
    let luminanza = |da, a, morbidezza| Forma::Luminanza { da, a, morbidezza };
    let colore = |centro, tolleranza, morbidezza| Forma::Colore {
        centro,
        tolleranza,
        morbidezza,
    };
    d.livelli[1].maschera = Some(Maschera {
        parti: vec![
            parte(lineare(0.9, 0.1), Operazione::Somma, false),
            parte(luminanza(0.3, 0.7, 0.1), Operazione::Sottrai, false),
            parte(lineare(0.1, 0.4), Operazione::Somma, false),
        ],
        inverti: false,
    });
    d.livelli[2].maschera = Some(Maschera {
        parti: vec![
            parte(luminanza(0.2, 0.8, 0.15), Operazione::Somma, false),
            parte(
                colore([0.2, 0.12, 0.1], 0.08, 0.05),
                Operazione::Sottrai,
                true,
            ),
        ],
        inverti: false,
    });
    d.livelli[3].maschera = Some(Maschera {
        parti: vec![parte(
            colore([0.2, 0.12, 0.1], 0.1, 0.1),
            Operazione::Somma,
            false,
        )],
        inverti: true,
    });
    d
}

#[test]
fn maschere_di_luminanza_e_di_colore_su_gpu_e_su_cpu() {
    let senza = documento_a_cinque_livelli();
    let d = con_maschere_di_immagine(documento_a_cinque_livelli());
    let (cpu, gpu) = (d.compone(), motore().compone(&d).unwrap());
    let cambia = de_massimo(&senza.compone(), &cpu);
    assert!(cambia > 3.0, "le maschere muovono il risultato di {cambia}");
    let de = de_massimo(&cpu, &gpu);
    println!(
        "luminanza e colore: ΔE2000 massimo {de:.4}, scarto dalle stesse senza maschere {cambia:.2}"
    );
    assert!(de < 1.0, "ΔE2000 massimo {de}");
    // le maschere di immagine non sono né vuote né piene: lasciano fuori e prendono parti vere della foto
    for i in [1, 2, 3] {
        let m = d.livelli[i].maschera.as_ref().unwrap();
        let piano = m.rasterizza(97, 83, &d.fondo.rgb);
        let media = piano.iter().sum::<f32>() / piano.len() as f32;
        assert!(
            (0.05..0.95).contains(&media),
            "livello {i}: copertura media {media}"
        );
    }
    // e la GPU le legge davvero: con una tolleranza doppia il risultato cambia
    let mut d = d;
    if let Forma::Colore { tolleranza, .. } =
        &mut d.livelli[3].maschera.as_mut().unwrap().parti[0].forma
    {
        *tolleranza *= 2.0;
    }
    let de_largo = de_massimo(&gpu, &motore().compone(&d).unwrap());
    assert!(de_largo > 1.0, "la tolleranza non conta: {de_largo}");
    // le bande, che qui hanno più piani per livello, danno lo stesso della foto intera
    assert_eq!(
        motore().compone(&d).unwrap(),
        motore().compone_a_bande(&d, 97 * 4 * 3 * 7).unwrap()
    );
}

#[test]
fn la_maschera_decide_dove_il_livello_agisce() {
    // livello di regolazione (+2 stop) con sfumatura lineare da x = 0,2 a x = 0,8 su un documento di 100 pixel
    let mut d = Documento::nuovo(foto(100, 20, 3));
    let mut l = livello(
        "luce",
        Contenuto::Regolazione(Regolazioni {
            esposizione: 2.0,
            ..Default::default()
        }),
        1.0,
        Fusione::Normale,
    );
    l.maschera = Some(Maschera {
        parti: vec![Parte {
            forma: Forma::Lineare {
                inizio: (0.2, 0.0),
                fine: (0.8, 0.0),
            },
            operazione: Operazione::Somma,
            inverti: false,
        }],
        inverti: false,
    });
    d.livelli.push(l.clone());
    let con = d.compone();
    d.livelli[0].maschera = None;
    let piena = d.compone();
    let i = |x: usize| (5 * 100 + x) * 3;
    // prima dell'inizio la maschera è 1: come senza; dopo la fine è 0: la foto com'era
    assert_eq!(con[i(5)..i(5) + 3], piena[i(5)..i(5) + 3]);
    assert_eq!(con[i(95)..i(95) + 3], d.fondo.rgb[i(95)..i(95) + 3]);
    // a metà il risultato sta fra i due, a mezza opacità (maschera 0,508 a x = 49)
    let (fondo, tutto, meta) = (d.fondo.rgb[i(49) + 1], piena[i(49) + 1], con[i(49) + 1]);
    let atteso = fondo + (tutto - fondo) * 0.508;
    assert!(
        (meta - atteso).abs() < 1e-3 * atteso.max(1.0),
        "{meta} invece di {atteso}"
    );
    // una maschera senza parti spegne il livello
    d.livelli[0].maschera = Some(Maschera::default());
    assert_eq!(d.compone(), d.fondo.rgb);
}
