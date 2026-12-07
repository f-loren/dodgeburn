//! Le foto di una cartella: quelle che il motore sa aprire, in ordine di nome. Solo la cartella stessa
//! (niente sottocartelle), e senza i file nascosti né quelli accanto di Dodgeburn (`.xmp`, copie).
//! shortcut: ordine per nome senza contare le maiuscole né i numeri («img10» viene prima di «img2»);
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
    let mut foto: Vec<PathBuf> = std::fs::read_dir(&cartella)
        .map_err(|e| format!("{}: {e}", cartella.display()))?
        .flatten()
        .map(|v| v.path())
        .filter(|p| e_foto(p))
        .collect();
    foto.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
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
}
