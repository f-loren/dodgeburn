//! La ricetta di una foto nel file XMP accanto: `foto.NEF.xmp` (SPEC §3.7, R35). Il blocco di Dodgeburn ha un
//! suo spazio dei nomi; se il file esiste già (darktable, per esempio) si aggiorna solo quel blocco e il resto
//! resta com'è. Regole: scrittura su temporaneo + fsync + rename; un file illeggibile non si riscrive mai, si
//! rinomina in copia con data e ora; un file di una versione più nuova non si riscrive; una ricetta cambiata da
//! fuori si sostituisce solo dopo aver tenuto una copia del file.
//! La ricetta ha le regolazioni (una proprietà per cursore), il ritaglio e i livelli con le maschere (ognuno un
//! testo JSON in una proprietà: `Ritaglio`, `Livelli`). Versione 2 dal ritaglio e dai livelli in poi.
//! shortcut: dei livelli si salvano solo quelli di regolazione, con le loro maschere in ogni forma; quelli di pixel,
//! le pennellate pesanti e l'impronta dei file pesanti (SPEC §3.7, cartella `foto.NEF.dodgeburn/`) arrivano con
//! l'importazione di immagini; fino ad allora un livello di pixel non entra nel file.

use crate::immagine::nome_temporaneo;
use crate::livelli::{Contenuto, Fusione, Livello};
use crate::maschere::Maschera;
use crate::regolazioni::Regolazioni;
use crate::ritaglio::Ritaglio;
use crate::{Errore, errore};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use xmp_toolkit::{XmpMeta, XmpValue};

/// Versione del formato della ricetta scritta da questa versione dell'app.
pub const VERSIONE: i32 = 2;
const NS: &str = "https://github.com/f-loren/dodgeburn/ns/1.0/";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ricetta {
    pub regolazioni: Regolazioni,
    /// `None` è la foto intera
    pub ritaglio: Option<Ritaglio>,
    /// dal basso in alto, sopra la foto
    pub livelli: Vec<Livello>,
}

/// Un livello di regolazione come sta nel file.
#[derive(Serialize, Deserialize)]
struct LivelloSalvato {
    nome: String,
    visibile: bool,
    opacita: f32,
    fusione: Fusione,
    regolazioni: Regolazioni,
    maschera: Option<Maschera>,
}

fn livelli_in_testo(livelli: &[Livello]) -> Result<String, Errore> {
    let salvati: Vec<_> = livelli
        .iter()
        .filter_map(|l| match &l.contenuto {
            Contenuto::Regolazione(r) => Some(LivelloSalvato {
                nome: l.nome.clone(),
                visibile: l.visibile,
                opacita: l.opacita,
                fusione: l.fusione,
                regolazioni: *r,
                maschera: l.maschera.clone(),
            }),
            Contenuto::Pixel(_) => None,
        })
        .collect();
    serde_json::to_string(&salvati).map_err(errore)
}

