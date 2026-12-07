//! Apertura dei RAW con rawler (SPEC §3.1): scarto del nero, demosaicatura, ritaglio, bilanciamento «Fotocamera»
//! (i coefficienti scritti nel file, R43) e matrice colore della fotocamera fino a Rec. 2020 lineare. Niente
//! viene tagliato: i valori sopra 1 restano, li gestisce la vista (`Vista::Sigmoide`).
//! shortcut: solo RAW a tre colori (Bayer RGB e X-Trans); l'esposizione di serie è fissa a +0,7 EV come la
//! preimpostazione di darktable e va confermata dalla prova C8; il nero non ha la correzione di darktable.

use crate::colore::{Mat3, REC2020_A_XYZ};
use crate::immagine::Immagine;
use crate::vista::Vista;
use crate::{Errore, errore};
use image::{DynamicImage, ImageBuffer, Rgb as Px, metadata::Orientation};
use rawler::decoders::RawDecodeParams;
use rawler::imgop::chromatic_adaption::adapt_bradford;
use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
use rawler::imgop::matrix::{multiply, normalize, pseudo_inverse};
use rawler::imgop::xyz::Illuminant;
use rawler::rawsource::RawSource;
use std::path::Path;

/// Le estensioni che si provano con rawler.
pub const ESTENSIONI: [&str; 12] = [
    "nef", "nrw", "arw", "cr2", "cr3", "raf", "orf", "rw2", "dng", "pef", "srw", "3fr",
];

/// Le fotocamere provate (V7); le altre si aprono con l'avviso «fotocamera non provata».
const PROVATE: [&str; 5] = ["D610", "D500", "D200", "D3000", "ILCE-7S"];

/// Più o meno l'esposizione che darktable dà ai RAW di serie (flusso scene-referred).
const ESPOSIZIONE_DI_SERIE_EV: f32 = 0.7;

