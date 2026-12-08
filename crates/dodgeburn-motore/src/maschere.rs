//! Maschere dei livelli (SPEC §3.4): sottomaschere che si sommano e si sottraggono. Qui le geometriche:
//! pennello (dimensione, morbidezza, flusso, gomma), sfumatura lineare e sfumatura radiale. Intervalli di luminanza
//! e di colore, oggetto al clic e Seleziona soggetto arrivano dopo, come altre `Forma`.
//!
//! Una maschera è una ricetta (punti e numeri, che nel sidecar occupano poco), non pixel: `rasterizza` ne fa un piano
//! di copertura da 0 a 1, un `f32` per pixel, che il riferimento su CPU e la GPU moltiplicano per l'opacità del livello.
//! Le coordinate sono in unità del lato lungo del documento, origine in alto a sinistra: la stessa maschera dà lo stesso
//! disegno sull'anteprima da 1600 px e sull'esportazione a piena risoluzione.
//!
//! shortcut: il piano si rifà per intero a ogni composizione, su un thread solo; con le piastrelle o sulla GPU quando
//! la misura sul Mac (24 MP) dirà che pesa.

/// Come una sottomaschera entra nella somma delle precedenti.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operazione {
    /// unione: `m + v − m·v`
    Somma,
    /// toglie: `m·(1 − v)`
    Sottrai,
}

