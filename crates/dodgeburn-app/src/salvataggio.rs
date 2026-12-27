//! Le scritture dei file accanto: un filo solo, in ordine, così di una foto vince l'ultima ricetta e alla chiusura
//! si può aspettare che sia tutto sul disco. Qui anche che cosa si ricorda di una foto le cui modifiche non stanno
//! (ancora) nel file, e come si dice il perché.

use dodgeburn_motore::sidecar::{self, Ricetta};
use std::cell::Cell;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// Perché le modifiche di una foto non arrivano nel file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Causa {
    SolaLettura,
    Permessi,
    DiscoPieno,
    Scrittura,
    PiuNuova,
    NonLeggibile,
}

impl Causa {
    fn di(e: &std::io::Error, foto: &Path) -> Self {
        let cartella_protetta = || {
            foto.parent()
                .and_then(|c| c.metadata().ok())
                .is_some_and(|m| m.permissions().readonly())
        };
        match e.kind() {
            ErrorKind::ReadOnlyFilesystem => Self::SolaLettura,
            ErrorKind::PermissionDenied if cartella_protetta() => Self::SolaLettura,
            ErrorKind::PermissionDenied => Self::Permessi,
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::DiscoPieno,
            _ => Self::Scrittura,
        }
    }

    /// Il file accanto non va riscritto: non si riprova, le modifiche restano in memoria.
    pub fn blocca(self) -> bool {
        matches!(self, Self::PiuNuova | Self::NonLeggibile)
    }

    /// Il testo dell'avviso fisso (DESIGN.md §7): che cosa è successo e che cosa si può fare.
    pub fn avviso(self) -> &'static str {
        match self {
            // shortcut: senza «Esporta…» in finestra non si promette l'esportazione; quando c'è, il testo è quello
            // di DESIGN.md §7: «puoi continuare a lavorare ed esportare in un'altra cartella».
            Self::SolaLettura => {
                "Modifiche non salvate. La cartella è in sola lettura: le modifiche restano in memoria fino alla chiusura."
            }
            Self::Permessi => {
                "Modifiche non salvate. Mancano i permessi di scrittura: dopo averli dati, il salvataggio si riprova alla prossima modifica."
            }
            Self::DiscoPieno => {
                "Modifiche non salvate. Il disco è pieno: dopo aver liberato spazio, il salvataggio si riprova alla prossima modifica."
            }
            Self::Scrittura => {
                "Modifiche non salvate. La scrittura del file accanto alla foto non riesce: le modifiche restano in memoria fino alla chiusura."
            }
            Self::PiuNuova => {
                "Il file accanto alla foto è di una versione più nuova di Dodgeburn e non viene riscritto: le modifiche restano in memoria fino alla chiusura."
            }
            Self::NonLeggibile => {
                "Il file accanto alla foto non si può leggere e non viene riscritto: le modifiche restano in memoria fino alla chiusura."
            }
        }
    }

    fn perche(self) -> &'static str {
        match self {
            Self::SolaLettura => "la cartella è in sola lettura",
            Self::Permessi => "mancano i permessi di scrittura",
            Self::DiscoPieno => "il disco è pieno",
            Self::Scrittura => "la scrittura non riesce",
            Self::PiuNuova => "il file accanto è di una versione più nuova di Dodgeburn",
            Self::NonLeggibile => "il file accanto non si può leggere",
        }
    }
}

/// Una foto con modifiche che non stanno nel file: in memoria vale la sua cronologia.
#[derive(Default)]
pub struct Sospesa {
    /// il timer dei due secondi sta correndo
    pub in_attesa: bool,
    /// numero della scrittura in fila
    pub in_volo: Option<u64>,
    /// l'ultimo motivo per cui non si è scritta; resta mentre si riprova, finché una scrittura riesce
    pub causa: Option<Causa>,
}

impl Sospesa {
    pub fn si_sta_salvando(&self) -> bool {
        self.in_attesa || self.in_volo.is_some()
    }
}

