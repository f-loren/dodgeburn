//! Il documento a livelli (SPEC §3.3) e il suo riferimento su CPU: la composizione su GPU (`composizione.rs`)
//! deve darne lo stesso (prova C3). Formule dei metodi di fusione: W3C Compositing and Blending Level 1 (F2).
//!
//! Tutto in Rec. 2020 lineare, virgola mobile, come il resto del motore: i metodi di fusione lavorano sui valori
//! lineari (una scelta di fisica, non di Photoshop, che fonde sui valori codificati: lì «moltiplica» scurisce di più).
//! Il fondo (lo sviluppo del RAW, o la foto aperta) è sempre opaco; sopra stanno i livelli, dal basso in alto.
//!
//! shortcut: l'analisi di alte luci, ombre e contrasto è misurata sul fondo, non su ciò che sta sotto il livello; da rivedere con l'analisi su GPU.

use crate::colore::Rgb;
use crate::immagine::Immagine;
use crate::maschere::Maschera;
use crate::regolazioni::Regolazioni;
use crate::toni::{Analisi, analizza};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fusione {
    #[default]
    Normale,
    Moltiplica,
    Scolora,
    Sovrapponi,
    LuceSoffusa,
    Schiarisci,
    Scurisci,
}

impl Fusione {
    /// Il numero che lo shader legge.
    pub fn codice(self) -> u32 {
        self as u32
    }
}

/// Un'immagine importata, messa nel documento con il centro in `centro` (pixel del documento), ingrandita di
/// `scala` e ruotata di `rotazione` gradi in senso orario. Fuori dai suoi bordi è trasparente.
#[derive(Clone, Debug)]
pub struct Pixel {
    pub immagine: Arc<Immagine>,
    pub centro: (f32, f32),
    pub scala: f32,
    pub rotazione: f32,
}

/// Due livelli di pixel sono uguali se hanno la stessa immagine (lo stesso `Arc`, non pixel per pixel) e lo stesso posto.
impl PartialEq for Pixel {
    fn eq(&self, altro: &Self) -> bool {
        Arc::ptr_eq(&self.immagine, &altro.immagine)
            && (self.centro, self.scala, self.rotazione)
                == (altro.centro, altro.scala, altro.rotazione)
    }
}

impl Pixel {
    /// L'immagine al centro del documento, a misura naturale.
    pub fn centrata(immagine: Arc<Immagine>, documento: &Immagine) -> Self {
        Self {
            immagine,
            centro: (
                documento.larghezza as f32 / 2.0,
                documento.altezza as f32 / 2.0,
            ),
            scala: 1.0,
            rotazione: 0.0,
        }
    }

    /// Dal centro di un pixel del documento al punto corrispondente dell'immagine:
    /// `u = a·x + b·y + c`, `v = d·x + e·y + f`. Lo calcola una volta sola, in f64: CPU e GPU leggono gli stessi f32.
    pub fn inversa(&self) -> [f32; 6] {
        let t = f64::from(self.rotazione).to_radians();
        let (s, c) = t.sin_cos();
        let k = 1.0 / f64::from(self.scala.max(1e-6));
        let (cx, cy) = (f64::from(self.centro.0), f64::from(self.centro.1));
        let (mx, my) = (
            f64::from(self.immagine.larghezza) / 2.0,
            f64::from(self.immagine.altezza) / 2.0,
        );
        [
            c * k,
            s * k,
            mx - (c * cx + s * cy) * k,
            -s * k,
            c * k,
            my - (-s * cx + c * cy) * k,
        ]
        .map(|v| v as f32)
    }

