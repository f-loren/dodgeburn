//! La foto vera dietro i cursori: apre un file, tiene un'anteprima in Rec. 2020 lineare e a ogni modifica
//! la sviluppa sulla GPU. Lo sviluppo gira su un thread suo (`Lavoratore`): la finestra non aspetta e, se i
//! movimenti arrivano più in fretta del calcolo, conta l'ultimo (T1, 60 fotogrammi al secondo).
//! shortcut: la foto torna come immagine a 8 bit (sRGB, senza la correzione Display P3 di R23), non come
//! texture wgpu senza copie; l'anteprima è piccola, quindi basta per ora.

use crate::{Parametro, VecModel};
use dodgeburn_motore::immagine::{self, Immagine, Spazio};
use dodgeburn_motore::istogramma::Istogramma;
use dodgeburn_motore::regolazioni::Regolazioni;
use dodgeburn_motore::toni::{Analisi, analizza};
use dodgeburn_motore::{Errore, Motore, software_da_ambiente};
use slint::{Rgb8Pixel, SharedPixelBuffer};
use std::cell::OnceCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};

/// Lato lungo dell'anteprima, in pixel.
const LATO_ANTEPRIMA: u32 = 1600;

pub struct Sviluppo {
    motore: Arc<Motore>,
    base: Immagine,
    analisi: OnceCell<Analisi>,
}

impl Sviluppo {
    /// Il motore sulla GPU: si crea una volta e serve a tutte le foto della cartella.
    pub fn motore() -> Result<Arc<Motore>, Errore> {
        Ok(Arc::new(Motore::nuovo(software_da_ambiente())?))
    }

    pub fn apri(percorso: &Path, motore: Arc<Motore>) -> Result<Self, Errore> {
        let originale = immagine::apri(percorso)?;
        if let Some(a) = &originale.avviso {
            eprintln!("avviso: {a}");
        }
        Ok(Self {
            motore,
            base: originale.ridotta(LATO_ANTEPRIMA),
            analisi: OnceCell::new(),
        })
    }

    /// La foto con le regolazioni date, a 8 bit per la finestra, con il suo istogramma (contato sulla GPU).
    pub fn pixel(&self, r: &Regolazioni) -> Result<Sviluppata, Errore> {
        let (l, a) = (self.base.larghezza, self.base.altezza);
        // la misura si prende una volta sull'anteprima com'è, non a ogni movimento dei cursori
        let analisi = r.serve_l_analisi().then(|| {
            self.analisi
                .get_or_init(|| analizza(&self.base.rgb, l as usize, a as usize))
        });
        let (rgb, istogramma) = self
            .motore
            .sviluppa_con_istogramma(&self.base, r, analisi)?;
        let sviluppata = Immagine {
            larghezza: l,
            altezza: a,
            rgb,
            avviso: None,
            vista: self.base.vista,
        };
        Ok(Sviluppata {
            pixel: SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
                &sviluppata.in_8bit(Spazio::Srgb),
                l,
                a,
            ),
            istogramma,
        })
    }
}

/// Una foto sviluppata: i pixel per la finestra e il suo istogramma.
pub struct Sviluppata {
    pub pixel: SharedPixelBuffer<Rgb8Pixel>,
    pub istogramma: Istogramma,
}

/// Il risultato più recente, in attesa di essere disegnato.
pub type Pronta = Arc<Mutex<Option<Sviluppata>>>;

#[derive(Default)]
struct Stato {
    richiesta: Option<Regolazioni>,
    occupato: bool,
    fine: bool,
}

/// Lo sviluppo su un thread suo: `chiedi` non aspetta; se arrivano più richieste prima che il calcolo finisca,
/// resta solo l'ultima, e se la finestra non ha ancora disegnato il risultato precedente lo sostituisce.
pub struct Lavoratore {
    stato: Arc<(Mutex<Stato>, Condvar)>,
    pronta: Pronta,
}

