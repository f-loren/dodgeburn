//! Metadati dell'originale nel file esportato, mantenuti o tolti (SPEC §3.8).
//! Mantenuti vuol dire: chi e con che cosa ha scattato, i dati di ripresa e il GPS, scritti da capo.
//! Non si copia ciò che descrive il file di partenza e sulla foto nuova sarebbe falso: orientamento (i pixel
//! sono già dritti), dimensioni, spazio colore, miniatura, strisce e la MakerNote (con i suoi puntatori).
//! shortcut: XMP e IPTC dell'originale non passano; EXIF di fotocamere che mettono i dati fuori dalla IFD
//! principale e dalle sue Exif e GPS (rari) si perdono; da rifare se Lorenzo vede mancare qualcosa.

use crate::exif::leggi_campi;
use crate::immagine::Spazio;
use crate::{Errore, errore};
use exif::experimental::Writer;
use exif::{Context, Field, In, Tag, Value};
use std::io::{Cursor, Seek, Write};
use std::path::Path;

/// Campi da portare nel file di `larghezza` × `altezza` pixel, già nello spazio `spazio`.
/// Vuoto se l'originale non ha EXIF.
pub(crate) fn da_mantenere(
    originale: &Path,
    spazio: Spazio,
    larghezza: u32,
    altezza: u32,
) -> Result<Vec<Field>, Errore> {
    let Some(e) = leggi_campi(originale)? else {
        return Ok(vec![]);
    };
    let chi_e_cosa = [
        Tag::Make,
        Tag::Model,
        Tag::Artist,
        Tag::Copyright,
        Tag::ImageDescription,
    ];
    let da_sostituire = [
        Tag::MakerNote,
        Tag::PixelXDimension,
        Tag::PixelYDimension,
        Tag::ColorSpace,
        Tag::ComponentsConfiguration,
    ];
    let mut v: Vec<Field> = e
        .fields()
        .filter(|f| f.ifd_num == In::PRIMARY && !matches!(f.value, Value::Unknown(..)))
        .filter(|f| match f.tag.context() {
            Context::Tiff => chi_e_cosa.contains(&f.tag),
            Context::Exif => !da_sostituire.contains(&f.tag),
            Context::Gps => true,
            _ => false,
        })
        .cloned()
        .collect();
    let nuovo = |tag, value| Field {
        tag,
        ifd_num: In::PRIMARY,
        value,
    };
    v.push(nuovo(Tag::PixelXDimension, Value::Long(vec![larghezza])));
    v.push(nuovo(Tag::PixelYDimension, Value::Long(vec![altezza])));
    // 1 = sRGB; 0xFFFF = «guarda il profilo incorporato» (Display P3)
    let cs = if spazio == Spazio::Srgb { 1 } else { 0xFFFF };
    v.push(nuovo(Tag::ColorSpace, Value::Short(vec![cs])));
    // tre canali R, G, B (4 5 6) e uno zero, come scrive una fotocamera per un file RGB
    v.push(nuovo(
        Tag::ComponentsConfiguration,
        Value::Undefined(vec![4, 5, 6, 0], 0),
    ));
    Ok(v)
}

/// I campi come blocco TIFF, quello che JPEG (dopo `Exif\0\0`) e PNG (chunk eXIf) portano dentro.
pub(crate) fn blocco_exif(campi: &[Field]) -> Result<Option<Vec<u8>>, Errore> {
    if campi.is_empty() {
        return Ok(None);
    }
    let mut w = Writer::new();
    campi.iter().for_each(|f| w.push_field(f));
    let mut c = Cursor::new(Vec::new());
    w.write(&mut c, false).map_err(errore)?;
    Ok(Some(c.into_inner()))
}

/// TIFF non compresso, RGB a 8 o 16 bit, a strisce, con il profilo ICC e gli EXIF dati.
/// Lo scrive la stessa libreria che scrive gli EXIF, così i tipi dei campi restano quelli giusti.
pub(crate) fn scrivi_tiff<W: Write + Seek>(
    w: &mut W,
    pixel: &[u8],
    larghezza: u32,
    altezza: u32,
    sedici_bit: bool,
    icc: &[u8],
    campi: &[Field],
) -> Result<(), Errore> {
    let bit = if sedici_bit { 16u16 } else { 8 };
    let riga = larghezza as usize * 3 * usize::from(bit / 8);
    // strisce da circa 64 KiB: leggere un file grosso a pezzi non costa memoria
    let righe = (65536 / riga).max(1);
    let strisce: Vec<&[u8]> = pixel.chunks(righe * riga).collect();
    let nuovo = |tag, value| Field {
        tag,
        ifd_num: In::PRIMARY,
        value,
    };
    let mut f = vec![
        nuovo(Tag::ImageWidth, Value::Long(vec![larghezza])),
        nuovo(Tag::ImageLength, Value::Long(vec![altezza])),
        nuovo(Tag::BitsPerSample, Value::Short(vec![bit; 3])),
        nuovo(Tag::Compression, Value::Short(vec![1])),
        nuovo(Tag::PhotometricInterpretation, Value::Short(vec![2])),
        nuovo(Tag::SamplesPerPixel, Value::Short(vec![3])),
        nuovo(Tag::RowsPerStrip, Value::Long(vec![righe as u32])),
        nuovo(Tag::PlanarConfiguration, Value::Short(vec![1])),
        // 34675: profilo ICC incorporato
        nuovo(Tag(Context::Tiff, 34675), Value::Undefined(icc.to_vec(), 0)),
    ];
    f.extend(campi.iter().cloned());
    let mut wr = Writer::new();
    f.iter().for_each(|x| wr.push_field(x));
    wr.set_strips(&strisce, In::PRIMARY);
    wr.write(w, cfg!(target_endian = "little")).map_err(errore)
}