/// Il testo della conferma di chiusura, per le foto rimaste fuori dal disco.
pub fn testo_conferma<'a>(sospese: impl Iterator<Item = &'a Sospesa>) -> String {
    let sospese: Vec<_> = sospese.collect();
    let quante = match sospese.len() {
        1 => "una foto".to_string(),
        n => format!("{n} foto"),
    };
    if sospese.iter().any(|s| s.in_volo.is_some()) {
        return format!(
            "Il salvataggio di {quante} non è ancora finito. Chiudendo le modifiche possono andare perse."
        );
    }
    let causa = sospese.first().and_then(|s| s.causa);
    let perche = match causa {
        Some(c) if sospese.iter().all(|s| s.causa == causa) => format!(" perché {}", c.perche()),
        _ => String::new(),
    };
    format!("Le modifiche di {quante} non si possono salvare{perche}. Chiudendo andranno perse.")
}

/// Com'è andata la scrittura numero `.0` della foto `.1`: `None` è riuscita.
pub type Scritta = (u64, PathBuf, Option<Causa>);

pub struct Fila {
    invia: Sender<(u64, PathBuf, Ricetta)>,
    esiti: Receiver<Scritta>,
    ultimo: Cell<u64>,
}

impl Fila {
    pub fn avvia() -> Self {
        let (invia, lavori) = channel::<(u64, PathBuf, Ricetta)>();
        let (fatto, esiti) = channel();
        std::thread::spawn(move || {
            for (n, foto, ricetta) in lavori {
                let causa = sidecar::salva_io(&foto, &ricetta).err().map(|e| {
                    eprintln!("errore: ricetta non salvata: {e}");
                    Causa::di(&e, &foto)
                });
                if fatto.send((n, foto, causa)).is_err() {
                    return;
                }
            }
        });
        Self {
            invia,
            esiti,
            ultimo: Cell::new(0),
        }
    }

    /// Mette una scrittura in fila e ne dà il numero. Se il filo si è fermato l'esito non arriva mai, e la foto
    /// resta fra quelle non scritte.
    pub fn manda(&self, foto: PathBuf, ricetta: Ricetta) -> u64 {
        let n = self.ultimo.get() + 1;
        self.ultimo.set(n);
        let _ = self.invia.send((n, foto, ricetta));
        n
    }

    /// Il prossimo esito, aspettandolo al più `attesa`.
    pub fn esito(&self, attesa: Duration) -> Option<Scritta> {
        self.esiti.recv_timeout(attesa).ok()
    }
}

#[cfg(test)]
mod prove {
    use super::*;

    #[test]
    fn il_motivo_e_quello_dell_errore() {
        let d = std::env::temp_dir().join(format!("dodgeburn-causa-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let foto = d.join("a.jpg");
        let di = |k: ErrorKind| Causa::di(&k.into(), &foto);
        assert_eq!(di(ErrorKind::ReadOnlyFilesystem), Causa::SolaLettura);
        assert_eq!(di(ErrorKind::PermissionDenied), Causa::Permessi);
        assert_eq!(di(ErrorKind::StorageFull), Causa::DiscoPieno);
        assert_eq!(di(ErrorKind::Other), Causa::Scrittura);
        let mut p = std::fs::metadata(&d).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(&d, p.clone()).unwrap();
        assert_eq!(di(ErrorKind::PermissionDenied), Causa::SolaLettura);
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        std::fs::set_permissions(&d, p).unwrap();
    }

    #[test]
    fn la_conferma_conta_le_foto_e_dice_il_motivo() {
        let con = |causa| Sospesa {
            causa: Some(causa),
            ..Sospesa::default()
        };
        let due = [con(Causa::SolaLettura), con(Causa::SolaLettura)];
        assert_eq!(
            testo_conferma(due.iter()),
            "Le modifiche di 2 foto non si possono salvare perché la cartella è in sola lettura. Chiudendo andranno perse."
        );
        let miste = [con(Causa::SolaLettura), con(Causa::PiuNuova)];
        assert_eq!(
            testo_conferma(miste.iter()),
            "Le modifiche di 2 foto non si possono salvare. Chiudendo andranno perse."
        );
    }
}
