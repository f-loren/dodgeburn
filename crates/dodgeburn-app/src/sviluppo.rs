//! La foto vera dietro i cursori: apre un file, tiene un'anteprima in Rec. 2020 lineare e a ogni modifica
//! la sviluppa sulla GPU. Lo sviluppo gira su un thread suo (`Lavoratore`): la finestra non aspetta e, se i
//! movimenti arrivano più in fretta del calcolo, conta l'ultimo (T1, 60 fotogrammi al secondo).
//! shortcut: la foto torna come immagine a 8 bit (sRGB, senza la correzione Display P3 di R23), non come
//! texture wgpu senza copie; l'anteprima è piccola, quindi basta per ora.

use crate::{Parametro, VecModel};
use dodgeburn_motore::bianco::{CENTRO_DI_SERIE, kelvin_da_relativa, relativa_da_kelvin};
use dodgeburn_motore::immagine::{self, Immagine, Spazio};
use dodgeburn_motore::istogramma::Istogramma;
use dodgeburn_motore::regolazioni::Regolazioni;
use dodgeburn_motore::ritaglio::Ritaglio;
use dodgeburn_motore::toni::{Analisi, analizza};
use dodgeburn_motore::{Errore, Motore, software_da_ambiente};
use slint::{Rgb8Pixel, SharedPixelBuffer};
use std::cell::{OnceCell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};

/// Lato lungo dell'anteprima, in pixel.
const LATO_ANTEPRIMA: u32 = 1600;

pub struct Sviluppo {
    motore: Arc<Motore>,
    base: Immagine,
    /// dimensioni della foto prima di ridurla: il ritaglio è in pixel di questa
    originale: (u32, u32),
    analisi: OnceCell<Analisi>,
    /// la foto con il bianco già cambiato (temperatura e tinta a cui si riferisce), per i RAW: i cursori
    /// diversi da quelli del bianco si sviluppano da qui senza rifare la matrice
    col_bianco: RefCell<Option<((f32, f32), Immagine)>>,
}

impl Sviluppo {
    /// Il motore sulla GPU: si crea una volta e serve a tutte le foto della cartella.
    pub fn motore() -> Result<Arc<Motore>, Errore> {
        let nuovo = || Motore::nuovo(software_da_ambiente()).map(Arc::new);
        // nelle prove un dispositivo solo per tutte: uno per prova non si libera, e con WARP la memoria finisce
        #[cfg(test)]
        {
            static UNO: std::sync::OnceLock<Arc<Motore>> = std::sync::OnceLock::new();
            Ok(UNO.get_or_init(|| nuovo().expect("il motore")).clone())
        }
        #[cfg(not(test))]
        nuovo()
    }

    pub fn apri(percorso: &Path, motore: Arc<Motore>) -> Result<Self, Errore> {
        let originale = immagine::apri(percorso)?;
        if let Some(a) = &originale.avviso {
            eprintln!("avviso: {a}");
        }
        Ok(Self {
            motore,
            originale: (originale.larghezza, originale.altezza),
            base: originale.ridotta(LATO_ANTEPRIMA),
            analisi: OnceCell::new(),
            col_bianco: RefCell::new(None),
        })
    }

    /// Le dimensioni della foto e quelle della sua anteprima, in pixel.
    pub fn dimensioni(&self) -> ((u32, u32), (u32, u32)) {
        (self.originale, (self.base.larghezza, self.base.altezza))
    }

    /// I kelvin al centro del cursore Temperatura per questa foto (quelli della fotocamera per i RAW).
    pub fn centro(&self) -> f32 {
        self.base
            .bianco
            .as_ref()
            .map_or(CENTRO_DI_SERIE, |b| b.centro())
    }