#[cfg(test)]
mod prove {
    use super::*;
    use crate::exif::{leggi, leggi_campi};
    use crate::immagine::{Formato, Uscita, apri, esporta};
    use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;

    fn campo(tag: Tag, value: Value) -> Field {
        Field {
            tag,
            ifd_num: In::PRIMARY,
            value,
        }
    }

    fn testo(s: &str) -> Value {
        Value::Ascii(vec![s.as_bytes().to_vec()])
    }

    fn razionale(n: u32, d: u32) -> exif::Rational {
        exif::Rational { num: n, denom: d }
    }

    fn cartella(nome: &str) -> PathBuf {
        let c = std::env::temp_dir().join(format!("dodgeburn-meta-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&c);
        fs::create_dir_all(&c).unwrap();
        c
    }

    /// JPEG 256×128 sintetico con EXIF: orientamento 6 (diventa 128×256), una MakerNote, dimensioni false e un GPS.
    fn sorgente(c: &Path) -> PathBuf {
        let campi = vec![
            campo(Tag::Make, testo("Nikon")),
            campo(Tag::Model, testo("D500")),
            campo(Tag::Orientation, Value::Short(vec![6])),
            campo(Tag::PhotographicSensitivity, Value::Short(vec![400])),
            campo(Tag::FocalLength, Value::Rational(vec![razionale(35, 1)])),
            campo(Tag::FNumber, Value::Rational(vec![razionale(28, 10)])),
            campo(Tag::ExposureTime, Value::Rational(vec![razionale(1, 250)])),
            campo(Tag::DateTimeOriginal, testo("2026:12:07 10:35:29")),
            campo(Tag::SubSecTimeOriginal, testo("5")),
            campo(Tag::MakerNote, Value::Undefined(vec![1, 2, 3, 4], 0)),
            campo(Tag::PixelXDimension, Value::Long(vec![9999])),
            campo(Tag::GPSLatitudeRef, testo("N")),
            campo(
                Tag::GPSLatitude,
                Value::Rational(vec![razionale(45, 1), razionale(30, 1), razionale(0, 1)]),
            ),
        ];
        let p = c.join("sorgente.jpg");
        let mut e = image::codecs::jpeg::JpegEncoder::new(fs::File::create(&p).unwrap());
        e.set_exif_metadata(blocco_exif(&campi).unwrap().unwrap())
            .unwrap();
        // abbastanza grande perché image legga il profilo ICC dei TIFF (nei file minuscoli i suoi limiti lo rifiutano)
        e.write_image(&[128u8; 256 * 128 * 3], 256, 128, ExtendedColorType::Rgb8)
            .unwrap();
        p
    }

    fn uscita(formato: Formato, spazio: Spazio, orig: Option<&Path>) -> Uscita<'_> {
        Uscita {
            formato,
            spazio,
            lato_lungo: None,
            protetti: &[],
            sovrascrivi: false,
            metadati: orig,
        }
    }

    fn atteso() -> crate::exif::Scatto {
        crate::exif::Scatto {
            iso: Some(400),
            focale_mm: Some(35.0),
            diaframma: Some(2.8),
            tempo: Some((1, 250)),
            data: Some("2026-12-07 10:35:29.500000".into()),
        }
    }

    #[test]
    fn legge_i_dati_di_scatto_e_li_scrive_per_il_pannello() {
        let c = cartella("legge");
        let s = leggi(&sorgente(&c)).unwrap();
        assert_eq!(s, atteso());
        assert_eq!(s.etichetta_iso().as_deref(), Some("ISO 400"));
        assert_eq!(s.etichetta_focale().as_deref(), Some("35 mm"));
        let mezzo = crate::exif::Scatto {
            focale_mm: Some(17.5),
            ..s.clone()
        };
        assert_eq!(mezzo.etichetta_focale().as_deref(), Some("17,5 mm"));
        assert_eq!(s.etichetta_diaframma().as_deref(), Some("f/2,8"));
        let tempo = |n, d| {
            crate::exif::Scatto {
                tempo: Some((n, d)),
                ..Default::default()
            }
            .etichetta_tempo()
        };
        assert_eq!(tempo(1, 250).as_deref(), Some("1/250 s"));
        assert_eq!(tempo(10, 2500).as_deref(), Some("1/250 s"));
        assert_eq!(tempo(3, 10).as_deref(), Some("0,3 s"));
        assert_eq!(tempo(2, 1).as_deref(), Some("2 s"));
        // un file senza EXIF non è un errore
        let png = c.join("n.png");
        image::RgbImage::new(2, 2).save(&png).unwrap();
        assert_eq!(leggi(&png).unwrap(), Default::default());
        // una data che non è una data (fotocamera senza orologio) non si ordina
        let d = c.join("d.jpg");
        let mut e = image::codecs::jpeg::JpegEncoder::new(fs::File::create(&d).unwrap());
        let f = [campo(Tag::DateTimeOriginal, testo("0000:00:00 00:00:00"))];
        e.set_exif_metadata(blocco_exif(&f).unwrap().unwrap())
            .unwrap();
        e.write_image(&[0u8; 12], 2, 2, ExtendedColorType::Rgb8)
            .unwrap();
        assert_eq!(leggi(&d).unwrap().data, None);
    }

    #[test]
    fn i_metadati_passano_in_ogni_formato_e_l_orientamento_no() {
        let c = cartella("passano");
        let s = sorgente(&c);
        let img = apri(&s).unwrap();
        assert_eq!((img.larghezza, img.altezza), (128, 256));
        let no = AtomicBool::new(false);
        for (n, formato, spazio) in [
            ("a.jpg", Formato::Jpeg(90), Spazio::Srgb),
            (
                "b.png",
                Formato::Png { sedici_bit: true },
                Spazio::DisplayP3,
            ),
            ("c.tif", Formato::Tiff { sedici_bit: false }, Spazio::Srgb),
            (
                "d.tif",
                Formato::Tiff { sedici_bit: true },
                Spazio::DisplayP3,
            ),
        ] {
            let d = c.join(n);
            esporta(&img, &d, &uscita(formato, spazio, Some(&s)), &no).unwrap();
            assert_eq!(leggi(&d).unwrap(), atteso(), "{n}");
            let e = leggi_campi(&d).unwrap().unwrap();
            let v = |t| e.get_field(t, In::PRIMARY).map(|f| f.value.clone());
            let num = |t| v(t).and_then(|x| x.get_uint(0));
            assert!(
                matches!(v(Tag::Make), Some(Value::Ascii(a)) if a == [b"Nikon"]),
                "{n}"
            );
            assert!(v(Tag::GPSLatitude).is_some(), "{n}");
            // i pixel sono già dritti, la MakerNote ha puntatori suoi, le dimensioni sono quelle nuove
            assert!(v(Tag::Orientation).is_none(), "{n}");
            assert!(v(Tag::MakerNote).is_none(), "{n}");
            assert_eq!(num(Tag::PixelXDimension), Some(128), "{n}");
            assert_eq!(num(Tag::PixelYDimension), Some(256), "{n}");
            let cs = if spazio == Spazio::Srgb { 1 } else { 0xFFFF };
            assert_eq!(num(Tag::ColorSpace), Some(cs), "{n}");
            // il file si apre ancora, con le sue dimensioni e il suo profilo
            let mut dec = ImageReader::open(&d).unwrap().into_decoder().unwrap();
            assert_eq!(dec.dimensions(), (128, 256), "{n}");
            assert!(dec.icc_profile().unwrap().is_some(), "{n}");
        }
        // il TIFF a mano e il PNG hanno gli stessi pixel a 16 bit
        let p16 = |n| {
            ImageReader::open(c.join(n))
                .unwrap()
                .decode()
                .unwrap()
                .to_rgb16()
                .into_raw()
        };
        assert_eq!(p16("b.png"), p16("d.tif"));
    }

    #[test]
    fn senza_metadati_non_resta_niente_di_personale() {
        let c = cartella("senza");
        let s = sorgente(&c);
        let img = apri(&s).unwrap();
        let no = AtomicBool::new(false);
        for (n, formato) in [
            ("a.jpg", Formato::Jpeg(90)),
            ("b.png", Formato::Png { sedici_bit: false }),
            ("c.tif", Formato::Tiff { sedici_bit: false }),
        ] {
            let d = c.join(n);
            esporta(&img, &d, &uscita(formato, Spazio::Srgb, None), &no).unwrap();
            let e = leggi_campi(&d).unwrap();
            assert!(
                e.is_none_or(|e| e.get_field(Tag::Make, In::PRIMARY).is_none()
                    && e.get_field(Tag::GPSLatitude, In::PRIMARY).is_none()),
                "{n}"
            );
            assert_eq!(leggi(&d).unwrap().iso, None, "{n}");
        }
    }

    #[test]
    fn un_originale_senza_exif_si_esporta_lo_stesso() {
        let c = cartella("vuoto");
        let s = c.join("s.png");
        DynamicImage::new_rgb8(2, 2).save(&s).unwrap();
        let img = apri(&s).unwrap();
        let d = c.join("o.jpg");
        esporta(
            &img,
            &d,
            &uscita(Formato::Jpeg(90), Spazio::Srgb, Some(&s)),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(leggi(&d).unwrap(), Default::default());
    }
}