    /// Colore (non premoltiplicato) e copertura dell'immagine sotto il centro del pixel `(x, y)` del documento:
    /// interpolazione bilineare sui valori premoltiplicati, con i punti fuori dall'immagine a zero.
    pub fn campiona(&self, m: &[f32; 6], x: usize, y: usize) -> Option<(Rgb, f32)> {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        let u = m[0] * px + m[1] * py + m[2] - 0.5;
        let v = m[3] * px + m[4] * py + m[5] - 0.5;
        let (bx, by) = (u.floor(), v.floor());
        let (tx, ty) = (u - bx, v - by);
        let (l, a) = (self.immagine.larghezza as i32, self.immagine.altezza as i32);
        let (mut somma, mut copertura) = ([0.0f32; 3], 0.0f32);
        for (dx, dy, peso) in [
            (0, 0, (1.0 - tx) * (1.0 - ty)),
            (1, 0, tx * (1.0 - ty)),
            (0, 1, (1.0 - tx) * ty),
            (1, 1, tx * ty),
        ] {
            let (ix, iy) = (bx as i32 + dx, by as i32 + dy);
            if ix < 0 || iy < 0 || ix >= l || iy >= a {
                continue;
            }
            let i = (iy as usize * l as usize + ix as usize) * 3;
            for (s, v) in somma.iter_mut().zip(&self.immagine.rgb[i..i + 3]) {
                *s += peso * v;
            }
            copertura += peso;
        }
        (copertura > 0.0).then(|| (somma.map(|s| s / copertura), copertura))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Contenuto {
    /// I blocchi Luce e Colore di §3.2, applicati a ciò che sta sotto.
    Regolazione(Regolazioni),
    Pixel(Pixel),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Livello {
    pub nome: String,
    pub visibile: bool,
    /// da 0 a 1
    pub opacita: f32,
    pub fusione: Fusione,
    pub contenuto: Contenuto,
    /// `None`: il livello vale dappertutto. Moltiplica l'opacità pixel per pixel (SPEC §3.4).
    pub maschera: Option<Maschera>,
}

impl Livello {
    pub fn nuovo(nome: &str, contenuto: Contenuto) -> Self {
        Self {
            nome: nome.into(),
            visibile: true,
            opacita: 1.0,
            fusione: Fusione::Normale,
            contenuto,
            maschera: None,
        }
    }

    /// Un livello nascosto o a opacità zero non cambia la foto: non si compone.
    pub fn conta(&self) -> bool {
        self.visibile && self.opacita > 0.0
    }
}

pub struct Documento {
    pub fondo: Immagine,
    /// dal basso in alto, sopra il fondo
    pub livelli: Vec<Livello>,
}

impl Documento {
    pub fn nuovo(fondo: Immagine) -> Self {
        Self {
            fondo,
            livelli: Vec::new(),
        }
    }

    /// Porta il livello `da` nella posizione `a` (le posizioni sono quelle di prima dello spostamento).
    pub fn sposta(&mut self, da: usize, a: usize) {
        let l = self.livelli.remove(da);
        self.livelli.insert(a.min(self.livelli.len()), l);
    }

    /// Il duplicato sta subito sopra l'originale e divide con lui i pixel (`Arc`).
    pub fn duplica(&mut self, i: usize) {
        let mut copia = self.livelli[i].clone();
        copia.nome.push_str(" copia");
        self.livelli.insert(i + 1, copia);
    }

    pub fn elimina(&mut self, i: usize) {
        self.livelli.remove(i);
    }

    /// La misura della foto per alte luci, ombre e contrasto: serve solo se un livello visibile le usa.
    pub fn analisi(&self) -> Option<Analisi> {
        self.livelli
            .iter()
            .any(|l| {
                l.conta()
                    && matches!(&l.contenuto, Contenuto::Regolazione(r) if r.serve_l_analisi())
            })
            .then(|| {
                analizza(
                    &self.fondo.rgb,
                    self.fondo.larghezza as usize,
                    self.fondo.altezza as usize,
                )
            })
    }

    /// Riferimento su CPU, un solo thread: il documento composto, tre `f32` per pixel.
    pub fn compone(&self) -> Vec<f32> {
        let (l, a) = (self.fondo.larghezza as usize, self.fondo.altezza as usize);
        let analisi = self.analisi();
        let mut fuori = self.fondo.rgb.clone();
        for livello in self.livelli.iter().filter(|l| l.conta()) {
            let inversa = match &livello.contenuto {
                Contenuto::Pixel(p) => Some(p.inversa()),
                Contenuto::Regolazione(_) => None,
            };
            // le parti di luminanza e di colore guardano ciò che c'è sotto: il documento composto fin qui
            let maschera = livello
                .maschera
                .as_ref()
                .map(|m| m.rasterizza(l, a, &fuori));
            for y in 0..a {
                for x in 0..l {
                    let i = (y * l + x) * 3;
                    let cb = [fuori[i], fuori[i + 1], fuori[i + 2]];
                    let (cs, alfa) = match &livello.contenuto {
                        Contenuto::Regolazione(r) => (
                            r.applica(cb, analisi.as_ref().map(|an| (an, x, y))),
                            livello.opacita,
                        ),
                        Contenuto::Pixel(p) => match p.campiona(&inversa.unwrap(), x, y) {
                            Some((c, copertura)) => (c, livello.opacita * copertura),
                            None => (cb, 0.0),
                        },
                    };
                    let alfa = alfa * maschera.as_ref().map_or(1.0, |m| m[y * l + x]);
                    let b = fondi(livello.fusione, cb, cs);
                    for k in 0..3 {
                        fuori[i + k] = cb[k] * (1.0 - alfa) + alfa * b[k];
                    }
                }
            }
        }
        fuori
    }
}

fn canale(modo: Fusione, cb: f32, cs: f32) -> f32 {
    match modo {
        Fusione::Normale => cs,
        Fusione::Moltiplica => cb * cs,
        Fusione::Scolora => cb + cs - cb * cs,
        // hard-light con i due colori scambiati
        Fusione::Sovrapponi => {
            if cb <= 0.5 {
                cs * 2.0 * cb
            } else {
                let b = 2.0 * cb - 1.0;
                cs + b - cs * b
            }
        }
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

/// La funzione di fusione B(cb, cs) di W3C su sfondo opaco. Le formule sono scritte per valori da 0 a 1:
/// tranne «normale» (che lascia passare anche le alte luci oltre 1) i due colori vengono tagliati a quell'intervallo.
pub fn fondi(modo: Fusione, cb: Rgb, cs: Rgb) -> Rgb {
    let t = |v: f32| {
        if modo == Fusione::Normale {
            v
        } else {
            v.clamp(0.0, 1.0)
        }
    };
    std::array::from_fn(|k| canale(modo, t(cb[k]), t(cs[k])))
}

#[cfg(test)]
mod prove {
    use super::*;

    fn grigio(l: u32, a: u32, v: f32) -> Immagine {
        Immagine {
            larghezza: l,
            altezza: a,
            rgb: vec![v; (l * a * 3) as usize],
            avviso: None,
            vista: crate::vista::Vista::Passthrough,
            bianco: None,
        }
    }

    #[test]
    fn formule_di_w3c_su_valori_noti() {
        let (cb, cs) = ([0.8, 0.4, 0.1], [0.5, 0.5, 0.9]);
        let c = |m| fondi(m, cb, cs);
        assert_eq!(c(Fusione::Normale), cs);
        let m = c(Fusione::Moltiplica);
        for (v, atteso) in m.iter().zip([0.4, 0.2, 0.09]) {
            assert!((v - atteso).abs() < 1e-6, "{m:?}");
        }
        assert_eq!(c(Fusione::Schiarisci), [0.8, 0.5, 0.9]);
        assert_eq!(c(Fusione::Scurisci), [0.5, 0.4, 0.1]);
        let s = c(Fusione::Scolora);
        for (v, atteso) in s.iter().zip([0.9, 0.7, 0.91]) {
            assert!((v - atteso).abs() < 1e-6, "{s:?}");
        }
        // a 0,5 la luce soffusa non cambia niente
        assert_eq!(fondi(Fusione::LuceSoffusa, cb, [0.5; 3]), cb);
        // sovrapponi: sotto 0,5 moltiplica, sopra scolora
        let o = fondi(Fusione::Sovrapponi, [0.25, 0.75, 0.5], [0.6; 3]);
        for (v, atteso) in o.iter().zip([0.3, 0.8, 0.6]) {
            assert!((v - atteso).abs() < 1e-6, "{o:?}");
        }
    }

    #[test]
    fn le_alte_luci_passano_solo_in_normale() {
        assert_eq!(fondi(Fusione::Normale, [3.0; 3], [2.0; 3]), [2.0; 3]);
        assert_eq!(fondi(Fusione::Moltiplica, [3.0; 3], [2.0; 3]), [1.0; 3]);
    }

    #[test]
    fn opacita_e_livelli_nascosti() {
        let mut d = Documento::nuovo(grigio(4, 3, 0.2));
        let mut l = Livello::nuovo(
            "sopra",
            Contenuto::Pixel(Pixel::centrata(Arc::new(grigio(4, 3, 0.6)), &d.fondo)),
        );
        l.opacita = 0.5;
        d.livelli.push(l);
        assert!(d.compone().iter().all(|v| (v - 0.4).abs() < 1e-6));
        d.livelli[0].visibile = false;
        assert!(d.compone().iter().all(|&v| v == 0.2));
    }

    #[test]
    fn un_livello_spostato_lascia_vedere_il_fondo_e_ha_il_bordo_morbido() {
        let mut d = Documento::nuovo(grigio(8, 4, 0.0));
        let mut p = Pixel::centrata(Arc::new(grigio(4, 4, 1.0)), &d.fondo);
        p.centro.0 = 6.5; // copre le colonne da 4,5 a 8,5: la colonna 4 a metà
        d.livelli.push(Livello::nuovo("l", Contenuto::Pixel(p)));
        let c = d.compone();
        let riga = |x: usize| c[x * 3];
        assert_eq!(riga(0), 0.0);
        assert_eq!(riga(3), 0.0);
        assert!((riga(4) - 0.5).abs() < 1e-6, "{}", riga(4));
        assert_eq!(riga(5), 1.0);
        assert_eq!(riga(7), 1.0);
    }

    #[test]
    fn ruotare_di_90_gradi_muove_i_pixel_al_posto_giusto() {
        // immagine 2×1 (a sinistra 0, a destra 1) ruotata di 90° in senso orario: sinistra va in alto
        let img = Immagine {
            larghezza: 2,
            altezza: 1,
            rgb: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            avviso: None,
            vista: crate::vista::Vista::Passthrough,
            bianco: None,
        };
        let mut d = Documento::nuovo(grigio(2, 2, 0.5));
        let mut p = Pixel::centrata(Arc::new(img), &d.fondo);
        p.rotazione = 90.0;
        d.livelli.push(Livello::nuovo("r", Contenuto::Pixel(p)));
        let c = d.compone();
        // colonna di 2 pixel di altezza 2 coperta solo a metà larghezza: il pixel in alto è nero, quello in basso bianco
        let (alto, basso) = (c[0], c[2 * 3]);
        assert!(alto < 0.3 && basso > 0.7, "{alto} {basso}");
    }

    #[test]
    fn sposta_duplica_elimina() {
        let mut d = Documento::nuovo(grigio(1, 1, 0.0));
        for n in ["a", "b", "c"] {
            d.livelli.push(Livello::nuovo(
                n,
                Contenuto::Regolazione(Default::default()),
            ));
        }
        let nomi = |d: &Documento| d.livelli.iter().map(|l| l.nome.clone()).collect::<Vec<_>>();
        d.sposta(0, 2);
        assert_eq!(nomi(&d), ["b", "c", "a"]);
        d.duplica(1);
        assert_eq!(nomi(&d), ["b", "c", "c copia", "a"]);
        d.elimina(0);
        assert_eq!(nomi(&d), ["c", "c copia", "a"]);
    }

    #[test]
    fn un_livello_di_regolazione_cambia_solo_cio_che_sta_sotto() {
        let mut d = Documento::nuovo(grigio(2, 2, 0.1));
        d.livelli.push(Livello::nuovo(
            "esposizione",
            Contenuto::Regolazione(Regolazioni {
                esposizione: 1.0,
                ..Default::default()
            }),
        ));
        assert!(d.compone().iter().all(|v| (v - 0.2).abs() < 1e-6));
        assert!(d.analisi().is_none(), "senza toni non serve misurare");
    }
}
