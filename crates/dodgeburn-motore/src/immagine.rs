//! Apertura di JPEG, PNG e TIFF e uscita in JPEG, PNG e TIFF (SPEC §3.1 e §3.8).
//! Dentro il motore la foto è Rec. 2020 lineare in virgola mobile; dal profilo incorporato
//! (sRGB se manca) si arriva con moxcms, all'uscita si torna a sRGB o Display P3 con le matrici di `colore`.
//! Questo è il riferimento su CPU: l'esportazione vera passerà dalla GPU (prova C3).
//! Il file di partenza si apre solo in lettura; si scrive sempre un file nuovo, mai sopra una sorgente.

use crate::bianco::Bianco;
use crate::colore::{Mat3, REC2020_A_SRGB, Rgb, per, srgb_codifica};
use crate::regolazioni::Regolazioni;
use crate::toni;
use crate::vista::Vista;
use crate::{Errore, errore};
use crate::{jpeg, metadati};
use image::{
    DynamicImage, ExtendedColorType, ImageBuffer, ImageDecoder, ImageEncoder, ImageReader,
    Rgb as Px,
    codecs::png::PngEncoder,
    imageops::{self, FilterType},
};
use moxcms::{ColorProfile, Layout, ToneReprCurve, TransformOptions};
use std::fs::{self, File};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Rec. 2020 → Display P3: inversa di `P3_A_REC2020`.
const REC2020_A_P3: Mat3 = [
    [1.343_578_3, -0.282_179_6, -0.061_398_7],
    [-0.065_297_4, 1.075_787_9, -0.010_490_4],
    [0.002_821_7, -0.019_598_5, 1.016_776_7],
];

/// Foto in Rec. 2020 lineare, tre valori `f32` per pixel, riga dopo riga.
#[derive(Clone)]
pub struct Immagine {
    pub larghezza: u32,
    pub altezza: u32,
    pub rgb: Vec<f32>,
    /// Cosa è andato storto senza fermare l'apertura (profilo illeggibile: letta come sRGB).
    pub avviso: Option<String>,
    /// Come la scena diventa schermo: i RAW passano dalla sigmoide, JPEG e PNG vanno così come sono (R41).
    pub vista: Vista,
    /// Per i RAW: da dove si cambia il bianco in kelvin veri. Senza, temperatura e tinta sono scarti relativi.
    pub bianco: Option<Bianco>,
}

/// Solo la misura: i pixel riempirebbero un messaggio d'errore.
impl std::fmt::Debug for Immagine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Immagine {}×{}", self.larghezza, self.altezza)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Formato {
    /// qualità da 1 a 100
    Jpeg(u8),
    Png {
        sedici_bit: bool,
    },
    Tiff {
        sedici_bit: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spazio {
    Srgb,
    DisplayP3,
}

pub struct Uscita<'a> {
    pub formato: Formato,
    pub spazio: Spazio,
    /// Lato lungo in pixel; mai oltre la foto (non si ingrandisce).
    pub lato_lungo: Option<u32>,
    /// Originali che non si toccano per nessun motivo: percorso uguale a uno di loro, rifiutato.
    pub protetti: &'a [&'a Path],
    /// Consente di sostituire un file che esiste già e non è protetto.
    pub sovrascrivi: bool,
    /// Il file da cui portare i metadati (EXIF, GPS, autore); `None` li toglie tutti. Il profilo colore c'è sempre.
    pub metadati: Option<&'a Path>,
}

/// Profilo ICC da incorporare. moxcms scrive l'ora di creazione a ogni `encode` e non c'è modo di dargliela:
/// si riscrivono i 12 byte dell'intestazione (da 24 a 36), così due esportazioni portano lo stesso profilo
/// byte per byte e le prove non dipendono dall'orologio.
fn profilo_icc(spazio: Spazio) -> Result<Vec<u8>, Errore> {
    let mut icc = match spazio {
        Spazio::Srgb => ColorProfile::new_srgb(),
        Spazio::DisplayP3 => ColorProfile::new_display_p3(),
    }
    .encode()
    .map_err(errore)?;
    // 1 gennaio 2026, 00:00:00: anno, mese, giorno, ore, minuti, secondi, ciascuno a 16 bit
    for (i, v) in [2026u16, 1, 1, 0, 0, 0].iter().enumerate() {
        icc[24 + 2 * i..26 + 2 * i].copy_from_slice(&v.to_be_bytes());
    }
    Ok(icc)
}

