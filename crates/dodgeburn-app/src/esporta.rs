//! «Esporta…» dalla finestra (schermata 07, SPEC §3.8): il foglio con le scelte, la pillola di attesa e il filo che
//! scrive il file. Il lavoro vero è del motore (`Motore::sviluppa_foto` e `immagine::esporta`): qui si decide quali
//! scelte arrivano, si controlla la destinazione prima di partire e si dice com'è andata.
//! La foto si riapre dal disco a piena misura su un thread, con le regolazioni e il ritaglio di quel momento: la
//! finestra resta viva e si può continuare a lavorare. L'originale non si scrive mai; il file nasce temporaneo e si
//! rinomina a scrittura finita, e fermandola non resta niente (`Ferma`, o chiudendo l'app).

use crate::formato::formatta;
use crate::{Esportatore, Finestra, Parametro, Sessione};
use dodgeburn_motore::immagine::{
    self, Destinazione, Formato, Spazio, Uscita, destinazione, dimensioni_con_lato,
};
use dodgeburn_motore::regolazioni::Regolazioni;
use dodgeburn_motore::ritaglio::Ritaglio;
use dodgeburn_motore::{Errore, Motore};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

/// I lati lunghi del menu, nell'ordine della finestra: «Originale» e poi qualche misura d'uso.
const LATI: [Option<u32>; 6] = [
    None,
    Some(4096),
    Some(3000),
    Some(2048),
    Some(1600),
    Some(1080),
];
/// Le estensioni dei tre formati, nell'ordine dei segmenti.
const ESTENSIONI: [&str; 3] = ["jpg", "tif", "png"];
/// Quanto resta in vista la pillola dopo un'esportazione riuscita.
const NOTA: Duration = Duration::from_secs(6);
/// Il segnale con cui il motore dice che l'esportazione è stata fermata.
const FERMATA: &str = "annullata";

/// L'esportazione in corso su un thread.
pub struct Lavoro {
    annulla: Arc<AtomicBool>,
    esito: Receiver<Result<PathBuf, String>>,
}

/// Tutto quello che serve al thread: una copia delle scelte, così la finestra può cambiare foto e cursori.
struct Compito {
    motore: Arc<Motore>,
    foto: PathBuf,
    regolazioni: Regolazioni,
    ritaglio: Option<Ritaglio>,
    dest: PathBuf,
    formato: Formato,
    spazio: Spazio,
    lato_lungo: Option<u32>,
    metadati: bool,
    sovrascrivi: bool,
    protetti: Vec<PathBuf>,
}

impl Lavoro {
    fn avvia(c: Compito) -> Self {
        let annulla = Arc::new(AtomicBool::new(false));
        let (tx, esito) = channel();
        let ferma = annulla.clone();
        std::thread::spawn(move || {
            let _ = tx.send(esegui(&c, &ferma).map(|()| c.dest.clone()).map_err(|e| e.0));
        });
        Self { annulla, esito }
    }
}

fn esegui(c: &Compito, annulla: &AtomicBool) -> Result<(), Errore> {
    let originale = immagine::apri(&c.foto)?;
    if annulla.load(Ordering::Relaxed) {
        return Err(Errore(FERMATA.into()));
    }
    let foto = c
        .motore
        .sviluppa_foto(originale, &c.regolazioni, c.ritaglio.as_ref(), annulla)?;
    if let Some(cartella) = c.dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(cartella).map_err(|e| Errore(e.to_string()))?;
    }
    let protetti: Vec<&Path> = c.protetti.iter().map(PathBuf::as_path).collect();
    let uscita = Uscita {
        formato: c.formato,
        spazio: c.spazio,
        lato_lungo: c.lato_lungo,
        protetti: &protetti,
        sovrascrivi: c.sovrascrivi,
        metadati: c.metadati.then_some(c.foto.as_path()),
    };
    immagine::esporta(&foto, &c.dest, &uscita, annulla)
}

/// Il nome con l'estensione del formato: una già giusta (anche `jpeg` e `tiff`) resta, altrimenti si aggiunge.
fn con_estensione(nome: &str, formato: i32) -> String {
    let minuscolo = nome.to_lowercase();
    let giuste: &[&str] = match formato {
        0 => &["jpg", "jpeg"],
        1 => &["tif", "tiff"],
        _ => &["png"],
    };
    if giuste.iter().any(|e| minuscolo.ends_with(&format!(".{e}"))) {
        nome.into()
    } else {
        format!("{nome}.{}", ESTENSIONI[formato as usize % 3])
    }
}

/// Il nome senza un'estensione da immagine.
fn senza_estensione(nome: &str) -> &str {
    let minuscolo = nome.to_lowercase();
    for e in ["jpg", "jpeg", "tif", "tiff", "png"] {
        if minuscolo.ends_with(&format!(".{e}")) {
            return &nome[..nome.len() - e.len() - 1];
        }
    }
    nome
}