    /// La foto con le regolazioni date, ritagliata e raddrizzata se c'è un `ritaglio` (in pixel della foto non
    /// ridotta), a 8 bit per la finestra, con il suo istogramma (contato sulla GPU; di una foto ritagliata, sulla
    /// CPU: lo sviluppo lo conta prima del ritaglio).
    /// shortcut: sulla CPU l'istogramma di una foto ritagliata costa qualche decina di millisecondi sull'anteprima
    /// da 1600 px; da portare sulla GPU (contatori dopo `ritaglia`) se la misura sul Mac lo chiede.
    pub fn pixel(
        &self,
        r: &Regolazioni,
        ritaglio: Option<&Ritaglio>,
    ) -> Result<Sviluppata, Errore> {
        let (l, a) = (self.base.larghezza, self.base.altezza);
        // la misura si prende una volta sull'anteprima com'è, non a ogni movimento dei cursori
        let analisi = r.serve_l_analisi().then(|| {
            self.analisi
                .get_or_init(|| analizza(&self.base.rgb, l as usize, a as usize))
        });
        // un RAW cambia il bianco con una matrice sola prima del resto (`Immagine::matrice_bianco`)
        let (rgb, istogramma) = match self.base.matrice_bianco(r) {
            None => self
                .motore
                .sviluppa_con_istogramma(&self.base, r, analisi)?,
            Some(m) => {
                let chiave = (r.temperatura, r.tinta);
                let mut cache = self.col_bianco.borrow_mut();
                if cache.as_ref().is_none_or(|(k, _)| *k != chiave) {
                    let mut img = self.base.clone();
                    img.applica_matrice(&m);
                    *cache = Some((chiave, img));
                }
                let img = &cache.as_ref().unwrap().1;
                self.motore
                    .sviluppa_con_istogramma(img, &self.base.senza_bianco(r), analisi)?
            }
        };
        let mut sviluppata = Immagine {
            larghezza: l,
            altezza: a,
            rgb,
            avviso: None,
            // la GPU ha già applicato la vista (`sviluppa_con_istogramma`)
            vista: Default::default(),
            bianco: None,
        };
        if let Some(t) = ritaglio {
            let f = l as f32 / self.originale.0 as f32;
            sviluppata = self.motore.ritaglia(&sviluppata, &t.in_scala(f))?;
        }
        let istogramma = if ritaglio.is_some() {
            Istogramma::da_pixel(&sviluppata.rgb)
        } else {
            istogramma
        };
        let (l, a) = (sviluppata.larghezza, sviluppata.altezza);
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
    richiesta: Option<(Regolazioni, Option<Ritaglio>)>,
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
                match sviluppo.pixel(&r.0, r.1.as_ref()) {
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

    pub fn chiedi(&self, r: Regolazioni, ritaglio: Option<Ritaglio>) {
        let (m, cv) = &*self.stato;
        m.lock().unwrap().richiesta = Some((r, ritaglio));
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

/// Temperatura in kelvin (come la mostrano i cursori) in scarto relativo da −100 a +100: oltre il `centro`
/// la foto scalda, sotto raffredda. Per i JPEG e PNG il bianco è comunque uno scarto (SPEC §3.1), con il centro
/// di serie; per i RAW il centro è la luce della fotocamera e lo scarto diventa una matrice vera (`Bianco`).
pub fn temperatura_relativa(centro: f32, kelvin: f32) -> f32 {
    relativa_da_kelvin(centro, kelvin)
}

/// Il valore del cursore `etichetta` che dà le regolazioni `r` (il contrario di `regolazioni`).
pub fn valore_cursore(centro: f32, r: &Regolazioni, etichetta: &str) -> f32 {
    match etichetta {
        "Temperatura" => kelvin_da_relativa(centro, r.temperatura),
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
pub fn regolazioni(centro: f32, blocchi: &[Rc<VecModel<Parametro>>]) -> Regolazioni {
    use slint::Model;
    let mut r = Regolazioni::default();
    for p in blocchi.iter().flat_map(|b| b.iter()) {
        let v = p.valore;
        match p.etichetta.as_str() {
            "Temperatura" => r.temperatura = temperatura_relativa(centro, v),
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

    /// Ogni dispositivo in più non si libera: con WARP, su Windows, la memoria finisce.
    #[test]
    fn le_prove_usano_un_motore_solo() {
        assert!(Arc::ptr_eq(
            &Sviluppo::motore().unwrap(),
            &Sviluppo::motore().unwrap()
        ));
    }

    #[test]
    fn la_temperatura_di_partenza_non_cambia_niente_e_gli_estremi_sono_pieni() {
        for c in [CENTRO_DI_SERIE, 3800.0, 6900.0] {
            assert_eq!(temperatura_relativa(c, c), 0.0);
            assert!((temperatura_relativa(c, 10000.0) - 100.0).abs() < 1e-3);
            assert!((temperatura_relativa(c, 2000.0) + 100.0).abs() < 1e-3);
            assert!(
                temperatura_relativa(c, c + 500.0) > 0.0
                    && temperatura_relativa(c, c - 500.0) < 0.0
            );
        }
    }

    #[test]
    fn i_kelvin_vanno_e_tornano() {
        for k in [2000.0, 3200.0, 5350.0, 6500.0, 10000.0] {
            for c in [CENTRO_DI_SERIE, 3800.0] {
                let torna = kelvin_da_relativa(c, temperatura_relativa(c, k));
                assert!((torna - k).abs() < 0.5, "{k} ({c}) → {torna}");
            }
        }
    }

    #[test]
    fn l_istogramma_e_quello_dei_pixel_mostrati() {
        let foto = concat!(env!("CARGO_MANIFEST_DIR"), "/demo/hero.jpg");
        let s = Sviluppo::apri(Path::new(foto), Sviluppo::motore().unwrap()).unwrap();
        let v = s
            .pixel(
                &Regolazioni {
                    esposizione: 0.5,
                    ..Regolazioni::default()
                },
                None,
            )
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
    fn il_ritaglio_cambia_la_foto_sviluppata_e_la_gira() {
        use dodgeburn_motore::ritaglio::Rapporto;
        let foto = concat!(env!("CARGO_MANIFEST_DIR"), "/demo/hero.jpg");
        let s = Sviluppo::apri(Path::new(foto), Sviluppo::motore().unwrap()).unwrap();
        let ((l, a), (pl, pa)) = s.dimensioni();
        assert!(l >= pl && a >= pa);
        let intera = s.pixel(&Regolazioni::default(), None).unwrap();
        assert_eq!((intera.pixel.width(), intera.pixel.height()), (pl, pa));
        // un quadrato centrato, raddrizzato di 3°, poi girato di un quarto: l'anteprima ha le misure del
        // ritaglio in scala, scambiate, e il suo centro è il centro della foto
        let mut r = Ritaglio::massimo(l, a, 3.0, Rapporto::Fisso(1.0));
        r.ruota(1);
        let v = s.pixel(&Regolazioni::default(), Some(&r)).unwrap();
        let f = pl as f32 / l as f32;
        let (w, h) = r.in_scala(f).dimensioni();
        assert_eq!((v.pixel.width(), v.pixel.height()), (w, h));
        assert!(w.abs_diff(h) <= 1, "{w}×{h}: un quadrato");
        // l'istogramma conta i pixel della parte ritagliata, non quelli della foto intera
        let conta = |h: &Istogramma| h.canali[0].iter().sum::<u32>() as usize;
        assert_eq!(conta(&v.istogramma), (w * h) as usize);
        assert_eq!(conta(&intera.istogramma), (pl * pa) as usize);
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
            l.chiedi(con(i as f32 / 5.0 - 1.0), None);
        }
        l.chiedi(con(2.0), None);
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
            attesa.pixel(&con(2.0), None).unwrap().pixel.as_bytes(),
            "l'ultima richiesta deve vincere"
        );
        assert!(l.fermo());
    }

    /// Una foto grigia con il bianco di un RAW inventato (la luce di partenza è la D65).
    fn raw_grigio(motore: Arc<Motore>) -> Sviluppo {
        use dodgeburn_motore::bianco::Bianco;
        use dodgeburn_motore::colore::{D65_XYZ, per};
        let m = [
            [0.86, -0.30, -0.08],
            [-0.52, 1.30, 0.18],
            [-0.04, 0.16, 0.62],
        ];
        let l = per(&m, D65_XYZ);
        let bianco = Bianco::nuovo(m, [l[1] / l[0], 1.0, l[1] / l[2]]);
        assert!(bianco.di_partenza.is_some());
        let base = Immagine {
            larghezza: 32,
            altezza: 16,
            rgb: vec![0.18; 32 * 16 * 3],
            avviso: None,
            vista: Default::default(),
            bianco: Some(bianco),
        };
        Sviluppo {
            motore,
            originale: (32, 16),
            base,
            analisi: OnceCell::new(),
            col_bianco: RefCell::new(None),
        }
    }

    #[test]
    fn la_temperatura_di_un_raw_scalda_e_raffredda_davvero() {
        let s = raw_grigio(Sviluppo::motore().unwrap());
        assert!((s.centro() - 6504.0).abs() < 100.0, "{}", s.centro());
        let con = |temperatura: f32| {
            let b = s
                .pixel(
                    &Regolazioni {
                        temperatura,
                        ..Regolazioni::default()
                    },
                    None,
                )
                .unwrap();
            let p = b.pixel.as_bytes();
            (p[0] as i32 - p[2] as i32, p.len())
        };
        let (fermo, _) = con(0.0);
        let (caldo, _) = con(60.0);
        let (freddo, _) = con(-60.0);
        assert!(fermo.abs() <= 1, "il centro non cambia il grigio: {fermo}");
        assert!(caldo > fermo + 10, "{caldo}");
        assert!(freddo < fermo - 10, "{freddo}");
        // stessa richiesta due volte: la matrice in cache dà lo stesso risultato
        assert_eq!(con(60.0).0, caldo);
    }
}