/// Rec. 2020 lineare nel profilo ICC di arrivo, con gamma 1.
fn rec2020_lineare() -> ColorProfile {
    let mut p = ColorProfile::new_bt2020();
    let lineare = ToneReprCurve::Parametric(vec![1.0]);
    p.red_trc = Some(lineare.clone());
    p.green_trc = Some(lineare.clone());
    p.blue_trc = Some(lineare);
    p
}

/// Miniatura sRGB a 8 bit che sta in `larghezza` × `altezza` (con l'orientamento EXIF), per la striscia.
/// shortcut: i colori restano quelli del file (senza profilo né gestione del colore): per una miniatura basta.
pub fn miniatura(
    percorso: &Path,
    larghezza: u32,
    altezza: u32,
) -> Result<(u32, u32, Vec<u8>), Errore> {
    if crate::raw::e_raw(percorso) {
        return crate::raw::miniatura(percorso, larghezza, altezza);
    }
    let mut dec = ImageReader::open(percorso)
        .map_err(errore)?
        .with_guessed_format()
        .map_err(errore)?
        .into_decoder()
        .map_err(errore)?;
    let orientamento = dec.orientation().map_err(errore)?;
    let mut img = DynamicImage::from_decoder(dec).map_err(errore)?;
    img.apply_orientation(orientamento);
    let rgb = img.thumbnail(larghezza, altezza).to_rgb8();
    Ok((rgb.width(), rgb.height(), rgb.into_raw()))
}

/// Apre un RAW (con rawler) o un JPEG, PNG o TIFF in sola lettura, applica l'orientamento EXIF e porta i colori in Rec. 2020 lineare.
pub fn apri(percorso: &Path) -> Result<Immagine, Errore> {
    if crate::raw::e_raw(percorso) {
        return crate::raw::apri(percorso);
    }
    let mut dec = ImageReader::open(percorso)
        .map_err(errore)?
        .with_guessed_format()
        .map_err(errore)?
        .into_decoder()
        .map_err(errore)?;
    let icc = dec.icc_profile().map_err(errore)?;
    let orientamento = dec.orientation().map_err(errore)?;
    let mut img = DynamicImage::from_decoder(dec).map_err(errore)?;
    img.apply_orientation(orientamento);

    let mut avviso = None;
    let sorgente = match icc.as_deref().map(ColorProfile::new_from_slice) {
        Some(Ok(p)) if p.color_space == moxcms::DataColorSpace::Rgb => p,
        Some(_) => {
            avviso = Some("profilo colore illeggibile o non RGB: letta come sRGB".into());
            ColorProfile::new_srgb()
        }
        None => ColorProfile::new_srgb(),
    };
    let (larghezza, altezza) = (img.width(), img.height());
    let sorg = img.to_rgb32f().into_raw();
    let mut rgb = vec![0.0; sorg.len()];
    sorgente
        .create_transform_f32(
            Layout::Rgb,
            &rec2020_lineare(),
            Layout::Rgb,
            TransformOptions::default(),
        )
        .map_err(errore)?
        .transform(&sorg, &mut rgb)
        .map_err(errore)?;
    Ok(Immagine {
        larghezza,
        altezza,
        rgb,
        avviso,
        vista: Vista::Passthrough,
        bianco: None,
    })
}

impl Immagine {
    /// Per un RAW con kelvin veri: la matrice del bianco per i cursori `r`; `None` per gli altri e a cursori fermi.
    pub fn matrice_bianco(&self, r: &Regolazioni) -> Option<Mat3> {
        let b = self.bianco.as_ref()?;
        (r.temperatura != 0.0 || r.tinta != 0.0).then(|| b.matrice_relativa(r.temperatura, r.tinta))
    }

    /// `r` senza temperatura e tinta, se il bianco di questa foto lo fa `matrice_bianco`.
    pub fn senza_bianco(&self, r: &Regolazioni) -> Regolazioni {
        if self.bianco.is_some() {
            Regolazioni {
                temperatura: 0.0,
                tinta: 0.0,
                ..*r
            }
        } else {
            *r
        }
    }

    pub fn applica_matrice(&mut self, m: &Mat3) {
        for p in self.rgb.chunks_exact_mut(3) {
            p.copy_from_slice(&per(m, [p[0], p[1], p[2]]));
        }
    }