/// Perché un nome non va bene come nome di file su nessuno dei tre sistemi; `None` se va.
fn rifiuto_del_nome(nome: &str) -> Option<&'static str> {
    if senza_estensione(nome).trim().is_empty() {
        return Some("Scrivi un nome per il file.");
    }
    nome.chars()
        .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
        .then_some("Il nome non può contenere / \\ : * ? \" < > |")
}

/// La cartella di partenza: `Immagini/Esportate` nella cartella dell'utente, o quella della foto se non si trova.
fn cartella_di_serie(foto: &Path) -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| PathBuf::from(h).join("Pictures").join("Esportate"))
        .or_else(|| foto.parent().map(Path::to_path_buf))
        .unwrap_or_default()
}

/// Il percorso come lo dice la finestra: la cartella dell'utente diventa `~`.
fn breve(p: &Path) -> String {
    let casa = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    match casa
        .as_deref()
        .map(Path::new)
        .and_then(|c| p.strip_prefix(c).ok())
    {
        Some(resto) if resto.as_os_str().is_empty() => "~".into(),
        Some(resto) => format!("~{}{}", std::path::MAIN_SEPARATOR, resto.display()),
        None => p.display().to_string(),
    }
}

fn parametro_qualita(v: f32) -> Parametro {
    Parametro {
        etichetta: "Qualità".into(),
        valore: v,
        minimo: 1.0,
        massimo: 100.0,
        passo: 1.0,
        predefinito: 90.0,
        testo: formatta(v, 0, false, "").into(),
        ..Default::default()
    }
}

/// Collega i comandi del foglio e della pillola (`Esportatore`) alla sessione.
pub fn collega(ui: &Finestra, s: &Rc<Sessione>) {
    let g = ui.global::<Esportatore>();
    let voci: Vec<SharedString> = LATI
        .iter()
        .map(|l| match l {
            None => "Originale".into(),
            Some(n) => format!("{} px", formatta(*n as f32, 0, false, "")).into(),
        })
        .collect();
    g.set_voci_lato(ModelRc::new(VecModel::from(voci)));
    g.set_qualita(parametro_qualita(90.0));
    let dentro = s.clone();
    g.on_apri(move || dentro.apri_foglio());
    let dentro = s.clone();
    g.on_chiudi(move || dentro.chiudi_foglio());
    let dentro = s.clone();
    g.on_cambiato(move || dentro.controlla_foglio());
    let dentro = s.clone();
    g.on_qualita_cambiata(move |v| {
        if let Some(ui) = dentro.ui.upgrade() {
            ui.global::<Esportatore>().set_qualita(parametro_qualita(v));
        }
    });
    let dentro = s.clone();
    g.on_scegli_cartella(move || dentro.scegli_cartella_di_arrivo());
    let dentro = s.clone();
    g.on_esporta(move || dentro.esporta_ora());
    let dentro = s.clone();
    g.on_ferma(move || dentro.ferma_esportazione());
    let dentro = s.clone();
    g.on_chiudi_pillola(move || dentro.togli_pillola());
}

impl Sessione {
    /// «Esporta…» si accende con una foto vera e si spegne mentre un'esportazione è in corso.
    pub fn aggiorna_esporta(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let pronto = self.corrente.borrow().percorso.is_some()
            && self.motore.borrow().is_some()
            && self.esportazione.borrow().is_none();
        ui.global::<Esportatore>().set_abilitato(pronto);
    }

    pub fn esporta_in_corso(&self) -> bool {
        self.esportazione.borrow().is_some()
    }

    /// Apre il foglio con il nome della foto e le scelte dell'ultima volta. Il riquadro del ritaglio ancora aperto
    /// diventa il ritaglio della foto, come lasciando lo strumento: si esporta quello che si vede.
    pub fn apri_foglio(self: &Rc<Self>) {
        if self.sotto_il_foglio() || self.esporta_in_corso() {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let Some(foto) = self.corrente.borrow().percorso.clone() else {
            return;
        };
        if self.ritaglio.borrow().aperto() {
            ui.set_strumento(0);
            self.ritaglio_applica();
        }
        let g = ui.global::<Esportatore>();
        let nome = foto.file_name().map(|n| n.to_string_lossy().into_owned());
        g.set_titolo(format!("Esporta {}", nome.unwrap_or_default()).into());
        let cartella = self
            .cartella_esporta
            .borrow()
            .clone()
            .unwrap_or_else(|| cartella_di_serie(&foto));
        *self.cartella_esporta.borrow_mut() = Some(cartella);
        self.formato_visto.set(g.get_formato());
        let stem = foto.file_stem().map(|n| n.to_string_lossy().into_owned());
        g.set_nome(con_estensione(&stem.unwrap_or_default(), g.get_formato()).into());
        self.controlla_foglio();
        ui.set_esporta_aperto(true);
    }

    fn chiudi_foglio(&self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_esporta_aperto(false);
        }
    }