impl Lavoratore {
    /// `disegna` si chiama (sul thread dello sviluppo) quando c'è un risultato nuovo da portare in finestra;
    /// chi lo riceve prende il buffer da `Pronta` con `prendi`.
    pub fn avvia(sviluppo: Sviluppo, disegna: impl Fn(Pronta) + Send + 'static) -> Self {
        let stato = Arc::new((Mutex::new(Stato::default()), Condvar::new()));
        let pronta = Arc::new(Mutex::new(None));
        let (st, pr) = (stato.clone(), pronta.clone());
        std::thread::spawn(move || {
            loop {
                let r = {
                    let (m, cv) = &*st;
                    let mut g = m.lock().unwrap();
                    loop {
                        if g.fine {
                            return;
                        }
                        if let Some(r) = g.richiesta.take() {
                            g.occupato = true;
                            break r;
                        }
                        g = cv.wait(g).unwrap();
                    }
                };
                match sviluppo.pixel(&r) {
                    Ok(buf) => {
                        // si manda alla finestra un solo "disegna" alla volta: il resto sostituisce il buffer
                        let nuovo = pr.lock().unwrap().replace(buf).is_none();
                        if nuovo {
                            disegna(pr.clone());
                        }
                    }
                    Err(e) => eprintln!("errore: {e}"),
                }
                st.0.lock().unwrap().occupato = false;
            }
        });
        Self { stato, pronta }
    }

    pub fn chiedi(&self, r: Regolazioni) {
        let (m, cv) = &*self.stato;
        m.lock().unwrap().richiesta = Some(r);
        cv.notify_one();
    }

    #[cfg(test)]
    fn fermo_o_con_risultato(&self) -> bool {
        let g = self.stato.0.lock().unwrap();
        g.richiesta.is_none() && !g.occupato
    }

    /// Nessuna richiesta in attesa, nessun calcolo in corso e nessun risultato ancora da disegnare.
    pub fn fermo(&self) -> bool {
        let g = self.stato.0.lock().unwrap();
        g.richiesta.is_none() && !g.occupato && self.pronta.lock().unwrap().is_none()
    }
}

impl Drop for Lavoratore {
    fn drop(&mut self) {
        self.stato.0.lock().unwrap().fine = true;
        self.stato.1.notify_one();
    }
}

/// Temperatura in kelvin (come la mostrano i cursori) in scarto relativo da −100 a +100: oltre i 5350 K di
/// partenza la foto scalda, sotto raffredda. Per i JPEG e PNG il bianco è comunque uno scarto (SPEC §3.1);
/// per i RAW qui andrà la conversione vera. Provvisoria.
pub fn temperatura_relativa(kelvin: f32) -> f32 {
    let (centro, minimo, massimo) = (5350.0_f32, 2000.0_f32, 10000.0_f32);
    let k = kelvin.clamp(minimo, massimo);
    let (estremo, verso) = if k >= centro {
        (massimo, 100.0)
    } else {
        (minimo, -100.0)
    };
    verso * (k / centro).ln() / (estremo / centro).ln()
}

/// Il contrario di `temperatura_relativa`: da uno scarto relativo ai kelvin del cursore.
pub fn kelvin_da_relativa(relativa: f32) -> f32 {
    let (centro, minimo, massimo) = (5350.0_f32, 2000.0_f32, 10000.0_f32);
    let estremo = if relativa >= 0.0 { massimo } else { minimo };
    let k = centro * (relativa.abs().min(100.0) / 100.0 * (estremo / centro).ln()).exp();
    k.clamp(minimo, massimo)
}

/// Il valore del cursore `etichetta` che dà le regolazioni `r` (il contrario di `regolazioni`).
pub fn valore_cursore(r: &Regolazioni, etichetta: &str) -> f32 {
    match etichetta {
        "Temperatura" => kelvin_da_relativa(r.temperatura),
        "Tinta" => r.tinta,
        "Esposizione" => r.esposizione,
        "Contrasto" => r.contrasto,
        "Alte luci" => r.alte_luci,
        "Ombre" => r.ombre,
        "Luminosità" => r.luminosita,
        "Punto nero" => r.punto_nero,
        "Saturazione" => r.saturazione,
        "Vividezza" => r.vividezza,
        altro => panic!("cursore senza regolazione: {altro}"),
    }
}