    /// Applica le regolazioni della scena a ogni pixel (riferimento su CPU, un solo thread).
    pub fn regola(&mut self, r: &Regolazioni) {
        // un RAW cambia il bianco con una matrice sola; per il resto temperatura e tinta valgono zero
        if let Some(m) = self.matrice_bianco(r) {
            self.applica_matrice(&m);
        }
        let r = &self.senza_bianco(r);
        if r.e_neutra() {
            return;
        }
        // la misura si prende sulla foto com'è, prima di ogni regolazione
        let analisi = r
            .serve_l_analisi()
            .then(|| toni::analizza(&self.rgb, self.larghezza as usize, self.altezza as usize));
        let l = self.larghezza as usize;
        for (i, p) in self.rgb.chunks_exact_mut(3).enumerate() {
            p.copy_from_slice(&r.applica(
                [p[0], p[1], p[2]],
                analisi.as_ref().map(|a| (a, i % l, i / l)),
            ));
        }
    }
}

/// Scrive su un file temporaneo accanto alla destinazione e lo rinomina solo a scrittura finita.
/// Se qualcosa va storto, o si annulla, il temporaneo sparisce e la destinazione resta com'era.
struct Temporaneo {
    percorso: PathBuf,
    fatto: bool,
}

impl Drop for Temporaneo {
    fn drop(&mut self) {
        if !self.fatto {
            let _ = fs::remove_file(&self.percorso);
        }
    }
}

/// Scrittore che si interrompe appena l'esportazione viene annullata.
struct Annullabile<'a, W> {
    w: W,
    annulla: &'a AtomicBool,
}

impl<W: Write> Write for Annullabile<'_, W> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if self.annulla.load(Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        self.w.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.w.flush()
    }
}

impl<W: Seek> Seek for Annullabile<'_, W> {
    fn seek(&mut self, p: SeekFrom) -> io::Result<u64> {
        self.w.seek(p)
    }
}

/// Stessa cartella della destinazione, nome nascosto: `rename` resta nello stesso volume.
pub(crate) fn nome_temporaneo(dest: &Path) -> PathBuf {
    let nome = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    dest.with_file_name(format!(".{nome}.{}.tmp", std::process::id()))
}

/// Percorso con i collegamenti simbolici sciolti anche quando il file non esiste ancora.
fn canonico(p: &Path) -> io::Result<PathBuf> {
    match p.file_name() {
        Some(nome) if !p.exists() => {
            let cartella = p
                .parent()
                .filter(|c| !c.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            Ok(fs::canonicalize(cartella)?.join(nome))
        }
        _ => fs::canonicalize(p),
    }
}

/// Dove cade una destinazione: libera, su un file che c'è già, o su un originale (che non si scrive mai).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destinazione {
    Libera,
    Esiste,
    Originale,
}

/// Come `esporta` giudica `dest` rispetto agli `protetti`: con i collegamenti simbolici sciolti, quindi un altro
/// nome dello stesso file è lo stesso file. Una cartella che non si raggiunge è un errore.
pub fn destinazione(dest: &Path, protetti: &[&Path]) -> Result<Destinazione, Errore> {
    let d = canonico(dest).map_err(|e| Errore(format!("destinazione non raggiungibile: {e}")))?;
    if protetti
        .iter()
        .any(|p| fs::canonicalize(p).is_ok_and(|c| c == d))
    {
        return Ok(Destinazione::Originale);
    }
    Ok(if dest.exists() {
        Destinazione::Esiste
    } else {
        Destinazione::Libera
    })
}

fn controlla_destinazione(dest: &Path, u: &Uscita) -> Result<(), Errore> {
    match destinazione(dest, u.protetti)? {
        Destinazione::Originale => Err(Errore(format!(
            "{} è un originale: l'esportazione non lo scrive mai",
            dest.display()
        ))),
        // shortcut: fra questo controllo e il rename un altro programma può creare il file; basta per un uso da una sola app
        Destinazione::Esiste if !u.sovrascrivi => {
            Err(Errore(format!("{} esiste già", dest.display())))
        }
        _ => Ok(()),
    }
}

/// Le misure di una foto `l`×`a` esportata con il lato lungo `lato` (come `esporta`): mai più grande di com'è.
pub fn dimensioni_con_lato(l: u32, a: u32, lato: Option<u32>) -> (u32, u32) {
    match lato {
        Some(lato) if lato != 0 && lato < l.max(a) => {
            let f = f64::from(lato) / f64::from(l.max(a));
            (
                ((f64::from(l) * f).round() as u32).max(1),
                ((f64::from(a) * f).round() as u32).max(1),
            )
        }
        _ => (l, a),
    }
}