    /// Rifà le righe che dipendono dalle scelte: l'estensione, le misure e il verdetto sulla destinazione.
    fn controlla_foglio(self: &Rc<Self>) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<Esportatore>();
        let formato = g.get_formato();
        if formato != self.formato_visto.replace(formato) {
            let nome = g.get_nome();
            g.set_nome(con_estensione(senza_estensione(&nome), formato).into());
        }
        let cartella = self.cartella_esporta.borrow().clone().unwrap_or_default();
        g.set_cartella(breve(&cartella).into());
        let (originale, ritaglio) = {
            let r = self.ritaglio.borrow();
            (r.originale(), r.applicato)
        };
        let lato = LATI[(g.get_lato().max(0) as usize).min(LATI.len() - 1)];
        let (l, a) = ritaglio.map_or(originale, |r| r.dimensioni());
        let (l, a) = dimensioni_con_lato(l, a, lato);
        g.set_misure(
            format!(
                "{} × {} px",
                formatta(l as f32, 0, false, ""),
                formatta(a as f32, 0, false, "")
            )
            .into(),
        );
        let nome = g.get_nome();
        let (rifiuto, richiamo, sostituisce) = match rifiuto_del_nome(&nome) {
            Some(r) => (r, "", false),
            None => {
                let dest = cartella.join(con_estensione(&nome, formato));
                let protetti = self.raccolta.borrow().foto.clone();
                let protetti: Vec<&Path> = protetti.iter().map(PathBuf::as_path).collect();
                // una cartella che non c'è ancora si crea esportando; se poi non si può, lo dice la pillola
                match destinazione(&dest, &protetti).unwrap_or(Destinazione::Libera) {
                    Destinazione::Originale => (
                        "È un originale: l'esportazione non lo scrive mai.",
                        "",
                        false,
                    ),
                    Destinazione::Esiste => (
                        "",
                        "Nella cartella c'è già un file con questo nome: esportando lo si sostituisce.",
                        true,
                    ),
                    Destinazione::Libera => ("", "", false),
                }
            }
        };
        g.set_rifiuto(rifiuto.into());
        g.set_richiamo(richiamo.into());
        g.set_sostituisce(sostituisce);
        g.set_si_puo(rifiuto.is_empty());
    }

    /// Il dialogo di sistema per scegliere la cartella di arrivo.
    fn scegli_cartella_di_arrivo(self: &Rc<Self>) {
        if self.dialogo.replace(true) {
            return;
        }
        let da = self.cartella_esporta.borrow().clone();
        let dentro = self.clone();
        let avviato = slint::spawn_local(async move {
            let mut d = rfd::AsyncFileDialog::new().set_title("Salva in");
            if let Some(da) = da.filter(|c| c.is_dir()) {
                d = d.set_directory(da);
            }
            let scelta = d.pick_folder().await;
            dentro.dialogo.set(false);
            if let Some(c) = scelta {
                *dentro.cartella_esporta.borrow_mut() = Some(c.path().to_path_buf());
                dentro.controlla_foglio();
            }
        });
        if avviato.is_err() {
            self.dialogo.set(false);
        }
    }

    /// «Esporta» (o «Sostituisci»): chiude il foglio e fa partire il thread.
    fn esporta_ora(self: &Rc<Self>) {
        self.controlla_foglio();
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<Esportatore>();
        let (Some(motore), Some(foto), Some(cartella)) = (
            self.motore.borrow().clone(),
            self.corrente.borrow().percorso.clone(),
            self.cartella_esporta.borrow().clone(),
        ) else {
            return;
        };
        if !g.get_si_puo() || self.esporta_in_corso() {
            return;
        }
        let formato = match g.get_formato() {
            0 => Formato::Jpeg(g.get_qualita().valore.round().clamp(1.0, 100.0) as u8),
            1 => Formato::Tiff {
                sedici_bit: g.get_profondita() == 1,
            },
            _ => Formato::Png {
                sedici_bit: g.get_profondita() == 1,
            },
        };
        let lavoro = Lavoro::avvia(Compito {
            motore,
            foto,
            regolazioni: self.ricetta().regolazioni,
            ritaglio: self.ritaglio.borrow().applicato,
            dest: cartella.join(con_estensione(&g.get_nome(), g.get_formato())),
            formato,
            spazio: if g.get_profilo() == 1 {
                Spazio::DisplayP3
            } else {
                Spazio::Srgb
            },
            lato_lungo: LATI[(g.get_lato().max(0) as usize).min(LATI.len() - 1)],
            metadati: g.get_metadati() == 0,
            sovrascrivi: g.get_sostituisce(),
            protetti: self.raccolta.borrow().foto.clone(),
        });
        *self.esportazione.borrow_mut() = Some(lavoro);
        self.nota_esporta.stop();
        g.set_guasto(false);
        g.set_in_corso(true);
        g.set_pillola("Esportazione in corso…".into());
        ui.set_esporta_aperto(false);
        self.aggiorna_esporta();
        let dentro = Rc::downgrade(self);
        self.attesa_esporta.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(100),
            move || {
                if let Some(s) = dentro.upgrade() {
                    s.esportazione_arrivata();
                }
            },
        );
    }

    /// «Ferma»: il segnale arriva al motore, che smette e non lascia niente; la pillola sparisce a fermata avvenuta.
    fn ferma_esportazione(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        if let Some(l) = &*self.esportazione.borrow() {
            l.annulla.store(true, Ordering::Relaxed);
            ui.global::<Esportatore>()
                .set_pillola("Interruzione in corso…".into());
        }
    }

    /// Chiudendo l'app: ferma l'esportazione e aspetta al più `attesa` che il file temporaneo sparisca.
    pub fn ferma_e_aspetta(&self, attesa: Duration) {
        if let Some(l) = self.esportazione.borrow_mut().take() {
            l.annulla.store(true, Ordering::Relaxed);
            let _ = l.esito.recv_timeout(attesa);
        }
    }

    /// Ogni 100 ms: se il thread ha finito, dice com'è andata.
    pub fn esportazione_arrivata(self: &Rc<Self>) {
        let esito = match self
            .esportazione
            .borrow()
            .as_ref()
            .map(|l| l.esito.try_recv())
        {
            Some(Ok(e)) => e,
            Some(Err(TryRecvError::Empty)) => return,
            Some(Err(TryRecvError::Disconnected)) => Err("il lavoro si è interrotto".into()),
            None => {
                self.attesa_esporta.stop();
                return;
            }
        };
        *self.esportazione.borrow_mut() = None;
        self.attesa_esporta.stop();
        self.aggiorna_esporta();
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<Esportatore>();
        g.set_in_corso(false);
        match esito {
            Ok(dest) => {
                let nome = dest.file_name().map(|n| n.to_string_lossy().into_owned());
                g.set_pillola(format!("Esportata: {}", nome.unwrap_or_default()).into());
                let dentro = Rc::downgrade(self);
                self.nota_esporta
                    .start(slint::TimerMode::SingleShot, NOTA, move || {
                        if let Some(s) = dentro.upgrade() {
                            s.togli_pillola();
                        }
                    });
            }
            Err(e) if e == FERMATA => g.set_pillola("".into()),
            Err(e) => {
                eprintln!("errore: {e}");
                g.set_guasto(true);
                g.set_pillola(format!("Esportazione non riuscita: {e}").into());
            }
        }
    }

    fn togli_pillola(&self) {
        self.nota_esporta.stop();
        if let Some(ui) = self.ui.upgrade() {
            let g = ui.global::<Esportatore>();
            g.set_guasto(false);
            g.set_pillola("".into());
        }
    }
}