fn livelli_da_testo(testo: &str) -> Option<Vec<Livello>> {
    let salvati: Vec<LivelloSalvato> = serde_json::from_str(testo).ok()?;
    Some(
        salvati
            .into_iter()
            .map(|s| Livello {
                nome: s.nome,
                visibile: s.visibile,
                opacita: s.opacita,
                fusione: s.fusione,
                contenuto: Contenuto::Regolazione(s.regolazioni),
                maschera: s.maschera,
            })
            .collect(),
    )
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

/// Il testo è un XML ben formato dall'inizio alla fine. Serve perché `xmp_toolkit` accetta anche un file tronco e
/// ne legge quello che c'è: una ricetta a metà passerebbe per buona. Un file di soli spazi non ha niente da
/// perdere; uno di 0 byte, o di soli byte zero, è un salvataggio mai arrivato sul disco.
fn intero(testo: &str) -> bool {
    // gli zeri in coda sono il riempimento di certi programmi. Solo in coda: al parser va il testo com'è, e con
    // qualcosa prima di `<?xml` lo darebbe per vuoto
    let xml = testo.trim_end_matches(|c: char| c == '\0' || c.is_whitespace());
    if xml.is_empty() {
        !testo.is_empty() && !testo.contains('\0')
    } else {
        roxmltree::Document::parse(xml).is_ok()
    }
}

fn analizza(testo: &str) -> Letto {
    if !intero(testo) {
        return Letto::Illeggibile;
    }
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
    // di una versione più nuova si salta quello che non si conosce: il file non si riscrive comunque
    let nuova = versione > VERSIONE;
    for (nome, campo) in campi(&mut ricetta.regolazioni) {
        // un campo che manca vale zero (una versione più vecchia o più nuova non lo conosce); uno che c'è ma
        // non è un numero finito rende illeggibile la ricetta
        if let Some(v) = meta.property(NS, nome) {
            match v.value.parse::<f32>() {
                Ok(x) if x.is_finite() => *campo = x,
                _ if nuova => {}
                _ => return Letto::Illeggibile,
            }
        }
    }
    // un testo che c'è ma non si legge rende illeggibile la ricetta, come un numero sbagliato
    if let Some(v) = meta.property(NS, "Ritaglio") {
        match serde_json::from_str(&v.value) {
            Ok(r) => ricetta.ritaglio = Some(r),
            Err(_) if nuova => {}
            Err(_) => return Letto::Illeggibile,
        }
    }
    if let Some(v) = meta.property(NS, "Livelli") {
        match livelli_da_testo(&v.value) {
            Some(l) => ricetta.livelli = l,
            None if nuova => {}
            None => return Letto::Illeggibile,
        }
    }
    Letto::Blocco { versione, ricetta }
}

/// Il nome di una copia di `file`: `<file>.<perche>-<data e ora UTC>`, mai quello di una copia che c'è già.
fn nome_di_copia(file: &Path, perche: &str) -> PathBuf {
    // il nome si allunga com'è, byte per byte: su Linux la cartella può non essere UTF-8
    let mut base = file.as_os_str().to_owned();
    base.push(format!(".{perche}-{}", data_ora(SystemTime::now())));
    let mut copia = PathBuf::from(&base);
    for n in 2.. {
        if !copia.exists() {
            break;
        }
        let mut altro = base.clone();
        altro.push(format!("-{n}"));
        copia = PathBuf::from(altro);
    }
    copia
}

/// Rinomina `file` in una copia con data e ora.
fn metti_da_parte(file: &Path) -> Result<PathBuf, Errore> {
    let copia = nome_di_copia(file, "illeggibile");
    fs::rename(file, &copia).map_err(errore)?;
    Ok(copia)
}

/// Scrive accanto a `file` una copia di `testo`, il suo contenuto: `file` resta dov'è.
fn tieni_copia(file: &Path, testo: &str) -> std::io::Result<PathBuf> {
    let copia = nome_di_copia(file, "precedente");
    let mut f = File::create_new(&copia)?;
    if let Err(e) = f.write_all(testo.as_bytes()).and_then(|()| f.sync_all()) {
        let _ = fs::remove_file(&copia);
        return Err(e);
    }
    Ok(copia)
}

/// L'ultimo passo di `salva_io`, con il temporaneo già sul disco: si mette al sicuro il file trovato (messo da parte
/// se è `rotto`, una copia se la sua ricetta è `cambiata`: il suo testo) e il temporaneo prende il suo posto. Se il
/// rename non riesce resta tutto com'era: nessuna copia in più e il file dov'era.
fn sostituisci(
    temp: &Path,
    file: &Path,
    cambiata: Option<&str>,
    rotto: bool,
) -> std::io::Result<Option<PathBuf>> {
    let copia = if rotto {
        Some(metti_da_parte(file).map_err(std::io::Error::other)?)
    } else {
        cambiata.map(|t| tieni_copia(file, t)).transpose()?
    };
    if let Err(e) = fs::rename(temp, file) {
        if let Some(c) = &copia {
            if rotto {
                if !file.exists() {
                    let _ = fs::rename(c, file);
                }
            } else if fs::read(file).ok() == fs::read(c).ok() {
                // la copia si toglie solo se il file da cui viene è ancora lì, uguale
                let _ = fs::remove_file(c);
            }
        }
        return Err(e);
    }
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
    Ok(match leggi(foto)? {
        Esito::Illeggibile { copia } => Esito::Illeggibile {
            copia: metti_da_parte(&copia)?,
        },
        esito => esito,
    })
}

/// Come `apri`, ma non tocca il disco: un file illeggibile resta al suo posto, ed è quello che dà in `copia`.
pub fn leggi(foto: &Path) -> Result<Esito, Errore> {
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
        Some(Letto::Illeggibile) | None => Esito::Illeggibile { copia: file },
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
    salva_io(foto, ricetta, None).map(drop).map_err(errore)
}

/// Come `salva`, ma l'errore tiene il suo genere (cartella in sola lettura, disco pieno, permessi): chi mostra
/// l'avviso deve poter dire che cosa è successo.
/// `partenza` è la ricetta che si sa nel file (letta aprendo la foto, o l'ultima scritta): se adesso ce n'è un'altra,
/// diversa anche da quella da scrivere, prima se ne tiene una copia, e senza copia non si scrive. Restituisce la
/// copia tenuta (di una ricetta cambiata o di un file illeggibile), se ce n'è una. Se la scrittura non riesce non
/// restano copie e il file resta dov'era.
/// Il rifiuto di riscrivere una versione più nuova è `ErrorKind::Unsupported`, con un errore dentro (quelli del
/// sistema operativo non ne hanno).
pub fn salva_io(
    foto: &Path,
    ricetta: &Ricetta,
    partenza: Option<&Ricetta>,
) -> std::io::Result<Option<PathBuf>> {
    use std::io::Error;
    let file = percorso(foto);
    let esistente = match fs::read(&file) {
        Ok(b) => Some(String::from_utf8(b).ok()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    // nel file vanno solo i livelli di regolazione: si confronta quello che ci può stare
    let salvabile = |r: &Ricetta| {
        let mut r = r.clone();
        r.livelli
            .retain(|l| matches!(l.contenuto, Contenuto::Regolazione(_)));
        r
    };
    // che cosa fare del file trovato, quando quello nuovo è pronto
    let (mut cambiata, mut rotto) = (None, false);
    let mut meta = match esistente {
        None => XmpMeta::new().map_err(Error::other)?,
        Some(testo) => match testo.as_deref().map(analizza) {
            Some(Letto::Blocco { versione, .. }) if versione > VERSIONE => {
                return Err(Error::new(
                    std::io::ErrorKind::Unsupported,
                    format!(
                        "{} è di una versione più nuova di Dodgeburn: non lo riscrivo",
                        file.display()
                    ),
                ));
            }
            Some(Letto::Illeggibile) | None => {
                rotto = true;
                XmpMeta::new().map_err(Error::other)?
            }
            Some(letto) => {
                let testo = testo.as_deref().unwrap_or_default();
                if let (Letto::Blocco { ricetta: c_e, .. }, Some(p)) = (letto, partenza)
                    && c_e != salvabile(p)
                    && c_e != salvabile(ricetta)
                {
                    cambiata = Some(testo.to_owned());
                }
                testo.parse().map_err(Error::other)?
            }
        },
    };
    XmpMeta::register_namespace(NS, "dodgeburn").map_err(Error::other)?;
    let mut r = ricetta.regolazioni;
    let livelli = livelli_in_testo(&ricetta.livelli).map_err(Error::other)?;
    let ritaglio = ricetta
        .ritaglio
        .map(|r| serde_json::to_string(&r).map_err(Error::other))
        .transpose()?;
    let scrivi = |meta: &mut XmpMeta, nome: &str, v: String| {
        meta.set_property(NS, nome, &XmpValue::new(v))
            .map_err(Error::other)
    };
    scrivi(&mut meta, "Versione", VERSIONE.to_string())?;
    for (nome, v) in campi(&mut r) {
        scrivi(&mut meta, nome, v.to_string())?;
    }
    // una proprietà che non serve più si toglie, o resterebbe quella di prima
    for (nome, testo) in [("Ritaglio", ritaglio), ("Livelli", Some(livelli))] {
        match testo.filter(|t| t != "[]") {
            Some(t) => scrivi(&mut meta, nome, t)?,
            None => meta.delete_property(NS, nome).map_err(Error::other)?,
        }
    }
    let testo = meta.to_string();

    pulisci_temporanei(&file);
    let temp = nome_temporaneo(&file);
    let scritto = (|| {
        let mut f = File::create(&temp)?;
        f.write_all(testo.as_bytes())?;
        f.sync_all()?;
        sostituisci(&temp, &file, cambiata.as_deref(), rotto)
    })();
    if scritto.is_err() {
        let _ = fs::remove_file(&temp);
    }
    scritto
}

#[cfg(test)]
mod prove {
    use super::*;
    use crate::immagine::Immagine;
    use crate::livelli::Pixel;
    use crate::maschere::{Forma, Operazione, Parte, Tratto};
    use crate::ritaglio::Rapporto;
    use std::sync::Arc;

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
            ..Ricetta::default()
        }
    }

    fn parte(forma: Forma, operazione: Operazione, inverti: bool) -> Parte {
        Parte {
            forma,
            operazione,
            inverti,
        }
    }

    /// Una maschera con ogni forma, ogni operazione e numeri che in decimale non sono tondi.
    fn maschera_completa() -> Maschera {
        Maschera {
            parti: vec![
                parte(
                    Forma::Pennello(vec![
                        Tratto {
                            punti: vec![(0.1, 0.2), (0.333_333_34, 0.5), (0.9, 0.123_456_79)],
                            raggio: 0.05,
                            morbidezza: 0.7,
                            flusso: 0.35,
                            gomma: false,
                        },
                        Tratto {
                            punti: vec![(0.2, 0.2)],
                            raggio: 0.01,
                            morbidezza: 0.0,
                            flusso: 1.0,
                            gomma: true,
                        },
                    ]),
                    Operazione::Somma,
                    false,
                ),
                parte(
                    Forma::Lineare {
                        inizio: (0.0, 0.1),
                        fine: (0.0, 0.9),
                    },
                    Operazione::Sottrai,
                    true,
                ),
                parte(
                    Forma::Radiale {
                        centro: (0.5, 0.4),
                        raggio: (0.3, 0.2),
                        rotazione: 33.5,
                        morbidezza: 0.25,
                    },
                    Operazione::Somma,
                    false,
                ),
                parte(
                    Forma::Luminanza {
                        da: 0.2,
                        a: 0.8,
                        morbidezza: 0.05,
                    },
                    Operazione::Somma,
                    true,
                ),
                parte(
                    Forma::Colore {
                        centro: [0.12, 0.34, 0.056],
                        tolleranza: 0.07,
                        morbidezza: 0.02,
                    },
                    Operazione::Sottrai,
                    false,
                ),
            ],
            inverti: true,
        }
    }

    fn con_tutto() -> Ricetta {
        let mut r = ricetta();
        r.ritaglio = Some(Ritaglio {
            cx: 1500.5,
            cy: 998.25,
            larghezza: 2400.0,
            altezza: 1600.0,
            angolo: -1.8,
            quarti: 1,
            rapporto: Rapporto::Fisso(1.5),
        });
        let mut l = Livello::nuovo(
            "Occhi \"più chiari\" & <vivi>",
            Contenuto::Regolazione(Regolazioni {
                esposizione: 0.4,
                ..Regolazioni::default()
            }),
        );
        l.opacita = 0.65;
        l.fusione = Fusione::Sovrapponi;
        l.maschera = Some(maschera_completa());
        let mut nascosto = Livello::nuovo("senza maschera", Contenuto::Regolazione(r.regolazioni));
        nascosto.visibile = false;
        nascosto.maschera = Some(Maschera::default());
        r.livelli = vec![l, nascosto];
        r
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
    fn ritaglio_livelli_e_maschere_di_ogni_forma_tornano_identici() {
        let d = cartella("tutto");
        let foto = d.join("IMG.NEF");
        salva(&foto, &con_tutto()).unwrap();
        assert_eq!(apri(&foto).unwrap(), Esito::Letta(con_tutto()));
    }

    #[test]
    fn quello_che_non_serve_piu_si_toglie_dal_file() {
        let d = cartella("toglie");
        let foto = d.join("IMG.NEF");
        salva(&foto, &con_tutto()).unwrap();
        salva(&foto, &ricetta()).unwrap();
        let testo = fs::read_to_string(percorso(&foto)).unwrap();
        assert!(
            !testo.contains("Ritaglio") && !testo.contains("Livelli"),
            "{testo}"
        );
        assert_eq!(apri(&foto).unwrap(), Esito::Letta(ricetta()));
    }

    #[test]
    fn un_livello_di_pixel_non_entra_nel_file_e_gli_altri_si() {
        let d = cartella("pixel");
        let foto = d.join("IMG.NEF");
        let mut r = con_tutto();
        let img = Arc::new(Immagine {
            larghezza: 1,
            altezza: 1,
            rgb: vec![0.5; 3],
            avviso: None,
            vista: Default::default(),
            bianco: None,
        });
        let p = Pixel {
            immagine: img,
            centro: (0.5, 0.5),
            scala: 1.0,
            rotazione: 0.0,
        };
        let sopra = Livello::nuovo("importata", Contenuto::Pixel(p));
        r.livelli.insert(1, sopra);
        salva(&foto, &r).unwrap();
        let Esito::Letta(letta) = apri(&foto).unwrap() else {
            panic!("doveva leggersi")
        };
        assert_eq!(letta.livelli, con_tutto().livelli);
    }

    #[test]
    fn un_ritaglio_o_dei_livelli_che_non_si_leggono_rendono_illeggibile_la_ricetta() {
        for (da, a) in [
            ("\"quarti\":1", "\"quarti\":\"uno\""),
            ("\"visibile\":true", "\"visibile\":3"),
        ] {
            let d = cartella("testo");
            let foto = d.join("IMG.NEF");
            salva(&foto, &con_tutto()).unwrap();
            let t = fs::read_to_string(percorso(&foto)).unwrap();
            let t = t
                .replace(&da.replace('"', "&quot;"), &a.replace('"', "&quot;"))
                .replace(da, a);
            assert!(
                t.contains(a) || t.contains(&a.replace('"', "&quot;")),
                "{t}"
            );
            fs::write(percorso(&foto), t).unwrap();
            assert!(
                matches!(apri(&foto).unwrap(), Esito::Illeggibile { .. }),
                "{da}"
            );
        }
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

    /// Un XMP di darktable ridotto al minimo, con il prefisso `rdf` e con un altro.
    fn di_darktable(rdf: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n \
             <{rdf}:RDF xmlns:{rdf}=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
             <{rdf}:Description {rdf}:about=\"\" xmlns:darktable=\"http://darktable.sf.net/\" darktable:history_end=\"3\">\n   \
             <darktable:history><{rdf}:Seq><{rdf}:li darktable:num=\"0\"/></{rdf}:Seq></darktable:history>\n  \
             </{rdf}:Description>\n </{rdf}:RDF>\n</x:xmpmeta>\n"
        )
    }

    #[test]
    fn nessun_taglio_di_un_file_accanto_passa_per_intero() {
        let d = cartella("tagli");
        let foto = d.join("IMG.NEF");
        salva(&foto, &con_tutto()).unwrap();
        let nostro = fs::read_to_string(percorso(&foto)).unwrap();
        assert!(matches!(analizza(&nostro), Letto::Blocco { .. }));
        for intero in [nostro, di_darktable("rdf"), di_darktable("r")] {
            let tutto = intero.trim_end().len();
            let passati: Vec<_> = (0..tutto)
                .filter(|&n| intero.is_char_boundary(n))
                .filter(|&n| !matches!(analizza(&intero[..n]), Letto::Illeggibile))
                .collect();
            assert!(
                passati.is_empty(),
                "{} tagli letti: {passati:?}",
                passati.len()
            );
        }
    }

    #[test]
    fn un_xmp_intero_di_un_altro_programma_si_legge_con_ogni_contorno() {
        for rdf in ["rdf", "r"] {
            let xmp = di_darktable(rdf);
            let corpo = xmp.split_once('\n').unwrap().1;
            let pacchetto = format!(
                "\u{feff}<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n{corpo}{}<?xpacket end=\"w\"?>",
                " ".repeat(2000)
            );
            for testo in [
                xmp.clone(),
                pacchetto,
                format!("\u{feff}{xmp}"),
                "  \n ".into(),
            ] {
                assert!(matches!(analizza(&testo), Letto::SenzaBlocco), "{testo}");
            }
        }
    }

    #[test]
    fn un_file_di_zero_byte_si_mette_da_parte() {
        let d = cartella("vuoto");
        let foto = d.join("IMG.NEF");
        fs::write(percorso(&foto), b"").unwrap();
        assert!(matches!(apri(&foto).unwrap(), Esito::Illeggibile { .. }));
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
            .replace("<dodgeburn:Versione>2<", "<dodgeburn:Versione>9<")
            .replace("dodgeburn:Versione=\"2\"", "dodgeburn:Versione=\"9\"");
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
    fn una_versione_piu_nuova_con_cose_sconosciute_non_e_illeggibile() {
        for (da, a) in [
            ("Sovrapponi", "Sconosciuta"),
            ("Radiale", "Poligono"),
            ("\"quarti\":1", "\"quarti\":\"uno\""),
        ] {
            let d = cartella("sconosciute");
            let foto = d.join("IMG.NEF");
            salva(&foto, &con_tutto()).unwrap();
            let t = fs::read_to_string(percorso(&foto))
                .unwrap()
                .replace("Versione>2<", "Versione>3<")
                .replace("Versione=\"2\"", "Versione=\"3\"");
            let e = |s: &str| s.replace('"', "&quot;");
            let t = t.replace(&e(da), &e(a)).replace(da, a);
            assert!(t.contains(a) || t.contains(&e(a)), "{t}");
            fs::write(percorso(&foto), &t).unwrap();
            // quello che si legge resta, il resto si salta
            let Esito::PiuNuova(r) = apri(&foto).unwrap() else {
                panic!("{a}: doveva essere di una versione più nuova");
            };
            assert_eq!(r.regolazioni, con_tutto().regolazioni);
            assert_eq!(fs::read_to_string(percorso(&foto)).unwrap(), t, "intatto");
        }
    }

    #[test]
    fn spazi_prima_della_dichiarazione_non_fanno_riscrivere_il_file() {
        let d = cartella("spazi");
        let foto = d.join("IMG.NEF");
        for inizio in ["\n", " ", "\u{feff}\n"] {
            let testo = format!("{inizio}{}", di_darktable("rdf"));
            fs::write(percorso(&foto), &testo).unwrap();
            let Esito::Illeggibile { copia } = apri(&foto).unwrap() else {
                panic!("{inizio:?}: passato per buono");
            };
            assert_eq!(fs::read_to_string(&copia).unwrap(), testo);
            // anche trovato dal salvataggio va prima messo da parte
            fs::write(percorso(&foto), &testo).unwrap();
            salva(&foto, &ricetta()).unwrap();
            assert!(
                fs::read_dir(&d)
                    .unwrap()
                    .flatten()
                    .any(|v| fs::read_to_string(v.path()).is_ok_and(|t| t == testo))
            );
        }
    }

    #[test]
    fn un_file_di_soli_byte_zero_e_illeggibile() {
        for testo in ["\0\0\0\0", "\0 \n\0"] {
            assert!(matches!(analizza(testo), Letto::Illeggibile), "{testo:?}");
        }
    }

    /// Con un nome al limite del file system il file accanto si scrive, la copia no.
    #[cfg(unix)]
    #[test]
    fn se_la_copia_non_riesce_non_si_scrive() {
        let d = cartella("copia");
        let foto = d.join(format!("{}.NEF", "x".repeat(227)));
        salva(&foto, &ricetta()).unwrap();
        let prima = fs::read(percorso(&foto)).unwrap();
        let mut altra = ricetta();
        altra.regolazioni.ombre = -3.0;
        // la partenza non è quella che sta nel file: servirebbe la copia
        assert!(salva_io(&foto, &altra, Some(&Ricetta::default())).is_err());
        assert_eq!(fs::read(percorso(&foto)).unwrap(), prima, "intatto");
        // se invece il file è quello atteso, si scrive senza copie
        assert_eq!(salva_io(&foto, &altra, Some(&ricetta())).unwrap(), None);
        assert_eq!(apri(&foto).unwrap(), Esito::Letta(altra));
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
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

    /// Fa fallire la scrittura del temporaneo accanto a `foto`: una cartella ne occupa il posto.
    fn occupa_temporaneo(foto: &Path) {
        fs::create_dir(nome_temporaneo(&percorso(foto))).unwrap();
    }

    fn quante(d: &Path, parola: &str) -> usize {
        let voci = fs::read_dir(d).unwrap().flatten();
        voci.filter(|v| v.file_name().to_string_lossy().contains(parola))
            .count()
    }

    #[test]
    fn una_scrittura_fallita_non_lascia_copie() {
        let d = cartella("fallita");
        let foto = d.join("IMG.NEF");
        salva(&foto, &ricetta()).unwrap();
        let prima = fs::read(percorso(&foto)).unwrap();
        occupa_temporaneo(&foto);
        let mut altra = ricetta();
        altra.regolazioni.ombre = -3.0;
        for _ in 0..3 {
            assert!(salva_io(&foto, &altra, Some(&Ricetta::default())).is_err());
        }
        assert_eq!(quante(&d, ".precedente-"), 0);
        assert_eq!(fs::read(percorso(&foto)).unwrap(), prima, "intatto");
    }

    #[test]
    fn un_file_rotto_resta_al_suo_posto_se_quello_nuovo_non_si_scrive() {
        let d = cartella("rotto-fallita");
        let foto = d.join("IMG.NEF");
        fs::write(percorso(&foto), "<x:xmpmeta").unwrap();
        occupa_temporaneo(&foto);
        assert!(salva_io(&foto, &ricetta(), None).is_err());
        assert_eq!(fs::read(percorso(&foto)).unwrap(), b"<x:xmpmeta");
        assert_eq!(quante(&d, ".illeggibile-"), 0);
    }

    /// Il rename finale che non riesce (qui: il temporaneo non c'è) non lascia copie e non sposta il file.
    #[test]
    fn se_il_rename_finale_non_riesce_tutto_torna_com_era() {
        let d = cartella("rename");
        let file = d.join("IMG.NEF.xmp");
        fs::write(&file, "trovato").unwrap();
        for (cambiata, rotto) in [(Some("trovato"), false), (None, true)] {
            assert!(sostituisci(&d.join("manca.tmp"), &file, cambiata, rotto).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), "trovato");
            assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "rotto: {rotto}");
        }
    }

    /// Su Linux un nome di cartella può non essere UTF-8: la copia va creata lì, non in un nome ritoccato.
    #[cfg(target_os = "linux")]
    #[test]
    fn la_copia_si_fa_anche_in_una_cartella_con_un_nome_non_utf8() {
        use std::os::unix::ffi::OsStrExt;
        let d = cartella("latin1").join(std::ffi::OsStr::from_bytes(b"citt\xe0"));
        fs::create_dir(&d).unwrap();
        let foto = d.join("IMG.NEF");
        salva(&foto, &ricetta()).unwrap();
        let copia = salva_io(&foto, &Ricetta::default(), Some(&con_tutto()))
            .unwrap()
            .expect("la copia");
        assert_eq!(copia.parent(), Some(d.as_path()));
        assert!(copia.exists());
    }
}