impl Immagine {
    /// Copia ridotta al lato lungo `lato`, filtrata in lineare; `None` se la foto è già più piccola.
    fn ridotta_se_serve(
        &self,
        lato: u32,
        annulla: &AtomicBool,
    ) -> Result<Option<Immagine>, Errore> {
        let (l, a) = (self.larghezza, self.altezza);
        let (nl, na) = dimensioni_con_lato(l, a, Some(lato));
        if (nl, na) == (l, a) {
            return Ok(None);
        }
        let src = ImageBuffer::<Px<f32>, _>::from_raw(l, a, self.rgb.clone())
            .ok_or_else(|| errore("buffer non valido"))?;
        // shortcut: il ridimensionamento non si può fermare a metà, solo prima e dopo
        if annulla.load(Relaxed) {
            return Err(errore("annullata"));
        }
        let rgb = imageops::resize(&src, nl, na, FilterType::Lanczos3).into_raw();
        Ok(Some(Immagine {
            larghezza: nl,
            altezza: na,
            rgb,
            avviso: None,
            vista: self.vista,
            bianco: self.bianco.clone(),
        }))
    }

    /// Copia al lato lungo `lato` (come la foto stessa se è già più piccola): l'anteprima su cui si muovono i cursori.
    pub fn ridotta(&self, lato: u32) -> Immagine {
        match self.ridotta_se_serve(lato, &AtomicBool::new(false)) {
            Ok(Some(r)) => r,
            _ => Immagine {
                larghezza: self.larghezza,
                altezza: self.altezza,
                rgb: self.rgb.clone(),
                avviso: None,
                vista: self.vista,
                bianco: self.bianco.clone(),
            },
        }
    }

    /// I pixel come RGB a 8 bit nello spazio dato, per mostrarli (non per scriverli: l'uscita passa da `codifica`).
    /// shortcut: la curva sRGB va per tabella da 16384 voci (scarto sotto 0,3 livelli, a 8 bit) perché `powf`
    /// su ogni canale costava 30 ms su un'anteprima da 1600 px; da rifare sulla GPU quando la foto va a texture.
    pub fn in_8bit(&self, spazio: Spazio) -> Vec<u8> {
        const N: usize = 16384;
        static TABELLA: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        let tabella = TABELLA.get_or_init(|| {
            (0..N)
                .map(|i| (srgb_codifica(i as f32 / (N - 1) as f32) * 255.0).round() as u8)
                .collect()
        });
        let m = if spazio == Spazio::Srgb {
            REC2020_A_SRGB
        } else {
            REC2020_A_P3
        };
        let mut out = Vec::with_capacity(self.rgb.len());
        for p in self.rgb.chunks_exact(3) {
            let c: Rgb = per(&m, self.vista.applica([p[0], p[1], p[2]]));
            out.extend(c.map(|v| tabella[(v.clamp(0.0, 1.0) * (N - 1) as f32).round() as usize]));
        }
        out
    }
}

/// Codifica con la curva sRGB (anche Display P3 usa quella) e arrotonda; fuori gamut si taglia.
fn codifica(
    img: &Immagine,
    spazio: Spazio,
    lato: Option<u32>,
    annulla: &AtomicBool,
) -> Result<(u32, u32, Vec<f32>), Errore> {
    let ridotta = match lato {
        Some(n) => img.ridotta_se_serve(n, annulla)?,
        None => None,
    };
    let img = ridotta.as_ref().unwrap_or(img);
    let (l, a, rgb) = (img.larghezza, img.altezza, &img.rgb);
    let m = if spazio == Spazio::Srgb {
        REC2020_A_SRGB
    } else {
        REC2020_A_P3
    };
    let mut out = Vec::with_capacity(rgb.len());
    for riga in rgb.chunks(3 * l as usize * 64) {
        if annulla.load(Relaxed) {
            return Err(errore("annullata"));
        }
        for p in riga.chunks_exact(3) {
            let c: Rgb = per(&m, img.vista.applica([p[0], p[1], p[2]]));
            out.extend(c.map(|v| srgb_codifica(v.clamp(0.0, 1.0))));
        }
    }
    Ok((l, a, out))
}

