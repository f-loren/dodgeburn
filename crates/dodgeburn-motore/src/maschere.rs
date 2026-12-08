//! Maschere dei livelli (SPEC §3.4): sottomaschere che si sommano e si sottraggono. Qui le geometriche:
//! pennello (dimensione, morbidezza, flusso, gomma), sfumatura lineare e sfumatura radiale; poi gli intervalli di
//! luminanza e di colore, che guardano i pixel sotto il livello. Oggetto al clic e Seleziona soggetto arrivano dopo.
//!
//! Luminanza e colore non sono un disegno ma una funzione del colore che sta sotto il livello (il documento composto
//! fin lì): su CPU si valutano nel riferimento `Documento::compone`, su GPU dentro lo shader, pixel per pixel, con la
//! stessa formula. Per questo `rasterizza` riceve ciò che sta sotto. Le misure sono in OKLab (colore.rs): la luminanza
//! è L (0 nero, 1 bianco diffuso, oltre 1 le alte luci della scena), il colore la distanza nel piano a-b.
//! Per tenere solo l'incrocio di due parti (A e B) si somma A e si sottrae B invertita.
//!
//! Una maschera è una ricetta (punti e numeri, che nel sidecar occupano poco), non pixel: `rasterizza` ne fa un piano
//! di copertura da 0 a 1, un `f32` per pixel, che il riferimento su CPU e la GPU moltiplicano per l'opacità del livello.
//! Le coordinate sono in unità del lato lungo del documento, origine in alto a sinistra: la stessa maschera dà lo stesso
//! disegno sull'anteprima da 1600 px e sull'esportazione a piena risoluzione.
//!
//! shortcut: il colore guarda solo tinta e croma, non la luminosità (per restringerla si incrocia con una luminanza);
//! la discesa ha una larghezza minima di 0,002 (vedi `FASCIA_MIN`); il piano si rifà per intero a ogni composizione, su un thread solo; con le piastrelle o sulla GPU quando
//! la misura sul Mac (24 MP) dirà che pesa.

use crate::colore::{Rgb, rec2020_a_oklab};
use serde::{Deserialize, Serialize};

/// Come una sottomaschera entra nella somma delle precedenti.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Operazione {
    /// unione: `m + v − m·v`
    Somma,
    /// toglie: `m·(1 − v)`
    Sottrai,
}

/// Una pennellata: la linea spezzata dei punti, con la punta che si ripete lungo di essa.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    /// 1 dove la luminanza OKLab L del colore sotto sta fra `da` e `a`; ai due estremi vale 0,5 e `morbidezza` è la
    /// larghezza della discesa a cavallo di ciascuno (in unità di L)
    Luminanza {
        da: f32,
        a: f32,
        morbidezza: f32,
    },
    /// 1 dove il colore sotto dista da `centro` (Rec. 2020 lineare) meno di `tolleranza` nel piano a-b di OKLab, cioè
    /// a parità di luminosità; a `tolleranza` vale 0,5 e `morbidezza` è la larghezza della discesa a cavallo
    Colore {
        centro: Rgb,
        tolleranza: f32,
        morbidezza: f32,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Parte {
    pub forma: Forma,
    pub operazione: Operazione,
    /// scambia dentro e fuori (1 − v) prima di combinarla
    pub inverti: bool,
}

/// Le parti si combinano nell'ordine, partendo da una maschera vuota (0). Un livello senza maschera
/// (`Livello::maschera == None`) vale 1 dappertutto; una maschera senza parti vale 0.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Maschera {
    pub parti: Vec<Parte>,
    /// scambia dentro e fuori del risultato: «tutto tranne questo»
    pub inverti: bool,
}

impl Maschera {
    /// Il piano di copertura, `l × a` valori da 0 a 1, riga per riga. `sotto` è il colore sotto il livello, tre `f32`
    /// per pixel (Rec. 2020 lineare): serve alle parti di luminanza e di colore, le altre lo ignorano (può essere vuoto).
    pub fn rasterizza(&self, l: usize, a: usize, sotto: &[f32]) -> Vec<f32> {
        let mut m = piano_delle(&self.parti, l, a, sotto);
        if self.inverti {
            m.iter_mut().for_each(|m| *m = 1.0 - *m);
        }
        m
    }