pub fn e_raw(percorso: &Path) -> bool {
    percorso
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ESTENSIONI.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Il bilanciamento «Fotocamera»: i moltiplicatori del file riportati al verde (se il file non li dà, uno).
fn bilanciamento(wb: [f32; 4]) -> [f32; 3] {
    let buoni = wb[..3].iter().all(|c| c.is_finite() && *c > 0.0);
    if !buoni {
        return [1.0; 3];
    }
    [wb[0] / wb[1], 1.0, wb[2] / wb[1]]
}

/// Dal colore della fotocamera (già bilanciato) a Rec. 2020 lineare: come fa rawler per sRGB, con le primarie nostre.
fn camera_a_rec2020(xyz_a_camera: [[f32; 3]; 3]) -> Mat3 {
    let rec2020_a_camera = normalize(multiply(&xyz_a_camera, &REC2020_A_XYZ));
    pseudo_inverse(rec2020_a_camera)
}

pub fn apri(percorso: &Path) -> Result<Immagine, Errore> {
    let sorgente = RawSource::new(percorso).map_err(errore)?;
    let decoder = rawler::get_decoder(&sorgente).map_err(errore)?;
    let parametri = RawDecodeParams { image_index: 0 };
    let raw = decoder
        .raw_image(&sorgente, &parametri, false)
        .map_err(errore)?;
    let metadati = decoder
        .raw_metadata(&sorgente, &parametri)
        .map_err(errore)?;

    let sviluppo = RawDevelop::new_with(&[
        ProcessingStep::Rescale,
        ProcessingStep::Demosaic,
        ProcessingStep::CropActiveArea,
        ProcessingStep::CropDefault,
    ]);
    let Intermediate::ThreeColor(pixel) = sviluppo.develop_intermediate(&raw).map_err(errore)?
    else {
        return Err(errore(
            "RAW non a tre colori (monocromatico o a quattro colori): non ancora supportato",
        ));
    };

    let (illuminante, matrice) = raw
        .color_matrix_find_first([
            Illuminant::D65,
            Illuminant::A,
            Illuminant::B,
            Illuminant::C,
            Illuminant::D50,
            Illuminant::D55,
            Illuminant::D75,
            Illuminant::Daylight,
            Illuminant::Flash,
        ])
        .ok_or_else(|| errore("il file non porta una matrice colore: fotocamera non supportata"))?;
    if matrice.len() != 9 {
        return Err(errore(
            "matrice colore a quattro colori: non ancora supportata",
        ));
    }
    let mut xyz_a_camera = [[0.0f32; 3]; 3];
    for (i, riga) in xyz_a_camera.iter_mut().enumerate() {
        riga.copy_from_slice(&matrice[i * 3..i * 3 + 3]);
    }
    if illuminante != Illuminant::D65 {
        xyz_a_camera = adapt_bradford(&illuminante, &Illuminant::D65, &xyz_a_camera);
    }
    let m = camera_a_rec2020(xyz_a_camera);
    let wb = bilanciamento(raw.wb_coeffs);
    let guadagno = 2.0f32.powf(ESPOSIZIONE_DI_SERIE_EV);

    let (l, a) = (pixel.width as u32, pixel.height as u32);
    let mut rgb = Vec::with_capacity(pixel.data.len() * 3);
    for p in &pixel.data {
        let c = [p[0] * wb[0], p[1] * wb[1], p[2] * wb[2]];
        for riga in &m {
            rgb.push((riga[0] * c[0] + riga[1] * c[1] + riga[2] * c[2]) * guadagno);
        }
    }
    drop(pixel);

    let (l, a, rgb) = match metadati
        .exif
        .orientation
        .and_then(|o| u8::try_from(o).ok())
        .and_then(Orientation::from_exif)
    {
        Some(o) if o != Orientation::NoTransforms => {
            let mut img = DynamicImage::ImageRgb32F(
                ImageBuffer::<Px<f32>, _>::from_raw(l, a, rgb)
                    .ok_or_else(|| errore("buffer non valido"))?,
            );
            img.apply_orientation(o);
            (img.width(), img.height(), img.to_rgb32f().into_raw())
        }
        _ => (l, a, rgb),
    };

    let avviso = (!PROVATE
        .iter()
        .any(|m| m.eq_ignore_ascii_case(metadati.model.trim())))
    .then(|| {
        format!(
            "fotocamera non provata: {} {}",
            metadati.make.trim(),
            metadati.model.trim()
        )
    });
    Ok(Immagine {
        larghezza: l,
        altezza: a,
        rgb,
        avviso,
        vista: Vista::Sigmoide,
    })
}

/// La miniatura dall'anteprima incorporata nel file (nessuna demosaicatura), sRGB a 8 bit, con l'orientamento.
/// shortcut: i colori sono quelli dell'anteprima della fotocamera, non i nostri; per la striscia basta.
pub fn miniatura(
    percorso: &Path,
    larghezza: u32,
    altezza: u32,
) -> Result<(u32, u32, Vec<u8>), Errore> {
    let sorgente = RawSource::new(percorso).map_err(errore)?;
    let decoder = rawler::get_decoder(&sorgente).map_err(errore)?;
    let parametri = RawDecodeParams { image_index: 0 };
    let img = [
        decoder.preview_image(&sorgente, &parametri),
        decoder.full_image(&sorgente, &parametri),
        decoder.thumbnail_image(&sorgente, &parametri),
    ]
    .into_iter()
    .find_map(|r| r.ok().flatten())
    .ok_or_else(|| errore("il file non ha un'anteprima incorporata"))?;
    let mut img = img.thumbnail(larghezza, altezza);
    let orientamento = decoder
        .raw_metadata(&sorgente, &parametri)
        .ok()
        .and_then(|m| m.exif.orientation)
        .and_then(|o| u8::try_from(o).ok())
        .and_then(Orientation::from_exif);
    if let Some(o) = orientamento {
        img.apply_orientation(o);
    }
    let rgb = img.to_rgb8();
    Ok((rgb.width(), rgb.height(), rgb.into_raw()))
}

#[cfg(test)]
mod prove {
    use super::*;
    use crate::colore::per;

    #[test]
    fn le_estensioni_si_riconoscono_senza_badare_alle_maiuscole() {
        assert!(e_raw(Path::new("/x/DSC_0001.NEF")));
        assert!(e_raw(Path::new("a.arw")));
        assert!(!e_raw(Path::new("a.jpg")));
        assert!(!e_raw(Path::new("senza_estensione")));
    }

    #[test]
    fn il_bilanciamento_si_porta_al_verde_e_senza_dati_vale_uno() {
        assert_eq!(bilanciamento([2.0, 1.0, 1.5, f32::NAN]), [2.0, 1.0, 1.5]);
        assert_eq!(bilanciamento([4.0, 2.0, 3.0, 2.0]), [2.0, 1.0, 1.5]);
        assert_eq!(bilanciamento([f32::NAN; 4]), [1.0; 3]);
        assert_eq!(bilanciamento([0.0, 1.0, 1.0, 1.0]), [1.0; 3]);
    }

    #[test]
    fn il_neutro_della_fotocamera_diventa_un_grigio() {
        // una matrice XYZ→camera qualsiasi (da una D610) con le righe normalizzate: [1,1,1] va in [1,1,1]
        let xyz_a_camera = [[0.8, -0.1, -0.1], [-0.5, 1.2, 0.3], [0.0, 0.2, 0.7]];
        let m = camera_a_rec2020(xyz_a_camera);
        let g = per(&m, [1.0; 3]);
        assert!(g.iter().all(|v| (v - 1.0).abs() < 1e-4), "{g:?}");
    }
}