/// Per le prove di colore: la foto con la vista applicata, in Rec. 2020 lineare, TIFF a 16 bit senza profilo
/// (lo stesso spazio dei riferimenti di darktable). Non protegge niente: è uno strumento, non l'esportazione.
pub fn scrivi_per_le_prove(img: &Immagine, dest: &Path) -> Result<(), Errore> {
    // image vuole i 16 bit nell'ordine di byte della macchina
    let byte: Vec<u8> = img
        .rgb
        .chunks_exact(3)
        .flat_map(|p| img.vista.applica([p[0], p[1], p[2]]))
        .flat_map(|v| ((v.clamp(0.0, 1.0) * 65535.0).round() as u16).to_ne_bytes())
        .collect();
    let mut f = BufWriter::new(File::create(dest).map_err(errore)?);
    metadati::scrivi_tiff(&mut f, &byte, img.larghezza, img.altezza, true, &[], &[])?;
    f.flush().map_err(errore)
}

/// Scrive `img` (già regolata) in `dest`. Rifiuta una destinazione protetta o già esistente (salvo `sovrascrivi`).
/// Quando `annulla` diventa vera si ferma e non lascia nulla.
pub fn esporta(
    img: &Immagine,
    dest: &Path,
    u: &Uscita,
    annulla: &AtomicBool,
) -> Result<(), Errore> {
    controlla_destinazione(dest, u)?;
    let (l, a, valori) = codifica(img, u.spazio, u.lato_lungo, annulla)?;
    let icc = profilo_icc(u.spazio)?;
    let campi = match u.metadati {
        Some(o) => metadati::da_mantenere(o, u.spazio, l, a)?,
        None => vec![],
    };

    let sedici = matches!(
        u.formato,
        Formato::Png { sedici_bit: true } | Formato::Tiff { sedici_bit: true }
    );
    // image vuole i 16 bit nell'ordine di byte della macchina
    let (byte, tipo): (Vec<u8>, _) = if sedici {
        let v = valori
            .iter()
            .flat_map(|&v| ((v * 65535.0).round() as u16).to_ne_bytes())
            .collect();
        (v, ExtendedColorType::Rgb16)
    } else {
        (
            valori.iter().map(|&v| (v * 255.0).round() as u8).collect(),
            ExtendedColorType::Rgb8,
        )
    };

    let mut tmp = Temporaneo {
        percorso: nome_temporaneo(dest),
        fatto: false,
    };
    let file = File::create_new(&tmp.percorso).map_err(errore)?;
    let mut w = Annullabile {
        w: BufWriter::new(file),
        annulla,
    };
    let exif = metadati::blocco_exif(&campi)?;
    let r = match u.formato {
        Formato::Jpeg(q) => jpeg::scrivi(&mut w, &byte, (l, a), q, &icc, exif.as_deref(), annulla),
        Formato::Png { .. } => {
            let mut e = PngEncoder::new(&mut w);
            e.set_icc_profile(icc).map_err(errore)?;
            if let Some(x) = exif {
                e.set_exif_metadata(x).map_err(errore)?;
            }
            e.write_image(&byte, l, a, tipo).map_err(errore)
        }
        Formato::Tiff { .. } => metadati::scrivi_tiff(&mut w, &byte, l, a, sedici, &icc, &campi),
    };
    r.map_err(|e| {
        if annulla.load(Relaxed) {
            errore("annullata")
        } else {
            e
        }
    })?;
    let file = w.w.into_inner().map_err(|e| errore(e.error()))?;
    file.sync_all().map_err(errore)?;
    drop(file);
    fs::rename(&tmp.percorso, dest).map_err(errore)?;
    tmp.fatto = true;
    // salvare anche la cartella rende il rename duraturo; dove non si può (Windows) si lascia
    if let Some(c) = dest.parent().filter(|c| !c.as_os_str().is_empty()) {
        let _ = File::open(c).and_then(|d| d.sync_all());
    }
    Ok(())
}