    /// Per la GPU: i piani delle parti geometriche e, per ogni parte, otto parole per lo shader (`composizione.wgsl`):
    /// tipo (0 piano, 1 luminanza, 2 colore), operazione (0 somma), inverti, indice del piano, quattro numeri.
    /// Le geometriche prima della prima parte che guarda i pixel si fondono in un piano solo, come in `rasterizza`;
    /// ogni altra geometrica ha il suo.
    pub(crate) fn per_gpu(&self, l: usize, a: usize) -> (Vec<Vec<f32>>, Vec<u32>) {
        let primo = self
            .parti
            .iter()
            .position(|p| p.forma.parametri_immagine().is_some())
            .unwrap_or(self.parti.len());
        let (mut piani, mut parole) = (Vec::new(), Vec::new());
        let mut aggiungi = |tipo: u32, op: u32, inverti: bool, piano: usize, q: [f32; 4]| {
            parole.extend([tipo, op, u32::from(inverti), piano as u32]);
            parole.extend(q.map(f32::to_bits));
        };
        if primo > 0 {
            piani.push(piano_delle(&self.parti[..primo], l, a, &[]));
            aggiungi(0, 0, false, 0, [0.0; 4]);
        }
        for p in &self.parti[primo..] {
            let op = u32::from(p.operazione == Operazione::Sottrai);
            match p.forma.parametri_immagine() {
                Some((tipo, q)) => aggiungi(tipo, op, p.inverti, 0, q),
                None => {
                    piani.push(p.forma.rasterizza(l, a, &[]));
                    aggiungi(0, op, p.inverti, piani.len() - 1, [0.0; 4]);
                }
            }
        }
        (piani, parole)
    }
}

/// Le parti combinate nell'ordine, da una maschera vuota.
fn piano_delle(parti: &[Parte], l: usize, a: usize, sotto: &[f32]) -> Vec<f32> {
    let mut m = vec![0.0f32; l * a];
    for p in parti {
        let v = p.forma.rasterizza(l, a, sotto);
        for (m, v) in m.iter_mut().zip(v) {
            let v = if p.inverti { 1.0 - v } else { v };
            *m = match p.operazione {
                Operazione::Somma => *m + v - *m * v,
                Operazione::Sottrai => *m * (1.0 - v),
            };
        }
    }
    m
}

/// Ampiezza minima della discesa di una parte di luminanza o di colore: un bordo a scalino farebbe differire
/// CPU e GPU di un pixel qualunque per un arrotondamento.
const FASCIA_MIN: f32 = 0.002;