/// I valori dei cursori come regolazioni, cercandoli per nome.
pub fn regolazioni(blocchi: &[Rc<VecModel<Parametro>>]) -> Regolazioni {
    use slint::Model;
    let mut r = Regolazioni::default();
    for p in blocchi.iter().flat_map(|b| b.iter()) {
        let v = p.valore;
        match p.etichetta.as_str() {
            "Temperatura" => r.temperatura = temperatura_relativa(v),
            "Tinta" => r.tinta = v,
            "Esposizione" => r.esposizione = v,
            "Contrasto" => r.contrasto = v,
            "Alte luci" => r.alte_luci = v,
            "Ombre" => r.ombre = v,
            "Luminosità" => r.luminosita = v,
            "Punto nero" => r.punto_nero = v,
            "Saturazione" => r.saturazione = v,
            "Vividezza" => r.vividezza = v,
            altro => panic!("cursore senza regolazione: {altro}"),
        }
    }
    r
}

#[cfg(test)]
mod prove {
    use super::*;

    #[test]
    fn la_temperatura_di_partenza_non_cambia_niente_e_gli_estremi_sono_pieni() {
        assert_eq!(temperatura_relativa(5350.0), 0.0);
        assert!((temperatura_relativa(10000.0) - 100.0).abs() < 1e-3);
        assert!((temperatura_relativa(2000.0) + 100.0).abs() < 1e-3);
        assert!(temperatura_relativa(6000.0) > 0.0 && temperatura_relativa(4500.0) < 0.0);
    }

    #[test]
    fn i_kelvin_vanno_e_tornano() {
        for k in [2000.0, 3200.0, 5350.0, 6500.0, 10000.0] {
            let torna = kelvin_da_relativa(temperatura_relativa(k));
            assert!((torna - k).abs() < 0.5, "{k} → {torna}");
        }
    }

    #[test]
    fn l_istogramma_e_quello_dei_pixel_mostrati() {
        let foto = concat!(env!("CARGO_MANIFEST_DIR"), "/demo/hero.jpg");
        let s = Sviluppo::apri(Path::new(foto), Sviluppo::motore().unwrap()).unwrap();
        let v = s
            .pixel(&Regolazioni {
                esposizione: 0.5,
                ..Regolazioni::default()
            })
            .unwrap();
        let mut mostrati = [[0u32; 256]; 3];
        for p in v.pixel.as_bytes().chunks_exact(3) {
            for (k, &c) in p.iter().enumerate() {
                mostrati[k][c as usize] += 1;
            }
        }
        let n = v.pixel.width() * v.pixel.height();
        for (k, m) in mostrati.iter().enumerate() {
            // `in_8bit` usa una tabella: qualche pixel su cento può cadere in un codice vicino
            let lontani: u32 = (0..256)
                .map(|i| m[i].abs_diff(v.istogramma.canali[k][i]))
                .sum::<u32>()
                / 2;
            println!("canale {k}: {lontani} pixel su {n} in un codice vicino");
            assert!(lontani * 50 <= n, "canale {k}: {lontani} pixel su {n}");
        }
    }

    #[test]
    fn il_lavoratore_salta_le_richieste_vecchie_e_disegna_l_ultima() {
        let foto = concat!(env!("CARGO_MANIFEST_DIR"), "/demo/hero.jpg");
        let con = |esposizione: f32| Regolazioni {
            esposizione,
            ..Regolazioni::default()
        };
        let motore = Sviluppo::motore().unwrap();
        let attesa = Sviluppo::apri(Path::new(foto), motore.clone()).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let l = Lavoratore::avvia(Sviluppo::apri(Path::new(foto), motore).unwrap(), move |p| {
            let _ = tx.send(p);
        });
        for i in 0..10 {
            l.chiedi(con(i as f32 / 5.0 - 1.0));
        }
        l.chiedi(con(2.0));
        // il primo "disegna" arriva presto; poi si aspetta che il lavoratore abbia finito tutto (sui sistemi
        // lenti, come WARP su Windows, ci vogliono secondi per foto)
        let pronta = rx
            .recv_timeout(std::time::Duration::from_secs(300))
            .unwrap();
        let inizio = std::time::Instant::now();
        while !l.fermo_o_con_risultato() {
            assert!(
                inizio.elapsed().as_secs() < 300,
                "il lavoratore non finisce"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let ultima = pronta.lock().unwrap().take().expect("un risultato").pixel;
        assert_eq!(
            ultima.as_bytes(),
            attesa.pixel(&con(2.0)).unwrap().pixel.as_bytes(),
            "l'ultima richiesta deve vincere"
        );
        assert!(l.fermo());
    }
}
