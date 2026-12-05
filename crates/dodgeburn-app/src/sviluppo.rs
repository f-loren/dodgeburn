//! La foto vera dietro i cursori: apre un file, tiene un'anteprima in Rec. 2020 lineare e a ogni modifica
//! la sviluppa sulla GPU e la restituisce come immagine per la finestra.
//! shortcut: lo sviluppo gira sul thread della finestra e la foto torna come immagine a 8 bit (sRGB, senza la
//! correzione Display P3 di R23), non come texture wgpu senza copie; l'anteprima è piccola, quindi basta per ora.

use crate::{Parametro, VecModel};
use dodgeburn_motore::immagine::{self, Immagine, Spazio};
use dodgeburn_motore::regolazioni::Regolazioni;
use dodgeburn_motore::toni::{Analisi, analizza};
use dodgeburn_motore::{Errore, Motore, software_da_ambiente};
use slint::{Image, Rgb8Pixel, SharedPixelBuffer};
use std::cell::OnceCell;
use std::path::Path;
use std::rc::Rc;

/// Lato lungo dell'anteprima, in pixel.
const LATO_ANTEPRIMA: u32 = 1600;

pub struct Sviluppo {
    motore: Motore,
    base: Immagine,
    analisi: OnceCell<Analisi>,
}

impl Sviluppo {
    pub fn apri(percorso: &Path) -> Result<Self, Errore> {
        let originale = immagine::apri(percorso)?;
        if let Some(a) = &originale.avviso {
            eprintln!("avviso: {a}");
        }
        Ok(Self {
            motore: Motore::nuovo(software_da_ambiente())?,
            base: originale.ridotta(LATO_ANTEPRIMA),
            analisi: OnceCell::new(),
        })
    }

    /// La foto con le regolazioni date, pronta per la finestra.
    pub fn immagine(&self, r: &Regolazioni) -> Result<Image, Errore> {
        let (l, a) = (self.base.larghezza, self.base.altezza);
        // la misura si prende una volta sull'anteprima com'è, non a ogni movimento dei cursori
        let analisi = r.serve_l_analisi().then(|| {
            self.analisi
                .get_or_init(|| analizza(&self.base.rgb, l as usize, a as usize))
        });
        let rgb = self.motore.sviluppa_con(&self.base, r, analisi)?;
        let sviluppata = Immagine {
            larghezza: l,
            altezza: a,
            rgb,
            avviso: None,
        };
        let pixel = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
            &sviluppata.in_8bit(Spazio::Srgb),
            l,
            a,
        );
        Ok(Image::from_rgb8(pixel))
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
}