#[cfg(test)]
mod prove {
    use super::*;

    #[test]
    fn l_estensione_segue_il_formato_e_non_si_raddoppia() {
        assert_eq!(con_estensione("DSC_4127", 0), "DSC_4127.jpg");
        assert_eq!(con_estensione("DSC_4127.JPG", 0), "DSC_4127.JPG");
        assert_eq!(con_estensione("a.jpeg", 0), "a.jpeg");
        assert_eq!(con_estensione("a.jpg", 1), "a.jpg.tif");
        assert_eq!(con_estensione("a.tiff", 1), "a.tiff");
        assert_eq!(con_estensione("a", 2), "a.png");
        assert_eq!(senza_estensione("a.b.JPG"), "a.b");
        assert_eq!(senza_estensione("a.b"), "a.b");
        assert_eq!(senza_estensione(".png"), "");
    }

    #[test]
    fn un_nome_vuoto_o_con_caratteri_vietati_si_rifiuta() {
        assert!(rifiuto_del_nome("foto.jpg").is_none());
        assert!(rifiuto_del_nome("foto così, 2.jpg").is_none());
        for male in [
            "", "  ", ".jpg", "a/b.jpg", "a\\b.png", "a:b", "a?b", "a\nb", "a|b",
        ] {
            assert!(rifiuto_del_nome(male).is_some(), "{male:?}");
        }
    }
}
