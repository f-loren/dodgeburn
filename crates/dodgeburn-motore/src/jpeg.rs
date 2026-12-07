//! JPEG con jpegli, il codificatore di Google (SPEC §3.8): a parità di qualità i file escono più piccoli
//! di quelli di `image`. La libreria segnala gli errori con un panic che attraversa il C: si prende qui, una volta.
//! shortcut: su Windows jpegli non si collega (vedi Cargo.toml) e si usa il codificatore di `image`;
//! da togliere quando il build di jpegli-sys regge MSVC.

use crate::{Errore, errore};
#[cfg(not(windows))]
use jpegli::{ColorSpace, Compress, Marker};
#[cfg(not(windows))]
use std::io;
use std::io::Write;
#[cfg(not(windows))]
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::AtomicBool;
#[cfg(not(windows))]
use std::sync::atomic::Ordering::Relaxed;

#[cfg(windows)]
pub(crate) fn scrivi<W: Write>(
    w: W,
    pixel: &[u8],
    (larghezza, altezza): (u32, u32),
    qualita: u8,
    icc: &[u8],
    exif: Option<&[u8]>,
    _annulla: &AtomicBool,
) -> Result<(), Errore> {
    use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder};
    let mut e = JpegEncoder::new_with_quality(w, qualita.clamp(1, 100));
    e.set_icc_profile(icc.to_vec()).map_err(errore)?;
    if let Some(x) = exif {
        e.set_exif_metadata(x.to_vec()).map_err(errore)?;
    }
    e.write_image(pixel, larghezza, altezza, ExtendedColorType::Rgb8)
        .map_err(errore)
}

/// `pixel`: RGB a 8 bit, riga dopo riga. `exif`: blocco TIFF (senza `Exif\0\0`). Il profilo ICC c'è sempre.
/// Controlla `annulla` ogni 64 righe.
#[cfg(not(windows))]
pub(crate) fn scrivi<W: Write>(
    w: W,
    pixel: &[u8],
    (larghezza, altezza): (u32, u32),
    qualita: u8,
    icc: &[u8],
    exif: Option<&[u8]>,
    annulla: &AtomicBool,
) -> Result<(), Errore> {
    // un marcatore JPEG porta al più 65533 byte, di cui 6 sono «Exif\0\0»
    if exif.is_some_and(|x| x.len() > 65533 - 6) {
        return Err(errore("metadati troppo grandi per un JPEG (oltre 64 KiB)"));
    }
    let riga = larghezza as usize * 3;
    catch_unwind(AssertUnwindSafe(|| -> io::Result<()> {
        let mut c = Compress::new(ColorSpace::JCS_RGB);
        c.set_size(larghezza as usize, altezza as usize);
        c.set_quality(f32::from(qualita.clamp(1, 100)));
        let mut c = c.start_compress(w)?;
        if let Some(x) = exif {
            c.write_marker(Marker::APP(1), &[b"Exif\0\0", x].concat());
        }
        c.write_icc_profile(icc);
        for righe in pixel.chunks(riga * 64) {
            if annulla.load(Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            c.write_scanlines(righe)?;
        }
        c.finish().map(drop)
    }))
    .map_err(|_| errore("jpegli: errore nella codifica"))?
    .map_err(errore)
}
