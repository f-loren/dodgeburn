//! La ricetta di una foto nel file XMP accanto: `foto.NEF.xmp` (SPEC §3.7, R35). Il blocco di Dodgeburn ha un
//! suo spazio dei nomi; se il file esiste già (darktable, per esempio) si aggiorna solo quel blocco e il resto
//! resta com'è. Regole: scrittura su temporaneo + fsync + rename; un file illeggibile non si riscrive mai, si
//! rinomina in copia con data e ora; un file di una versione più nuova non si riscrive.
//! shortcut: la ricetta ha solo le regolazioni; livelli, maschere e l'impronta dei file pesanti arrivano con loro.

use crate::immagine::nome_temporaneo;
use crate::regolazioni::Regolazioni;
use crate::{Errore, errore};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use xmp_toolkit::{XmpMeta, XmpValue};

/// Versione del formato della ricetta scritta da questa versione dell'app.
pub const VERSIONE: i32 = 1;
const NS: &str = "https://github.com/f-loren/dodgeburn/ns/1.0/";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ricetta {
    pub regolazioni: Regolazioni,
}

/// Che cosa c'era accanto alla foto.
#[derive(Debug, PartialEq)]
pub enum Esito {
    /// Nessun file, o un file senza il blocco di Dodgeburn: si parte da una ricetta vuota.
    Nuovo,
    Letta(Ricetta),
    /// Scritta da una versione più nuova: si mostra ma non si riscrive.
    PiuNuova(Ricetta),
    /// Illeggibile o troncato: rinominato in `copia`, si riparte da una ricetta vuota.
    Illeggibile {
        copia: PathBuf,
    },
}

/// `foto.NEF` → `foto.NEF.xmp`.
pub fn percorso(foto: &Path) -> PathBuf {
    let mut s = foto.as_os_str().to_owned();
    s.push(".xmp");
    PathBuf::from(s)
}

fn campi(r: &mut Regolazioni) -> [(&'static str, &mut f32); 10] {
    [
        ("Temperatura", &mut r.temperatura),
        ("Tinta", &mut r.tinta),
        ("Esposizione", &mut r.esposizione),
        ("Saturazione", &mut r.saturazione),
        ("Vividezza", &mut r.vividezza),
        ("Contrasto", &mut r.contrasto),
        ("AlteLuci", &mut r.alte_luci),
        ("Ombre", &mut r.ombre),
        ("PuntoNero", &mut r.punto_nero),
        ("Luminosita", &mut r.luminosita),
    ]
}

enum Letto {
    SenzaBlocco,
    Blocco { versione: i32, ricetta: Ricetta },
    Illeggibile,
}

fn analizza(testo: &str) -> Letto {
    let Ok(meta) = testo.parse::<XmpMeta>() else {
        return Letto::Illeggibile;
    };
    if !meta.contains_property(NS, "Versione") {
        return Letto::SenzaBlocco;
    }
    let Some(versione) = meta
        .property(NS, "Versione")
        .and_then(|v| v.value.parse::<i32>().ok())
    else {
        return Letto::Illeggibile;
    };
    let mut ricetta = Ricetta::default();
    for (nome, campo) in campi(&mut ricetta.regolazioni) {
        // un campo che manca vale zero (una versione più vecchia o più nuova non lo conosce); uno che c'è ma
        // non è un numero finito rende illeggibile la ricetta
        if let Some(v) = meta.property(NS, nome) {
            match v.value.parse::<f32>() {
                Ok(x) if x.is_finite() => *campo = x,
                _ => return Letto::Illeggibile,
            }
        }
    }
    Letto::Blocco { versione, ricetta }
}

/// Rinomina `file` in una copia con data e ora (UTC), senza mai sovrascrivere un'altra copia.
fn metti_da_parte(file: &Path) -> Result<PathBuf, Errore> {
    let base = format!(
        "{}.illeggibile-{}",
        file.display(),
        data_ora(SystemTime::now())
    );
    let mut copia = PathBuf::from(&base);
    for n in 2.. {
        if !copia.exists() {
            break;
        }
        copia = PathBuf::from(format!("{base}-{n}"));
    }
    fs::rename(file, &copia).map_err(errore)?;
    Ok(copia)
}

/// `AAAAMMGG-HHMMSS` in UTC.
fn data_ora(t: SystemTime) -> String {
    let s = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (giorni, resto) = (s.div_euclid(86_400), s.rem_euclid(86_400));
    // giorni dal 1970 → data civile (Howard Hinnant, «civil_from_days»)
    let z = giorni + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let giorno = doy - (153 * mp + 2) / 5 + 1;
    let mese = if mp < 10 { mp + 3 } else { mp - 9 };
    let anno = yoe + era * 400 + i64::from(mese <= 2);
    format!(
        "{anno:04}{mese:02}{giorno:02}-{:02}{:02}{:02}",
        resto / 3600,
        resto % 3600 / 60,
        resto % 60
    )
}

/// Legge la ricetta accanto a `foto`. Un file illeggibile viene messo da parte (mai riscritto).
pub fn apri(foto: &Path) -> Result<Esito, Errore> {
    let file = percorso(foto);
    let testo = match fs::read(&file) {
        Ok(b) => String::from_utf8(b).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Esito::Nuovo),
        Err(e) => return Err(errore(e)),
    };
    Ok(match testo.as_deref().map(analizza) {
        Some(Letto::SenzaBlocco) => Esito::Nuovo,
        Some(Letto::Blocco { versione, ricetta }) if versione > VERSIONE => {
            Esito::PiuNuova(ricetta)
        }
        Some(Letto::Blocco { ricetta, .. }) => Esito::Letta(ricetta),
        Some(Letto::Illeggibile) | None => Esito::Illeggibile {
            copia: metti_da_parte(&file)?,
        },
    })
}