#[cfg(test)]
mod prove {
    #[test]
    fn le_misure_con_il_lato_lungo_non_ingrandiscono_mai() {
        assert_eq!(dimensioni_con_lato(6000, 4000, None), (6000, 4000));
        assert_eq!(dimensioni_con_lato(6000, 4000, Some(3000)), (3000, 2000));
        assert_eq!(dimensioni_con_lato(4000, 6000, Some(1500)), (1000, 1500));
        assert_eq!(dimensioni_con_lato(6000, 4000, Some(9000)), (6000, 4000));
        assert_eq!(dimensioni_con_lato(6000, 4000, Some(6000)), (6000, 4000));
        assert_eq!(dimensioni_con_lato(6000, 4000, Some(0)), (6000, 4000));
        assert_eq!(dimensioni_con_lato(10_000, 1, Some(100)), (100, 1));
    }

    #[test]
    fn l_8bit_per_tabella_torna_con_la_curva_esatta() {
        let rgb: Vec<f32> = (0..3000).map(|i| (i as f32 / 2999.0).powi(3)).collect();
        let img = Immagine {
            larghezza: 1000,
            altezza: 1,
            rgb,
            avviso: None,
            vista: Vista::Passthrough,
            bianco: None,
        };
        let (_, _, esatto) = codifica(&img, Spazio::Srgb, None, &AtomicBool::new(false)).unwrap();
        for (a, b) in img.in_8bit(Spazio::Srgb).iter().zip(&esatto) {
            assert!(
                (*a as f32 - b * 255.0).abs() <= 0.8,
                "{a} contro {}",
                b * 255.0
            );
        }
    }

    use super::*;
    use std::sync::atomic::AtomicBool;

