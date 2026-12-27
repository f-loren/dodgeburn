//! Le foto di una cartella: quelle che il motore sa aprire, in ordine di data di scatto (SPEC §3.1). Solo la cartella stessa
//! (niente sottocartelle), e senza i file nascosti né quelli accanto di Dodgeburn (`.xmp`, copie).
//! Senza data di scatto (PNG, file senza EXIF) una foto va in fondo, in ordine di nome.
//! shortcut: a pari data il nome senza contare le maiuscole né i numeri («img10» viene prima di «img2»);
//! i RAW sono quelli che `raw::e_raw` riconosce dall'estensione.

use std::path::{Path, PathBuf};

const ESTENSIONI: [&str; 5] = ["jpg", "jpeg", "png", "tif", "tiff"];

pub struct Elenco {
    pub cartella: PathBuf,
    pub foto: Vec<PathBuf>,
    /// quale foto mostrare per prima
    pub corrente: usize,
}

fn e_foto(p: &Path) -> bool {
    let nascosto = p
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with('.'));
    let estensione = p
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    !nascosto
        && (ESTENSIONI.contains(&estensione.as_str()) || dodgeburn_motore::raw::e_raw(p))
        && p.is_file()
}

/// Il nome vero di una cartella, senza `..` né collegamenti: così una foto ha un nome solo, comunque la si chieda.
pub fn vera(c: &Path) -> PathBuf {
    senza_prefisso(std::fs::canonicalize(c).unwrap_or_else(|_| c.to_path_buf()))
}

/// Windows dà il nome «verbatim» (`\\?\C:\…`), che in finestra non deve comparire.
fn senza_prefisso(p: PathBuf) -> PathBuf {
    let Some(s) = p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) else {
        return p;
    };
    if let Some(rete) = s.strip_prefix(r"UNC\") {
        return format!(r"\\{rete}").into();
    }
    // senza lettera di unità (`Volume{…}`) il prefisso serve
    if s.as_bytes().get(1) == Some(&b':') {
        s.into()
    } else {
        p
    }
}

/// `percorso` è una cartella (si parte dalla prima foto) o una foto (si apre la sua cartella su di lei).
pub fn apri(percorso: &Path) -> Result<Elenco, String> {
    let (cartella, scelta) = if percorso.is_dir() {
        (percorso.to_path_buf(), None)
    } else {
        let c = percorso
            .parent()
            .filter(|c| !c.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf();
        (c, Some(percorso.to_path_buf()))
    };
    // il nome vero si dà qui, da dove passano sia l'argomento sia il dialogo
    let cartella = vera(&cartella);
    let mut foto: Vec<PathBuf> = std::fs::read_dir(&cartella)
        .map_err(|e| format!("{}: {e}", cartella.display()))?
        .flatten()
        .map(|v| v.path())
        .filter(|p| e_foto(p))
        .collect();
    // la data si legge una volta per foto: sono letture di intestazioni, ma non vanno ripetute a ogni confronto
    foto.sort_by_cached_key(|p| {
        let data = dodgeburn_motore::exif::leggi(p).ok().and_then(|s| s.data);
        (
            data.is_none(),
            data,
            p.file_name().map(|n| n.to_string_lossy().to_lowercase()),
        )
    });
    if foto.is_empty() {
        return Err(format!("nessuna foto in {}", cartella.display()));
    }
    let corrente = scelta
        .and_then(|s| foto.iter().position(|p| p.file_name() == s.file_name()))
        .unwrap_or(0);
    Ok(Elenco {
        cartella,
        foto,
        corrente,
    })
}

#[cfg(test)]
mod prove {
    use super::*;

    #[test]
    fn il_prefisso_di_windows_non_arriva_in_finestra() {
        for (da, a) in [
            (r"\\?\C:\Foto", r"C:\Foto"),
            (r"\\?\UNC\server\foto", r"\\server\foto"),
            (r"\\?\Volume{1}\foto", r"\\?\Volume{1}\foto"),
            ("/foto", "/foto"),
        ] {
            assert_eq!(senza_prefisso(da.into()), PathBuf::from(a));
        }
    }

    #[test]
    fn elenca_le_foto_in_ordine_e_salta_il_resto() {
        let d = std::env::temp_dir().join(format!("dodgeburn-cartella-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sotto")).unwrap();
        for n in [
            "b.JPG",
            "a.png",
            "c.tif",
            ".nascosta.jpg",
            "a.png.xmp",
            "note.txt",
            "d.NEF",
        ] {
            std::fs::write(d.join(n), b"x").unwrap();
        }
        std::fs::write(d.join("sotto/z.jpg"), b"x").unwrap();
        let nomi = |e: &Elenco| -> Vec<String> {
            e.foto
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into())
                .collect()
        };
        let e = apri(&d).unwrap();
        assert_eq!(nomi(&e), ["a.png", "b.JPG", "c.tif", "d.NEF"]);
        assert_eq!(e.corrente, 0);
        // una foto apre la sua cartella e parte da lei
        let e = apri(&d.join("b.JPG")).unwrap();
        assert_eq!((nomi(&e).len(), e.corrente), (4, 1));
        // una cartella senza foto è un errore, non una finestra vuota
        std::fs::create_dir_all(d.join("vuota")).unwrap();
        assert!(apri(&d.join("vuota")).is_err());
    }

    /// Un JPEG ridotto alle sole intestazioni: basta a dire la data di scatto.
    fn jpeg_con_data(data: &str) -> Vec<u8> {
        let mut t = b"MM\0*\0\0\0\x08".to_vec();
        // IFD0: un campo, il puntatore alla IFD Exif (a 26)
        t.extend(b"\0\x01\x87\x69\0\x04\0\0\0\x01\0\0\0\x1a\0\0\0\0");
        // IFD Exif: DateTimeOriginal, 20 byte a 44
        t.extend(b"\0\x01\x90\x03\0\x02\0\0\0\x14\0\0\0\x2c\0\0\0\0");
        t.extend(data.as_bytes());
        t.push(0);
        let mut j = b"\xff\xd8\xff\xe1".to_vec();
        j.extend(((t.len() + 8) as u16).to_be_bytes());
        j.extend(b"Exif\0\0");
        j.extend(t);
        j.extend(b"\xff\xd9");
        j
    }

    #[test]
    fn l_ordine_e_quello_di_scatto_e_chi_non_ha_la_data_va_in_fondo() {
        let d = std::env::temp_dir().join(format!("dodgeburn-ordine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.jpg"), jpeg_con_data("2026:12:07 12:00:00")).unwrap();
        std::fs::write(d.join("b.jpg"), jpeg_con_data("2026:12:07 10:00:00")).unwrap();
        std::fs::write(d.join("c.jpg"), jpeg_con_data("0000:00:00 00:00:00")).unwrap();
        std::fs::write(d.join("d.png"), b"x").unwrap();
        let e = apri(&d).unwrap();
        let nomi: Vec<_> = e
            .foto
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(nomi, ["b.jpg", "a.jpg", "c.jpg", "d.png"]);
    }
}