/// Toglie i temporanei lasciati da un processo morto a metà salvataggio (`.<nome>.<pid>.tmp`).
/// shortcut: parte dal presupposto di un solo programma che scrive accanto alla foto; con due, uno potrebbe
/// togliere il temporaneo dell'altro (che allora fallisce e riprova al salvataggio dopo).
fn pulisci_temporanei(file: &Path) {
    let (Some(cartella), Some(nome)) = (file.parent(), file.file_name()) else {
        return;
    };
    let prefisso = format!(".{}.", nome.to_string_lossy());
    let Ok(voci) = fs::read_dir(cartella) else {
        return;
    };
    for v in voci.flatten() {
        let n = v.file_name().to_string_lossy().into_owned();
        let pid = n
            .strip_prefix(&prefisso)
            .and_then(|r| r.strip_suffix(".tmp"));
        if pid.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
            let _ = fs::remove_file(v.path());
        }
    }
}

/// Scrive la ricetta nel blocco di Dodgeburn di `foto.xmp`, lasciando il resto del file com'è. Rifiuta di
/// riscrivere un file di una versione più nuova; uno illeggibile lo mette da parte e ne scrive uno nuovo.
pub fn salva(foto: &Path, ricetta: &Ricetta) -> Result<(), Errore> {
    let file = percorso(foto);
    let esistente = match fs::read(&file) {
        Ok(b) => Some(String::from_utf8(b).ok()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(errore(e)),
    };
    let mut meta = match esistente {
        None => XmpMeta::new().map_err(errore)?,
        Some(testo) => match testo.as_deref().map(analizza) {
            Some(Letto::Blocco { versione, .. }) if versione > VERSIONE => {
                return Err(errore(format!(
                    "{} è di una versione più nuova di Dodgeburn: non lo riscrivo",
                    file.display()
                )));
            }
            Some(Letto::Illeggibile) | None => {
                metti_da_parte(&file)?;
                XmpMeta::new().map_err(errore)?
            }
            Some(_) => testo
                .as_deref()
                .and_then(|t| t.parse().ok())
                .ok_or_else(|| errore("XMP illeggibile"))?,
        },
    };
    XmpMeta::register_namespace(NS, "dodgeburn").map_err(errore)?;
    let mut r = ricetta.regolazioni;
    let scrivi = |meta: &mut XmpMeta, nome: &str, v: String| {
        meta.set_property(NS, nome, &XmpValue::new(v))
            .map_err(errore)
    };
    scrivi(&mut meta, "Versione", VERSIONE.to_string())?;
    for (nome, v) in campi(&mut r) {
        scrivi(&mut meta, nome, v.to_string())?;
    }
    let testo = meta.to_string();

    pulisci_temporanei(&file);
    let temp = nome_temporaneo(&file);
    let scritto = (|| {
        let mut f = File::create(&temp)?;
        f.write_all(testo.as_bytes())?;
        f.sync_all()?;
        fs::rename(&temp, &file)
    })();
    if let Err(e) = scritto {
        let _ = fs::remove_file(&temp);
        return Err(errore(e));
    }
    Ok(())
}

#[cfg(test)]
mod prove {
    use super::*;

    fn cartella(nome: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("dodgeburn-sidecar-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn ricetta() -> Ricetta {
        Ricetta {
            regolazioni: Regolazioni {
                temperatura: 12.5,
                esposizione: -0.35,
                ombre: 40.0,
                luminosita: -7.25,
                ..Regolazioni::default()
            },
        }
    }

    #[test]
    fn data_civile() {
        assert_eq!(data_ora(UNIX_EPOCH), "19700101-000000");
        // 2026-12-05 18:09:12 UTC
        let t = UNIX_EPOCH + std::time::Duration::from_secs(1_796_494_152);
        assert_eq!(data_ora(t), "20261205-180912");
        // 29 febbraio di un anno bisestile
        let t = UNIX_EPOCH + std::time::Duration::from_secs(1_709_208_000);
        assert_eq!(data_ora(t), "20240229-120000");
    }

    #[test]
    fn scrive_e_rilegge_la_stessa_ricetta() {
        let d = cartella("giro");
        let foto = d.join("IMG.NEF");
        assert_eq!(apri(&foto).unwrap(), Esito::Nuovo);
        salva(&foto, &ricetta()).unwrap();
        assert!(percorso(&foto).ends_with("IMG.NEF.xmp"));
        assert_eq!(apri(&foto).unwrap(), Esito::Letta(ricetta()));
        // nessun temporaneo rimasto
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
    }

    #[test]
    fn un_xmp_di_un_altro_programma_resta_com_e() {
        let d = cartella("altro");
        let foto = d.join("IMG.NEF");
        let altro = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:darktable="http://darktable.sf.net/" darktable:xmp_version="5" darktable:history_end="3"/></rdf:RDF></x:xmpmeta>"#;
        fs::write(percorso(&foto), altro).unwrap();
        assert_eq!(apri(&foto).unwrap(), Esito::Nuovo);
        salva(&foto, &ricetta()).unwrap();
        let testo = fs::read_to_string(percorso(&foto)).unwrap();
        assert!(
            testo.contains("darktable:history_end") && testo.contains("history_end"),
            "{testo}"
        );
        assert!(testo.contains("darktable.sf.net"));
        assert_eq!(apri(&foto).unwrap(), Esito::Letta(ricetta()));
    }

    #[test]
    fn un_file_troncato_si_mette_da_parte_e_non_si_riscrive() {
        let d = cartella("troncato");
        let foto = d.join("IMG.NEF");
        salva(&foto, &ricetta()).unwrap();
        let intero = fs::read(percorso(&foto)).unwrap();
        fs::write(percorso(&foto), &intero[..intero.len() / 2]).unwrap();
        let Esito::Illeggibile { copia } = apri(&foto).unwrap() else {
            panic!("doveva essere illeggibile");
        };
        assert_eq!(
            fs::read(&copia).unwrap(),
            &intero[..intero.len() / 2],
            "la copia è identica"
        );
        assert!(
            !percorso(&foto).exists(),
            "non resta niente al vecchio nome"
        );
        // un nuovo salvataggio riparte da zero e non tocca la copia
        salva(&foto, &ricetta()).unwrap();
        assert_eq!(apri(&foto).unwrap(), Esito::Letta(ricetta()));
        assert_eq!(fs::read(&copia).unwrap(), &intero[..intero.len() / 2]);
    }

    #[test]
    fn una_ricetta_con_un_campo_non_numerico_e_illeggibile() {
        let d = cartella("campo");
        let foto = d.join("IMG.NEF");
        salva(&foto, &ricetta()).unwrap();
        let t = fs::read_to_string(percorso(&foto))
            .unwrap()
            .replace("12.5", "dodici");
        fs::write(percorso(&foto), t).unwrap();
        assert!(matches!(apri(&foto).unwrap(), Esito::Illeggibile { .. }));
    }

    #[test]
    fn una_versione_piu_nuova_si_legge_ma_non_si_riscrive() {
        let d = cartella("nuova");
        let foto = d.join("IMG.NEF");
        salva(&foto, &ricetta()).unwrap();
        let t = fs::read_to_string(percorso(&foto)).unwrap();
        let t = t
            .replace("<dodgeburn:Versione>1<", "<dodgeburn:Versione>9<")
            .replace("dodgeburn:Versione=\"1\"", "dodgeburn:Versione=\"9\"");
        assert!(
            t.contains("Versione>9<") || t.contains("Versione=\"9\""),
            "{t}"
        );
        fs::write(percorso(&foto), &t).unwrap();
        assert_eq!(apri(&foto).unwrap(), Esito::PiuNuova(ricetta()));
        assert!(salva(&foto, &Ricetta::default()).is_err());
        assert_eq!(
            fs::read_to_string(percorso(&foto)).unwrap(),
            t,
            "file intatto"
        );
    }

    #[test]
    fn un_temporaneo_abbandonato_non_disturba() {
        let d = cartella("temp");
        let foto = d.join("IMG.NEF");
        salva(&foto, &ricetta()).unwrap();
        // come se il processo fosse morto a metà di un altro salvataggio
        let rimasto = nome_temporaneo(&percorso(&foto));
        fs::write(&rimasto, b"<x:xmpmeta").unwrap();
        assert_eq!(apri(&foto).unwrap(), Esito::Letta(ricetta()));
        // il salvataggio dopo lo toglie
        salva(&foto, &ricetta()).unwrap();
        assert!(!rimasto.exists());
    }
}