    fn cartella(nome: &str) -> PathBuf {
        let c = std::env::temp_dir().join(format!("dodgeburn-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&c);
        fs::create_dir_all(&c).unwrap();
        c
    }

    /// PNG a 8 bit con il profilo dato (o nessuno), tutti i pixel uguali.
    fn scrivi_png(p: &Path, px: [u8; 3], icc: Option<Vec<u8>>) {
        let mut e = PngEncoder::new(File::create(p).unwrap());
        if let Some(i) = icc {
            e.set_icc_profile(i).unwrap();
        }
        e.write_image(&px.repeat(4), 2, 2, ExtendedColorType::Rgb8)
            .unwrap();
    }

    fn uscita<'a>(formato: Formato, spazio: Spazio, protetti: &'a [&'a Path]) -> Uscita<'a> {
        Uscita {
            formato,
            spazio,
            lato_lungo: None,
            protetti,
            sovrascrivi: false,
            metadati: None,
        }
    }

    fn leggi(p: &Path) -> (Vec<u8>, Option<Vec<u8>>) {
        let mut d = ImageReader::open(p).unwrap().into_decoder().unwrap();
        let icc = d.icc_profile().unwrap();
        (
            DynamicImage::from_decoder(d).unwrap().to_rgb8().into_raw(),
            icc,
        )
    }

    #[test]
    fn la_matrice_p3_e_l_inversa() {
        let i = crate::colore::prodotto(&REC2020_A_P3, &crate::colore::P3_A_REC2020);
        for (r, riga) in i.iter().enumerate() {
            for (c, v) in riga.iter().enumerate() {
                assert!((v - f32::from(u8::from(r == c))).abs() < 1e-4, "{i:?}");
            }
        }
    }

    #[test]
    fn senza_profilo_e_srgb_e_il_giro_torna() {
        let c = cartella("giro");
        let (i, o) = (c.join("i.png"), c.join("o.png"));
        scrivi_png(&i, [200, 100, 30], None);
        let img = apri(&i).unwrap();
        assert!(img.avviso.is_none());
        esporta(
            &img,
            &o,
            &uscita(Formato::Png { sedici_bit: false }, Spazio::Srgb, &[&i]),
            &AtomicBool::new(false),
        )
        .unwrap();
        let (px, icc) = leggi(&o);
        assert_eq!(&px[..3], &[200, 100, 30]);
        assert_eq!(icc.unwrap(), profilo_icc(Spazio::Srgb).unwrap());
    }

    #[test]
    fn rosso_srgb_in_p3_e_rosso_p3_in_srgb_si_taglia() {
        let c = cartella("p3");
        let (i, o, j, q) = (
            c.join("i.png"),
            c.join("o.png"),
            c.join("j.png"),
            c.join("q.jpg"),
        );
        scrivi_png(&i, [255, 0, 0], None);
        let no = AtomicBool::new(false);
        esporta(
            &apri(&i).unwrap(),
            &o,
            &uscita(Formato::Png { sedici_bit: false }, Spazio::DisplayP3, &[&i]),
            &no,
        )
        .unwrap();
        let (px, icc) = leggi(&o);
        // valori noti del rosso sRGB espresso in Display P3: 234, 51, 35
        for (a, b) in px[..3].iter().zip([234u8, 51, 35]) {
            assert!(a.abs_diff(b) <= 1, "{px:?}");
        }
        assert_eq!(icc.unwrap(), profilo_icc(Spazio::DisplayP3).unwrap());

        // rosso P3 puro con il suo profilo: in P3 resta 255,0,0 (C6, con la tolleranza del JPEG), in sRGB esce dal gamut e si taglia
        scrivi_png(
            &j,
            [255, 0, 0],
            Some(profilo_icc(Spazio::DisplayP3).unwrap()),
        );
        let img = apri(&j).unwrap();
        esporta(
            &img,
            &q,
            &uscita(Formato::Jpeg(100), Spazio::DisplayP3, &[&j]),
            &no,
        )
        .unwrap();
        let (px, icc) = leggi(&q);
        assert!(px[0] >= 250 && px[1] <= 6 && px[2] <= 6, "{px:?}");
        assert_eq!(icc.unwrap(), profilo_icc(Spazio::DisplayP3).unwrap());
        esporta(
            &img,
            &c.join("s.png"),
            &uscita(Formato::Png { sedici_bit: false }, Spazio::Srgb, &[&j]),
            &no,
        )
        .unwrap();
        assert_eq!(leggi(&c.join("s.png")).0[..3], [255, 0, 0]);
    }

    #[test]
    fn tiff_a_16_bit_ha_piu_di_50000_livelli() {
        // C5: una sfumatura lunga 65536 pixel in grigio, esportata senza perdere i livelli
        let c = cartella("tiff");
        let n = 65536u32;
        let rgb = (0..n)
            .flat_map(|x| [crate::colore::srgb_decodifica(x as f32 / 65535.0); 3])
            .collect();
        let sorg = Immagine {
            larghezza: n,
            altezza: 1,
            rgb,
            avviso: None,
            vista: Vista::Passthrough,
            bianco: None,
        };
        // dall'sRGB lineare al Rec. 2020 lineare, come farebbe apri()
        let rgb = sorg
            .rgb
            .chunks_exact(3)
            .flat_map(|p| per(&crate::colore::SRGB_A_REC2020, [p[0], p[1], p[2]]))
            .collect();
        let img = Immagine { rgb, ..sorg };
        let o = c.join("o.tif");
        esporta(
            &img,
            &o,
            &uscita(Formato::Tiff { sedici_bit: true }, Spazio::Srgb, &[]),
            &AtomicBool::new(false),
        )
        .unwrap();
        let t = ImageReader::open(&o)
            .unwrap()
            .decode()
            .unwrap()
            .to_rgb16()
            .into_raw();
        let mut verdi: Vec<u16> = t.chunks_exact(3).map(|p| p[1]).collect();
        verdi.dedup();
        assert!(verdi.len() > 50_000, "{}", verdi.len());
    }

    #[test]
    fn rifiuta_originale_collegamento_e_file_esistente() {
        let c = cartella("rifiuti");
        let (i, e, a) = (c.join("i.png"), c.join("e.png"), c.join("a.png"));
        scrivi_png(&i, [10, 20, 30], None);
        scrivi_png(&e, [1, 2, 3], None);
        let prima = fs::read(&i).unwrap();
        let img = apri(&i).unwrap();
        let no = AtomicBool::new(false);
        let u = uscita(Formato::Png { sedici_bit: false }, Spazio::Srgb, &[]);
        let proteggi = Uscita {
            protetti: &[&i],
            sovrascrivi: true,
            ..u
        };
        // stesso file, anche con un percorso diverso e anche con il permesso di sovrascrivere (F2)
        assert!(esporta(&img, &i, &proteggi, &no).is_err());
        assert!(esporta(&img, &c.join(".").join("i.png"), &proteggi, &no).is_err());
        #[cfg(unix)]
        {
            let l = c.join("l.png");
            std::os::unix::fs::symlink(&i, &l).unwrap();
            assert!(esporta(&img, &l, &proteggi, &no).is_err());
        }
        assert_eq!(fs::read(&i).unwrap(), prima);
        // file che esiste: no senza permesso, sì con
        assert!(esporta(&img, &e, &u, &no).is_err());
        assert_eq!(leggi(&e).0[..3], [1, 2, 3]);
        esporta(
            &img,
            &e,
            &Uscita {
                sovrascrivi: true,
                ..u
            },
            &no,
        )
        .unwrap();
        assert_eq!(leggi(&e).0[..3], [10, 20, 30]);
        esporta(&img, &a, &u, &no).unwrap();
        // nessun temporaneo rimasto
        assert!(
            fs::read_dir(&c).unwrap().all(|f| !f
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp"))
        );
    }

    #[test]
    fn annullare_non_lascia_nulla_e_non_tocca_il_file_che_c_era() {
        let c = cartella("annulla");
        let (i, o) = (c.join("i.png"), c.join("o.png"));
        scrivi_png(&i, [10, 20, 30], None);
        let img = apri(&i).unwrap();
        let u = uscita(Formato::Png { sedici_bit: false }, Spazio::Srgb, &[]);
        assert!(esporta(&img, &o, &u, &AtomicBool::new(true)).is_err());
        assert!(!o.exists());
        // anche con un file già presente e il permesso di sostituirlo
        scrivi_png(&o, [1, 2, 3], None);
        let prima = fs::read(&o).unwrap();
        assert!(
            esporta(
                &img,
                &o,
                &Uscita {
                    sovrascrivi: true,
                    ..u
                },
                &AtomicBool::new(true)
            )
            .is_err()
        );
        assert_eq!(fs::read(&o).unwrap(), prima);
        assert_eq!(fs::read_dir(&c).unwrap().count(), 2);
    }

    #[test]
    fn il_lato_lungo_riduce_e_non_ingrandisce() {
        let img = Immagine {
            larghezza: 40,
            altezza: 20,
            rgb: vec![0.2; 40 * 20 * 3],
            avviso: None,
            vista: Vista::Passthrough,
            bianco: None,
        };
        let no = AtomicBool::new(false);
        let (l, a, v) = codifica(&img, Spazio::Srgb, Some(10), &no).unwrap();
        assert_eq!((l, a, v.len()), (10, 5, 150));
        assert_eq!(codifica(&img, Spazio::Srgb, Some(400), &no).unwrap().0, 40);
    }

    #[test]
    fn regola_con_toni_alza_le_ombre_senza_toccare_le_luci() {
        // metà foto molto scura, metà chiara: le ombre +100 schiariscono solo la prima metà
        let (l, a) = (64usize, 64usize);
        let mut img = Immagine {
            larghezza: l as u32,
            altezza: a as u32,
            rgb: vec![0.0; l * a * 3],
            avviso: None,
            vista: Vista::Passthrough,
            bianco: None,
        };
        for (i, p) in img.rgb.chunks_exact_mut(3).enumerate() {
            p.fill(if i % l < l / 2 { 0.004 } else { 0.5 });
        }
        let prima = img.rgb.clone();
        img.regola(&Regolazioni {
            ombre: 100.0,
            ..Default::default()
        });
        let (scuro, chiaro) = (7 * 3 + 32 * l * 3, 55 * 3 + 32 * l * 3);
        assert!(
            img.rgb[scuro] > prima[scuro] * 1.5,
            "{} contro {}",
            img.rgb[scuro],
            prima[scuro]
        );
        assert!((img.rgb[chiaro] / prima[chiaro] - 1.0).abs() < 0.02);
        // tutti i toni a zero non costano l'analisi e non cambiano niente
        let mut ferma = Immagine {
            rgb: prima.clone(),
            avviso: None,
            vista: Vista::Passthrough,
            bianco: None,
            ..img
        };
        ferma.regola(&Regolazioni::default());
        assert_eq!(ferma.rgb, prima);
    }

    #[test]
    fn il_profilo_incorporato_non_dipende_dall_orologio() {
        // moxcms scrive l'ora nell'intestazione: senza fissarla, su una macchina lenta i due profili differivano
        let a = profilo_icc(Spazio::Srgb).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert_eq!(a, profilo_icc(Spazio::Srgb).unwrap());
        assert!(
            ColorProfile::new_from_slice(&a).is_ok(),
            "il profilo ritoccato si legge ancora"
        );
    }

    #[test]
    fn profilo_illeggibile_si_dice() {
        let c = cartella("icc");
        let i = c.join("i.png");
        scrivi_png(&i, [10, 20, 30], Some(vec![0; 40]));
        assert!(apri(&i).unwrap().avviso.is_some());
    }
}
