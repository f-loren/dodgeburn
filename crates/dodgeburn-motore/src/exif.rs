//! Dati di scatto letti dagli EXIF di una foto (SPEC §3.1): ISO, focale, diaframma, tempo, data.
//! Funziona su JPEG, PNG, TIFF e sui RAW che sono TIFF (NEF, ARW), senza decodificare i pixel.

use crate::{Errore, errore};
use exif::{DateTime, Exif, In, Tag, Value};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scatto {
    pub iso: Option<u32>,
    pub focale_mm: Option<f32>,
    /// numero f (2.8 per f/2,8)
    pub diaframma: Option<f32>,
    /// tempo di posa in secondi come frazione (1, 250 per 1/250 s)
    pub tempo: Option<(u32, u32)>,
    /// `AAAA-MM-GG HH:MM:SS` più `.cifre` se la fotocamera dà i sottosecondi: si ordina come testo.
    pub data: Option<String>,
}

/// 35 → «35», 17,5 → «17,5» (virgola italiana, una cifra, senza «,0»).
fn decimale(v: f32) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{}", v.round())
    } else {
        format!("{v:.1}").replace('.', ",")
    }
}

impl Scatto {
    /// «ISO 200» per il pannello; niente se il dato manca.
    pub fn etichetta_iso(&self) -> Option<String> {
        self.iso.map(|v| format!("ISO {v}"))
    }

    /// «35 mm», «17,5 mm».
    pub fn etichetta_focale(&self) -> Option<String> {
        self.focale_mm.map(|f| format!("{} mm", decimale(f)))
    }

    /// «f/2,8», «f/8».
    pub fn etichetta_diaframma(&self) -> Option<String> {
        self.diaframma.map(|f| format!("f/{}", decimale(f)))
    }

    /// «1/250 s» sotto il secondo (anche se la fotocamera scrive 10/2500), «0,3 s» o «2 s» da lì in su.
    pub fn etichetta_tempo(&self) -> Option<String> {
        self.tempo.map(|(n, d)| {
            if n < d && d % n == 0 {
                format!("1/{} s", d / n)
            } else {
                format!("{} s", decimale(n as f32 / d as f32))
            }
        })
    }
}

/// Tutti i campi EXIF del file. `Ok(None)` se il file non ne ha; un EXIF rovinato in parte si legge fin dove si può.
pub(crate) fn leggi_campi(percorso: &Path) -> Result<Option<Exif>, Errore> {
    // shortcut: si leggono al più 16 MiB; un TIFF che ha l'IFD dopo i pixel (lo fanno alcuni programmi)
    // resta senza dati di scatto invece di costare la lettura di tutto il file per ogni foto della cartella.
    let mut f = BufReader::new(File::open(percorso).map_err(errore)?.take(16 << 20));
    match exif::Reader::new()
        .continue_on_error(true)
        .read_from_container(&mut f)
    {
        Ok(e) => Ok(Some(e)),
        Err(exif::Error::PartialResult(p)) => Ok(Some(p.into_inner().0)),
        // né un contenitore che porta EXIF né EXIF dentro: una foto senza dati, non un errore
        Err(exif::Error::NotFound(_) | exif::Error::InvalidFormat(_)) => Ok(None),
        Err(e) => Err(errore(e)),
    }
}

fn razionale(e: &Exif, t: Tag) -> Option<(u32, u32)> {
    match &e.get_field(t, In::PRIMARY)?.value {
        Value::Rational(v) => v.first().filter(|r| r.denom != 0).map(|r| (r.num, r.denom)),
        _ => None,
    }
}

fn numero(e: &Exif, t: Tag) -> Option<u32> {
    e.get_field(t, In::PRIMARY)?.value.get_uint(0)
}

fn testo(e: &Exif, t: Tag) -> Option<String> {
    match &e.get_field(t, In::PRIMARY)?.value {
        Value::Ascii(v) => Some(String::from_utf8_lossy(v.first()?).into_owned()),
        _ => None,
    }
}

fn data(e: &Exif) -> Option<String> {
    let s = testo(e, Tag::DateTimeOriginal).or_else(|| testo(e, Tag::DateTimeDigitized))?;
    let d = DateTime::from_ascii(s.as_bytes()).ok()?;
    // 0000:00:00 o campi vuoti: fotocamera senza orologio impostato
    if d.year == 0 || !(1..=12).contains(&d.month) || !(1..=31).contains(&d.day) || d.hour > 23 {
        return None;
    }
    let mut r = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        d.year, d.month, d.day, d.hour, d.minute, d.second
    );
    // i sottosecondi sono cifre decimali («5» è mezzo secondo): a 6 cifre si confrontano come testo
    if let Some(sub) = testo(e, Tag::SubSecTimeOriginal) {
        let cifre: String = sub.chars().filter(char::is_ascii_digit).take(6).collect();
        if !cifre.is_empty() {
            r += &format!(".{cifre:0<6}");
        }
    }
    Some(r)
}

pub fn da_campi(e: &Exif) -> Scatto {
    // ISO: 65535 vuol dire «guarda ISOSpeed» (sopra il massimo di 16 bit)
    let iso = numero(e, Tag::PhotographicSensitivity)
        .filter(|&v| v != 0 && v != 65535)
        .or_else(|| numero(e, Tag::ISOSpeed))
        .filter(|&v| v != 0);
    let a_f32 = |t| razionale(e, t).map(|(n, d)| n as f32 / d as f32);
    Scatto {
        iso,
        focale_mm: a_f32(Tag::FocalLength).filter(|&f| f > 0.0),
        diaframma: a_f32(Tag::FNumber).filter(|&f| f > 0.0),
        tempo: razionale(e, Tag::ExposureTime).filter(|&(n, _)| n != 0),
        data: data(e),
    }
}

/// Dati di scatto di una foto; vuoti se il file non ha EXIF.
pub fn leggi(percorso: &Path) -> Result<Scatto, Errore> {
    Ok(leggi_campi(percorso)?
        .map(|e| da_campi(&e))
        .unwrap_or_default())
}