/// Una pennellata: la linea spezzata dei punti, con la punta che si ripete lungo di essa.
#[derive(Clone, Debug, PartialEq)]
pub struct Tratto {
    pub punti: Vec<(f32, f32)>,
    /// raggio della punta, in unità del lato lungo
    pub raggio: f32,
    /// da 0 (bordo netto) a 1 (sfuma dal centro)
    pub morbidezza: f32,
    /// da 0 a 1: quanto ogni impronta aggiunge a ciò che c'è già, così le pennellate sovrapposte si accumulano
    pub flusso: f32,
    /// la gomma toglie dalle pennellate precedenti della stessa sottomaschera
    pub gomma: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Forma {
    Pennello(Vec<Tratto>),
    /// 1 in `inizio`, 0 in `fine`, in mezzo scende in linea retta; prima e dopo resta 1 e 0
    Lineare {
        inizio: (f32, f32),
        fine: (f32, f32),
    },
    /// ellisse con semiassi `raggio`, ruotata di `rotazione` gradi in senso orario; `morbidezza` è la fascia
    /// interna, in frazione del raggio, in cui scende da 1 a 0
    Radiale {
        centro: (f32, f32),
        raggio: (f32, f32),
        rotazione: f32,
        morbidezza: f32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Parte {
    pub forma: Forma,
    pub operazione: Operazione,
    /// scambia dentro e fuori (1 − v) prima di combinarla
    pub inverti: bool,
}

/// Le parti si combinano nell'ordine, partendo da una maschera vuota (0). Un livello senza maschera
/// (`Livello::maschera == None`) vale 1 dappertutto; una maschera senza parti vale 0.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Maschera {
    pub parti: Vec<Parte>,
    /// scambia dentro e fuori del risultato: «tutto tranne questo»
    pub inverti: bool,
}

impl Maschera {
    /// Il piano di copertura, `l × a` valori da 0 a 1, riga per riga.
    pub fn rasterizza(&self, l: usize, a: usize) -> Vec<f32> {
        let mut m = vec![0.0f32; l * a];
        for p in &self.parti {
            let v = p.forma.rasterizza(l, a);
            for (m, v) in m.iter_mut().zip(v) {
                let v = if p.inverti { 1.0 - v } else { v };
                *m = match p.operazione {
                    Operazione::Somma => *m + v - *m * v,
                    Operazione::Sottrai => *m * (1.0 - v),
                };
            }
        }
        if self.inverti {
            m.iter_mut().for_each(|m| *m = 1.0 - *m);
        }
        m
    }
}

/// 0 → 0, 1 → 1, con tangente nulla alle estremità: il profilo dei bordi morbidi.
fn dolce(s: f32) -> f32 {
    let s = s.clamp(0.0, 1.0);
    s * s * (3.0 - 2.0 * s)
}

impl Forma {
    fn rasterizza(&self, l: usize, a: usize) -> Vec<f32> {
        let u = l.max(a) as f32;
        // il centro del pixel (x, y), in unità del lato lungo
        let per_pixel = |f: &dyn Fn(f32, f32) -> f32| -> Vec<f32> {
            (0..l * a)
                .map(|i| f(((i % l) as f32 + 0.5) / u, ((i / l) as f32 + 0.5) / u))
                .collect()
        };
        match self {
            Forma::Pennello(tratti) => pennello(tratti, l, a),
            Forma::Lineare { inizio, fine } => {
                let (dx, dy) = (fine.0 - inizio.0, fine.1 - inizio.1);
                let lungo2 = (dx * dx + dy * dy).max(1e-12);
                per_pixel(&|x, y| {
                    (1.0 - ((x - inizio.0) * dx + (y - inizio.1) * dy) / lungo2).clamp(0.0, 1.0)
                })
            }
            Forma::Radiale {
                centro,
                raggio,
                rotazione,
                morbidezza,
            } => {
                let (s, c) = rotazione.to_radians().sin_cos();
                let (rx, ry) = (raggio.0.max(1e-6), raggio.1.max(1e-6));
                // almeno un pixel di sfumatura, sul semiasse più corto: il bordo netto non scalettato
                let pixel = 1.0 / (rx.min(ry) * u);
                let morbida = morbidezza.clamp(0.0, 1.0);
                let fascia = morbida.max(pixel);
                let sposta = pixel / 2.0 * (1.0 - (morbida / pixel - 1.0).clamp(0.0, 1.0));
                per_pixel(&|x, y| {
                    let (px, py) = (x - centro.0, y - centro.1);
                    // nel sistema dell'ellisse: la rotazione oraria dell'ellisse è antioraria per i punti
                    let (qx, qy) = (c * px + s * py, -s * px + c * py);
                    let d = (qx / rx).hypot(qy / ry);
                    dolce((1.0 - d + sposta) / fascia)
                })
            }
        }
    }
}

/// Le impronte della punta lungo ogni tratto, a distanza di un quinto del raggio: abbastanza fitte perché il bordo
/// sia liscio e perché il flusso si accumuli allo stesso modo a qualunque risoluzione.
fn pennello(tratti: &[Tratto], l: usize, a: usize) -> Vec<f32> {
    let u = l.max(a) as f32;
    let mut m = vec![0.0f32; l * a];
    for t in tratti {
        let punti: Vec<(f32, f32)> = t
            .punti
            .iter()
            .filter(|p| p.0.is_finite() && p.1.is_finite())
            // fuori da qui non c'è niente da disegnare, e un numero enorme non deve allungare il ciclo
            .map(|p| (p.0.clamp(-1.0, 2.0) * u, p.1.clamp(-1.0, 2.0) * u))
            .collect();
        let r = if t.raggio.is_finite() {
            (t.raggio * u).clamp(1.0, u)
        } else {
            1.0
        };
        let totale: f32 = punti
            .windows(2)
            .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
            .sum();
        let morbida = r * t.morbidezza.clamp(0.0, 1.0);
        let fascia = morbida.max(1.0);
        // il bordo netto sta a metà del suo pixel di sfumatura; col bordo morbido il raggio è dove arriva a 0
        let sposta = 0.5 * (1.0 - (morbida - 1.0).clamp(0.0, 1.0));
        let flusso = t.flusso.clamp(0.0, 1.0);
        // al più 10 000 impronte per tratto, qualunque cosa dica il file
        let passo = (r * 0.2).max(0.5).max(totale / 10_000.0);
        let mut impronta = |cx: f32, cy: f32| {
            let (x0, x1) = (
                ((cx - r).floor().max(0.0) as usize).min(l),
                ((cx + r).ceil().max(0.0) as usize).min(l),
            );
            let (y0, y1) = (
                ((cy - r).floor().max(0.0) as usize).min(a),
                ((cy + r).ceil().max(0.0) as usize).min(a),
            );
            for y in y0..y1 {
                for x in x0..x1 {
                    let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                    let v = flusso * dolce((r + sposta - d) / fascia);
                    let p = &mut m[y * l + x];
                    *p = if t.gomma {
                        *p * (1.0 - v)
                    } else {
                        *p + (1.0 - *p) * v
                    };
                }
            }
        };
        let Some(&(mut px, mut py)) = punti.first() else {
            continue;
        };
        impronta(px, py);
        // distanza da percorrere, dall'inizio del segmento, prima della prossima impronta
        let mut prossima = passo;
        for &(qx, qy) in &punti[1..] {
            let lungo = (qx - px).hypot(qy - py);
            while prossima <= lungo {
                let k = prossima / lungo;
                impronta(px + (qx - px) * k, py + (qy - py) * k);
                prossima += passo;
            }
            prossima -= lungo;
            (px, py) = (qx, qy);
        }
        // anche l'ultimo punto riceve la sua impronta: la fine del tratto non dipende dal passo
        if prossima < passo * 0.99 && punti.len() > 1 {
            impronta(px, py);
        }
    }
    m
}

#[cfg(test)]
mod prove {
    use super::*;

    fn parte(forma: Forma) -> Parte {
        Parte {
            forma,
            operazione: Operazione::Somma,
            inverti: false,
        }
    }

    fn maschera(forma: Forma, l: usize, a: usize) -> Vec<f32> {
        Maschera {
            parti: vec![parte(forma)],
            inverti: false,
        }
        .rasterizza(l, a)
    }

    fn tratto(
        punti: &[(f32, f32)],
        raggio: f32,
        morbidezza: f32,
        flusso: f32,
        gomma: bool,
    ) -> Tratto {
        Tratto {
            punti: punti.to_vec(),
            raggio,
            morbidezza,
            flusso,
            gomma,
        }
    }

    #[test]
    fn lineare_scende_dall_inizio_alla_fine() {
        // documento 100×50: unità = 100 px; da x = 0,2 a x = 0,8 (pixel 20 e 80)
        let m = maschera(
            Forma::Lineare {
                inizio: (0.2, 0.0),
                fine: (0.8, 0.0),
            },
            100,
            50,
        );
        let riga = &m[10 * 100..11 * 100];
        assert_eq!(riga[0], 1.0, "prima dell'inizio");
        assert_eq!(riga[99], 0.0, "dopo la fine");
        assert!((riga[49] - 0.5).abs() < 0.01, "a metà: {}", riga[49]); // centro del pixel 49 = 0,495
        assert!(riga.windows(2).all(|w| w[1] <= w[0]), "non scende sempre");
        // la direzione è quella dei due punti, non solo orizzontale: tutte le righe uguali
        assert_eq!(&m[..100], &m[40 * 100..41 * 100]);
        // obliqua: i punti sulla perpendicolare al segmento valgono uguale
        let o = maschera(
            Forma::Lineare {
                inizio: (0.0, 0.0),
                fine: (0.5, 0.5),
            },
            100,
            100,
        );
        assert!((o[20 * 100 + 40] - o[40 * 100 + 20]).abs() < 1e-5);
    }

    #[test]
    fn radiale_ha_centro_pieno_fuori_vuoto_e_bordo_morbido() {
        // 200×100: centro (1,0; 0,5) = pixel (100, 50); semiassi 0,4 e 0,2 (80 e 40 px)
        let f = |morbidezza| Forma::Radiale {
            centro: (0.5, 0.25),
            raggio: (0.4, 0.2),
            rotazione: 0.0,
            morbidezza,
        };
        let m = maschera(f(0.5), 200, 100);
        let a = |x: usize, y: usize| m[y * 200 + x];
        assert_eq!(a(100, 50), 1.0);
        assert_eq!(a(10, 50), 0.0, "fuori sull'asse lungo");
        assert_eq!(a(100, 5), 0.0, "fuori sull'asse corto");
        assert!(
            a(100, 50 + 30) > 0.0 && a(100, 50 + 30) < 1.0,
            "dentro la fascia sull'asse corto"
        );
        assert_eq!(a(100 + 30, 50), 1.0, "sotto la fascia, ancora pieno");
        // morbidezza 0: bordo netto di un pixel, sul semiasse (80 px)
        let n = maschera(f(0.0), 200, 100);
        assert_eq!(n[50 * 200 + 100 + 70], 1.0);
        assert_eq!(n[50 * 200 + 100 + 90], 0.0);
        // girata di 90°: gli assi si scambiano
        let g = maschera(
            Forma::Radiale {
                centro: (0.5, 0.25),
                raggio: (0.4, 0.2),
                rotazione: 90.0,
                morbidezza: 0.0,
            },
            200,
            100,
        );
        assert_eq!(g[50 * 200 + 100 + 30], 1.0);
        assert_eq!(g[50 * 200 + 100 + 60], 0.0, "l'asse lungo ora è verticale");
        assert_eq!(g[95 * 200 + 100], 1.0);
        assert_eq!(n[95 * 200 + 100], 0.0);
    }

    #[test]
    fn la_rotazione_e_oraria() {
        // semiasse lungo orizzontale girato di 45° in senso orario (y verso il basso): va verso in basso a destra
        let m = maschera(
            Forma::Radiale {
                centro: (0.5, 0.5),
                raggio: (0.4, 0.05),
                rotazione: 45.0,
                morbidezza: 0.0,
            },
            100,
            100,
        );
        assert_eq!(m[(50 + 20) * 100 + 50 + 20], 1.0, "in basso a destra");
        assert_eq!(m[(50 - 20) * 100 + 50 + 20], 0.0, "in alto a destra");
    }

    #[test]
    fn pennello_con_punta_piena_morbida_e_flusso() {
        // un'impronta sola: raggio 0,1 su 100 px = 10 px
        let uno = |morb, flusso| {
            maschera(
                Forma::Pennello(vec![tratto(&[(0.5, 0.5)], 0.1, morb, flusso, false)]),
                100,
                100,
            )
        };
        let netto = uno(0.0, 1.0);
        assert_eq!(netto[50 * 100 + 50], 1.0);
        assert_eq!(netto[50 * 100 + 70], 0.0);
        let area: f32 = netto.iter().sum();
        let atteso = std::f32::consts::PI * 100.0;
        assert!(
            (area - atteso).abs() / atteso < 0.03,
            "area {area} invece di {atteso}"
        );
        let morbido = uno(1.0, 1.0);
        assert!(
            morbido[50 * 100 + 50] > 0.9
                && morbido[50 * 100 + 56] < 0.7
                && morbido[50 * 100 + 56] > 0.0
        );
        let mezzo = uno(0.0, 0.5);
        assert_eq!(mezzo[50 * 100 + 50], 0.5);
    }

    #[test]
    fn pennellata_lunga_uniforme_e_flusso_che_si_accumula() {
        // flusso 1: dentro il tratto il valore è 1 ovunque, anche a metà fra due impronte
        let t = |flusso| {
            maschera(
                Forma::Pennello(vec![tratto(
                    &[(0.1, 0.5), (0.9, 0.5)],
                    0.05,
                    0.0,
                    flusso,
                    false,
                )]),
                100,
                100,
            )
        };
        let p = t(1.0);
        assert!((12..88).all(|x| p[50 * 100 + x] == 1.0));
        assert_eq!(p[50 * 100 + 3], 0.0, "prima dell'inizio");
        // flusso 0,3: l'accumulo c'è (più di 0,3) e non fa onde lungo il tratto
        let q = t(0.3);
        let riga: Vec<f32> = (20..80).map(|x| q[50 * 100 + x]).collect();
        let (min, max) = riga
            .iter()
            .fold((1.0f32, 0.0f32), |(a, b), v| (a.min(*v), b.max(*v)));
        assert!(min > 0.3 && max - min < 0.05, "min {min} max {max}");
        // una pennellata che passa due volte accumula più di una
        let due = maschera(
            Forma::Pennello(vec![
                tratto(&[(0.1, 0.5), (0.9, 0.5)], 0.05, 0.0, 0.3, false),
                tratto(&[(0.1, 0.5), (0.9, 0.5)], 0.05, 0.0, 0.3, false),
            ]),
            100,
            100,
        );
        assert!(due[50 * 100 + 50] > q[50 * 100 + 50]);
    }

    #[test]
    fn la_gomma_toglie_solo_dalla_stessa_sottomaschera() {
        let p = Forma::Pennello(vec![
            tratto(&[(0.2, 0.5), (0.8, 0.5)], 0.05, 0.0, 1.0, false),
            tratto(&[(0.5, 0.5)], 0.03, 0.0, 1.0, true),
        ]);
        let m = maschera(p, 100, 100);
        assert_eq!(m[50 * 100 + 50], 0.0, "cancellato dalla gomma");
        assert_eq!(m[50 * 100 + 30], 1.0);
        // gomma su una maschera vuota non fa niente
        let v = maschera(
            Forma::Pennello(vec![tratto(&[(0.5, 0.5)], 0.05, 0.0, 1.0, true)]),
            50,
            50,
        );
        assert!(v.iter().all(|x| *x == 0.0));
    }

    #[test]
    fn la_stessa_maschera_a_due_risoluzioni_da_lo_stesso_disegno() {
        let ricetta = Maschera {
            parti: vec![
                parte(Forma::Pennello(vec![tratto(
                    &[(0.2, 0.2), (0.7, 0.4)],
                    0.08,
                    0.5,
                    0.6,
                    false,
                )])),
                parte(Forma::Radiale {
                    centro: (0.6, 0.3),
                    raggio: (0.2, 0.1),
                    rotazione: 30.0,
                    morbidezza: 0.4,
                }),
            ],
            inverti: false,
        };
        let (piccola, grande) = (ricetta.rasterizza(120, 80), ricetta.rasterizza(480, 320));
        // la grande ridotta 4×4 a medie contro la piccola
        let mut scarto = 0.0f32;
        for y in 0..80 {
            for x in 0..120 {
                let media: f32 = (0..4)
                    .flat_map(|j| (0..4).map(move |i| (i, j)))
                    .map(|(i, j)| grande[(y * 4 + j) * 480 + x * 4 + i])
                    .sum::<f32>()
                    / 16.0;
                scarto = scarto.max((media - piccola[y * 120 + x]).abs());
            }
        }
        assert!(scarto < 0.1, "scarto massimo {scarto}");
    }

    #[test]
    fn somma_sottrai_e_inverti() {
        let meta_sinistra = Forma::Lineare {
            inizio: (0.5, 0.0),
            fine: (0.5001, 0.0),
        }; // 1 a sinistra, 0 a destra
        let tutto = |inverti| Parte {
            forma: Forma::Radiale {
                centro: (0.5, 0.5),
                raggio: (100.0, 100.0),
                rotazione: 0.0,
                morbidezza: 0.0,
            },
            operazione: Operazione::Somma,
            inverti,
        };
        let mut m = Maschera {
            parti: vec![
                tutto(false),
                Parte {
                    forma: meta_sinistra.clone(),
                    operazione: Operazione::Sottrai,
                    inverti: false,
                },
            ],
            inverti: false,
        };
        let r = m.rasterizza(100, 10);
        assert!(
            r[10] < 1e-6 && r[0] < 1e-6 && (r[90] - 1.0).abs() < 0.01,
            "tutto meno la sinistra: {} {}",
            r[10],
            r[90]
        );
        // invertire il risultato scambia le metà
        m.inverti = true;
        let i = m.rasterizza(100, 10);
        assert!((i[10] - 1.0).abs() < 1e-6 && i[90] < 0.01);
        // maschera senza parti: niente; invertita: tutto
        assert!(
            Maschera::default()
                .rasterizza(5, 5)
                .iter()
                .all(|v| *v == 0.0)
        );
        assert!(
            Maschera {
                parti: vec![],
                inverti: true
            }
            .rasterizza(5, 5)
            .iter()
            .all(|v| *v == 1.0)
        );
        // inverti di una parte
        let p = Maschera {
            parti: vec![Parte {
                inverti: true,
                ..parte(meta_sinistra)
            }],
            inverti: false,
        }
        .rasterizza(100, 10);
        assert!(p[10] < 1e-6 && p[90] > 0.99);
    }

    #[test]
    fn numeri_sbagliati_non_rompono_e_i_valori_restano_fra_0_e_1() {
        let m = Maschera {
            parti: vec![parte(Forma::Pennello(vec![
                tratto(
                    &[(f32::NAN, 0.5), (0.5, 0.5), (1e30, -1e30), (-5.0, 3.0)],
                    0.1,
                    7.0,
                    9.0,
                    false,
                ),
                tratto(&[], 0.1, 0.0, 1.0, false),
                tratto(&[(0.5, 0.5)], f32::NAN, -1.0, -1.0, false),
            ]))],
            inverti: false,
        }
        .rasterizza(40, 30);
        assert!(m.iter().all(|v| (0.0..=1.0).contains(v)));
        let n = maschera(
            Forma::Radiale {
                centro: (0.5, 0.5),
                raggio: (0.0, 0.0),
                rotazione: 0.0,
                morbidezza: 0.0,
            },
            20,
            20,
        );
        assert!(n.iter().all(|v| (0.0..=1.0).contains(v)));
    }
}