fn finito(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// Il valore di una parte che guarda i pixel, dai numeri di `parametri_immagine` e dal colore sotto.
fn valuta_immagine(tipo: u32, q: [f32; 4], rgb: Rgb) -> f32 {
    let lab = rec2020_a_oklab(rgb);
    if tipo == 1 {
        let d = q[2].max(FASCIA_MIN);
        dolce((lab[0] - q[0]) / d + 0.5) * dolce((q[1] - lab[0]) / d + 0.5)
    } else {
        let d = q[3].max(FASCIA_MIN);
        dolce((q[2] - (lab[1] - q[0]).hypot(lab[2] - q[1])) / d + 0.5)
    }
}

/// 0 → 0, 1 → 1, con tangente nulla alle estremità: il profilo dei bordi morbidi.
fn dolce(s: f32) -> f32 {
    let s = s.clamp(0.0, 1.0);
    s * s * (3.0 - 2.0 * s)
}

impl Forma {
    /// Per le parti che guardano i pixel: il tipo per lo shader (1 luminanza, 2 colore) e quattro numeri già
    /// ripuliti (luminanza: da, a, morbidezza; colore: a e b di OKLab del centro, tolleranza, morbidezza).
    /// CPU e GPU partono da questi, così non possono leggere i numeri in modo diverso.
    fn parametri_immagine(&self) -> Option<(u32, [f32; 4])> {
        match self {
            Forma::Luminanza { da, a, morbidezza } => {
                let (da, a) = (finito(*da), finito(*a));
                Some((1, [da.min(a), da.max(a), finito(*morbidezza).max(0.0), 0.0]))
            }
            Forma::Colore {
                centro,
                tolleranza,
                morbidezza,
            } => {
                let lab = rec2020_a_oklab(centro.map(finito));
                Some((
                    2,
                    [
                        lab[1],
                        lab[2],
                        finito(*tolleranza).max(0.0),
                        finito(*morbidezza).max(0.0),
                    ],
                ))
            }
            _ => None,
        }
    }

    fn rasterizza(&self, l: usize, a: usize, sotto: &[f32]) -> Vec<f32> {
        if let Some((tipo, q)) = self.parametri_immagine() {
            assert_eq!(sotto.len(), l * a * 3, "serve il colore sotto il livello");
            return sotto
                .chunks_exact(3)
                .map(|c| valuta_immagine(tipo, q, [c[0], c[1], c[2]]))
                .collect();
        }
        let u = l.max(a) as f32;
        // il centro del pixel (x, y), in unità del lato lungo
        let per_pixel = |f: &dyn Fn(f32, f32) -> f32| -> Vec<f32> {
            (0..l * a)
                .map(|i| f(((i % l) as f32 + 0.5) / u, ((i / l) as f32 + 0.5) / u))
                .collect()
        };
        match self {
            Forma::Luminanza { .. } | Forma::Colore { .. } => unreachable!("trattate sopra"),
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
        .rasterizza(l, a, &[])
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
        let (piccola, grande) = (
            ricetta.rasterizza(120, 80, &[]),
            ricetta.rasterizza(480, 320, &[]),
        );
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
        let r = m.rasterizza(100, 10, &[]);
        assert!(
            r[10] < 1e-6 && r[0] < 1e-6 && (r[90] - 1.0).abs() < 0.01,
            "tutto meno la sinistra: {} {}",
            r[10],
            r[90]
        );
        // invertire il risultato scambia le metà
        m.inverti = true;
        let i = m.rasterizza(100, 10, &[]);
        assert!((i[10] - 1.0).abs() < 1e-6 && i[90] < 0.01);
        // maschera senza parti: niente; invertita: tutto
        assert!(
            Maschera::default()
                .rasterizza(5, 5, &[])
                .iter()
                .all(|v| *v == 0.0)
        );
        assert!(
            Maschera {
                parti: vec![],
                inverti: true
            }
            .rasterizza(5, 5, &[])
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
        .rasterizza(100, 10, &[]);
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
        .rasterizza(40, 30, &[]);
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

    /// Una fascia di 5 bande da 20 × 10 pixel: rosso, verde, blu, grigio medio, grigio chiaro (Rec. 2020 lineare).
    fn bande() -> (Vec<f32>, [Rgb; 5]) {
        let c: [Rgb; 5] = [
            [0.30, 0.02, 0.02],
            [0.02, 0.10, 0.02],
            [0.02, 0.02, 0.30],
            [0.18, 0.18, 0.18],
            [0.70, 0.70, 0.70],
        ];
        let rgb = (0..10 * 100).flat_map(|i| c[i % 100 / 20]).collect();
        (rgb, c)
    }

    fn banda_di(m: &[f32], k: usize) -> (f32, f32) {
        // il minimo e il massimo della banda k (lasciando fuori due pixel di margine, per i bordi)
        let v = (0..10).flat_map(|y| (k * 20 + 2..k * 20 + 18).map(move |x| m[y * 100 + x]));
        v.fold((1.0f32, 0.0f32), |(a, b), v| (a.min(v), b.max(v)))
    }

    #[test]
    fn luminanza_e_colore_coprono_le_bande_attese_e_solo_quelle() {
        let (sotto, c) = bande();
        let l = |k: usize| rec2020_a_oklab(c[k])[0];
        // le bande devono distinguersi per luminanza, altrimenti la prova non dice niente
        assert!(
            (0..5)
                .filter(|k| *k != 3)
                .all(|k| (l(3) - l(k)).abs() > 0.08)
        );
        let su = |forma: Forma| {
            Maschera {
                parti: vec![parte(forma)],
                inverti: false,
            }
            .rasterizza(100, 10, &sotto)
        };
        let m = su(Forma::Luminanza {
            da: l(3) - 0.04,
            a: l(3) + 0.04,
            morbidezza: 0.02,
        });
        for k in 0..5 {
            let (min, max) = banda_di(&m, k);
            if k == 3 {
                assert!(min > 0.99, "la banda grigia è dentro: {min}");
            } else {
                assert!(max < 0.01, "la banda {k} è fuori: {max}");
            }
        }
        // colore: il verde, con una tolleranza che esclude rosso, blu e grigi
        let m = su(Forma::Colore {
            centro: c[1],
            tolleranza: 0.1,
            morbidezza: 0.02,
        });
        for k in 0..5 {
            let (min, max) = banda_di(&m, k);
            if k == 1 {
                assert!(min > 0.99, "la banda verde è dentro: {min}");
            } else {
                assert!(max < 0.01, "la banda {k} è fuori: {max}");
            }
        }
        // il colore ignora la luminosità: un grigio chiaro e uno scuro stanno insieme intorno a un grigio
        let g = su(Forma::Colore {
            centro: [0.4, 0.4, 0.4],
            tolleranza: 0.03,
            morbidezza: 0.0,
        });
        assert!(banda_di(&g, 3).0 > 0.99 && banda_di(&g, 4).0 > 0.99 && banda_di(&g, 0).1 < 0.01);
    }

    #[test]
    fn a_meta_della_discesa_vale_un_mezzo_e_la_larghezza_e_quella_chiesta() {
        let (sotto, c) = bande();
        let l = rec2020_a_oklab(c[3])[0];
        let su = |da: f32, a: f32, morbidezza: f32| {
            maschera_su(Forma::Luminanza { da, a, morbidezza }, &sotto)[3 * 20 + 5]
        };
        // il grigio sta proprio sul limite basso: mezzo; a un quarto di fascia sopra: più di mezzo
        assert!((su(l, l + 0.3, 0.1) - 0.5).abs() < 1e-4);
        assert!(su(l - 0.025, l + 0.3, 0.1) > 0.7);
        // limiti scambiati: stesso risultato
        assert_eq!(su(l + 0.3, l, 0.1), su(l, l + 0.3, 0.1));
        // morbidezza 0: fascia minima, mai uno scalino puro
        let v = su(l - 0.0005, l + 0.3, 0.0);
        assert!(v > 0.5 && v < 1.0, "{v}");
    }

    fn maschera_su(forma: Forma, sotto: &[f32]) -> Vec<f32> {
        Maschera {
            parti: vec![parte(forma)],
            inverti: false,
        }
        .rasterizza(100, 10, sotto)
    }

    #[test]
    fn si_combinano_con_le_geometriche_e_l_incrocio_si_fa_con_sottrai_invertita() {
        let (sotto, c) = bande();
        let l = rec2020_a_oklab(c[3])[0];
        // luminanza dal grigio medio in su, poi si toglie la parte sinistra del documento
        let da_grigio = Forma::Luminanza {
            da: l - 0.04,
            a: 5.0,
            morbidezza: 0.0,
        };
        let destra = Forma::Lineare {
            inizio: (0.79, 0.0),
            fine: (0.8, 0.0),
        }; // 1 a sinistra di x = 0,79, 0 a destra
        let m = Maschera {
            parti: vec![
                parte(da_grigio),
                Parte {
                    forma: destra,
                    operazione: Operazione::Sottrai,
                    inverti: false,
                },
            ],
            inverti: false,
        }
        .rasterizza(100, 10, &sotto);
        // la luminanza prende le bande dal grigio medio in su, il resto toglie ciò che sta a sinistra di x = 0,8
        for k in 0..5 {
            let (min, max) = banda_di(&m, k);
            assert!(
                if k == 4 { min > 0.99 } else { max < 0.01 },
                "banda {k}: {min}..{max}"
            );
        }
        // inverti di una parte e della maschera tornano al complemento
        let diretta = maschera_su(
            Forma::Colore {
                centro: [0.05, 0.5, 0.05],
                tolleranza: 0.1,
                morbidezza: 0.0,
            },
            &sotto,
        );
        let mut inv = Maschera {
            parti: vec![Parte {
                inverti: true,
                ..parte(Forma::Colore {
                    centro: [0.05, 0.5, 0.05],
                    tolleranza: 0.1,
                    morbidezza: 0.0,
                })
            }],
            inverti: false,
        };
        let a = inv.rasterizza(100, 10, &sotto);
        inv.parti[0].inverti = false;
        inv.inverti = true;
        let b = inv.rasterizza(100, 10, &sotto);
        for i in 0..1000 {
            assert!((a[i] - (1.0 - diretta[i])).abs() < 1e-6 && (b[i] - a[i]).abs() < 1e-6);
        }
    }

    #[test]
    fn numeri_sbagliati_nelle_parti_di_immagine_non_danno_nan() {
        let (sotto, _) = bande();
        for forma in [
            Forma::Luminanza {
                da: f32::NAN,
                a: f32::INFINITY,
                morbidezza: -1.0,
            },
            Forma::Colore {
                centro: [f32::NAN, 1.0, f32::NEG_INFINITY],
                tolleranza: f32::NAN,
                morbidezza: -3.0,
            },
        ] {
            let m = maschera_su(forma, &sotto);
            assert!(m.iter().all(|v| (0.0..=1.0).contains(v)));
        }
    }

    #[test]
    fn per_la_gpu_le_geometriche_di_testa_si_fondono_in_un_piano() {
        let geo = || {
            parte(Forma::Lineare {
                inizio: (0.0, 0.0),
                fine: (1.0, 0.0),
            })
        };
        let lum = || {
            parte(Forma::Luminanza {
                da: 0.2,
                a: 0.8,
                morbidezza: 0.1,
            })
        };
        let m = Maschera {
            parti: vec![geo(), geo(), lum(), geo(), lum()],
            inverti: false,
        };
        let (piani, parole) = m.per_gpu(8, 4);
        // un piano per le due di testa, uno per quella dopo la luminanza; quattro parti per lo shader
        assert_eq!((piani.len(), parole.len() / 8), (2, 4));
        assert!(piani.iter().all(|p| p.len() == 32));
        assert_eq!(parole[0], 0); // la prima parte è il piano fuso
        assert_eq!(parole[8], 1); // poi la luminanza
        // senza parti che guardano i pixel resta un piano solo
        let g = Maschera {
            parti: vec![geo(), geo()],
            inverti: false,
        };
        assert_eq!((g.per_gpu(8, 4).0.len(), g.per_gpu(8, 4).1.len()), (1, 8));
    }
}
