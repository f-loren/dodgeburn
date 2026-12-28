//! Finestra di Dodgeburn. Schermata 01 (Regola).
//! Solo per le catture: `--avviso testo` e `--conferma testo` mostrano l'avviso fisso e la conferma di chiusura.
//! `dodgeburn-app [cartella|foto] [--imposta Nome=valore,...] [--cattura file.png] [--dimensione LxA] [--cassetto]`: con una cartella (o una
//! foto, che apre la sua cartella) la striscia mostra le foto e si può passare dall'una all'altra (un clic, o PagSu e
//! PagGiù); i cursori
//! partono dalla ricetta nel file XMP accanto (o dai valori di partenza), la foto si sviluppa sulla GPU a ogni
//! modifica e la ricetta si salva nell'XMP due secondi dopo. Senza argomenti la schermata resta quella
//! d'esempio. Dal dialogo di sistema (pulsante nel pannello Livelli, Cmd/Ctrl+O) si apre un'altra cartella.
//! Solo per le catture: `--esporta foglio|pillola|guasto` mostra il foglio di esportazione o la pillola.
//! `--cattura` salva la finestra quando la foto è arrivata ed esce (prove automatiche).
//! Lasciare una foto (altra foto, altra cartella, chiusura, Esci) applica il ritaglio aperto e scrive subito; ciò
//! che non si riesce a scrivere resta in memoria, e prima di chiudere si chiede.

mod cartella;
mod dati;
mod esporta;
mod formato;
mod istogramma;
#[cfg(target_os = "macos")]
mod mac;
mod ritaglia;
mod salvataggio;
mod sviluppo;

use cartella::Elenco;
use dodgeburn_motore::Motore;
use dodgeburn_motore::cronologia::Cronologia;
use dodgeburn_motore::exif::{self, Scatto};
use dodgeburn_motore::immagine;
use dodgeburn_motore::livelli::Livello as LivelloMotore;
use dodgeburn_motore::regolazioni::Regolazioni;
use dodgeburn_motore::sidecar::{self, Esito, Ricetta};
use salvataggio::{CAMBIATO, Causa, Fila, ILLEGGIBILE, ILLEGGIBILE_IN_MEMORIA, Scritta, da_dire};
use slint::{ComponentHandle, Model, VecModel};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use sviluppo::{Lavoratore, Sviluppo};

slint::include_modules!();

type Modelli = Rc<[Rc<VecModel<Parametro>>; 3]>;

/// Quanto aspettare dopo l'ultima modifica prima di scrivere la ricetta (SPEC §3.7).
const ATTESA_SALVATAGGIO: Duration = Duration::from_secs(2);
/// Quanto la chiusura aspetta le scritture in fila prima di chiedere (un disco lento non blocca la finestra).
const ATTESA_CHIUSURA: Duration = Duration::from_secs(5);

/// Il risultato di aprire una foto.
type Aperta = Result<Apertura, String>;

/// Una foto aperta: lo sviluppo, dove sta e da quale ricetta si parte.
struct Apertura {
    sviluppo: Sviluppo,
    percorso: PathBuf,
    /// da cui si parte: regolazioni, ritaglio e livelli letti accanto alla foto
    iniziale: Ricetta,
    /// ISO, focale, diaframma e tempo letti dagli EXIF
    scatto: Scatto,
    /// false se il file accanto non va riscritto (`blocco`) e per le catture
    salva: bool,
    /// perché il file accanto non si riscrive: di una versione più nuova, o illeggibile
    blocco: Option<Causa>,
}

/// Apre la foto e la ricetta accanto: letta, messa da parte se illeggibile (e lo si ricorda per dirlo), in sola
/// lettura se di una versione più nuova. Con `puo_salvare` falso (le catture) si legge e basta.
fn apri_foto(percorso: PathBuf, motore: Arc<Motore>, puo_salvare: bool) -> Aperta {
    let sviluppo =
        Sviluppo::apri(&percorso, motore).map_err(|e| format!("{}: {e}", percorso.display()))?;
    let letto = if puo_salvare {
        sidecar::apri(&percorso)
    } else {
        sidecar::leggi(&percorso)
    };
    let (iniziale, blocco) = match letto {
        Ok(Esito::Nuovo) => (Ricetta::default(), None),
        Ok(Esito::Letta(r)) => (r, None),
        Ok(Esito::PiuNuova(r)) => (r, Some(Causa::PiuNuova)),
        Ok(Esito::Illeggibile { copia }) => {
            if puo_salvare {
                eprintln!(
                    "avviso: file accanto illeggibile, conservato in {}",
                    copia.display()
                );
                da_dire().insert(percorso.clone(), ILLEGGIBILE);
            }
            (Ricetta::default(), None)
        }
        Err(e) => {
            eprintln!("errore: {e}");
            (Ricetta::default(), Some(Causa::NonLeggibile))
        }
    };
    let blocco = blocco.filter(|_| puo_salvare);
    Ok(Apertura {
        sviluppo,
        scatto: exif::leggi(&percorso).unwrap_or_default(),
        percorso,
        iniziale,
        salva: blocco.is_none() && puo_salvare,
        blocco,
    })
}

/// Le foto della cartella aperta e il filo che ne fa le miniature.
struct Raccolta {
    foto: Vec<PathBuf>,
    /// Quante caselle della striscia hanno già avuto la loro miniatura (o hanno rinunciato).
    fatte: Arc<AtomicUsize>,
    /// Acceso quando la cartella viene sostituita: il filo smette e non tocca più la striscia.
    ferma: Arc<AtomicBool>,
}

/// Una cartella nuova, pronta a sostituire quella aperta: l'elenco, la prima foto e il motore.
type Nuova = (Elenco, Apertura, Arc<Motore>);

/// La foto che si sta modificando.
struct Corrente {
    lavoratore: Option<Rc<Lavoratore>>,
    percorso: Option<PathBuf>,
    salva: bool,
    blocco: Option<Causa>,
    /// indice nella striscia
    indice: usize,
    /// i kelvin al centro del cursore Temperatura per la foto corrente
    centro: f32,
}

/// La finestra e quello che c'è dietro: cursori, foto corrente, cartella.
struct Sessione {
    ui: slint::Weak<Finestra>,
    modelli: Modelli,
    formati: Vec<Vec<dati::Formato>>,
    corrente: RefCell<Corrente>,
    salvataggio: slint::Timer,
    /// la foto che si sta decodificando su un thread: indice nella striscia e canale del risultato
    in_arrivo: RefCell<Option<(usize, Receiver<Aperta>)>>,
    attesa: slint::Timer,
    /// l'ultima foto chiesta con un clic, se non è ancora arrivata
    voluta: Cell<Option<usize>>,
    /// l'ultima chiesta che non si è aperta: PagSu e PagGiù vanno oltre
    fallita: Cell<Option<usize>>,
    /// manca finché non si apre una cartella
    motore: RefCell<Option<Arc<Motore>>>,
    puo_salvare: bool,
    raccolta: RefCell<Raccolta>,
    /// la cartella che si sta aprendo su un thread
    cartella_in_arrivo: RefCell<Option<Receiver<Result<Nuova, String>>>>,
    attesa_cartella: slint::Timer,
    /// il dialogo di sistema è aperto: Cmd/Ctrl+O di nuovo non ne apre un secondo
    dialogo: Cell<bool>,
    /// il ritaglio della foto corrente (lo strumento Ritaglia)
    ritaglio: RefCell<ritaglia::Stato>,
    /// i livelli della foto corrente, dal basso in alto: si leggono e si riscrivono accanto alla foto, ma finché
    /// l'interfaccia dei livelli non c'è nessuno li cambia, e la foto in finestra non li mostra
    livelli: RefCell<Vec<LivelloMotore>>,
    /// l'annulla di ogni foto aperta in questa sessione: tornando su una foto si ritrova la sua cronologia
    cronologie: RefCell<HashMap<PathBuf, Cronologia<Ricetta>>>,
    /// il filo che scrive i file accanto
    fila: Fila,
    /// le foto con modifiche che non stanno (ancora) nel file: per loro vale la cronologia, non il disco
    sospese: RefCell<HashMap<PathBuf, salvataggio::Sospesa>>,
    /// raccoglie gli esiti mentre la fila scrive
    scritture: slint::Timer,
    /// l'avviso su quello che è successo al file accanto della foto corrente
    avviso_file: Cell<&'static str>,
    /// per ogni foto aperta, la ricetta (come la leggono i cursori) che sta nel suo file
    nel_file: RefCell<HashMap<PathBuf, Ricetta>>,
    /// «Foto non apribile» o «Cartella non apribile», finché non si fa altro
    non_aperta: Cell<&'static str>,
    attesa_chiusura: Cell<Duration>,
    /// si è scelto «Chiudi senza salvare»
    abbandona: Cell<bool>,
    /// l'esportazione che si sta scrivendo su un thread, e il timer che ne aspetta la fine
    esportazione: RefCell<Option<esporta::Lavoro>>,
    attesa_esporta: slint::Timer,
    /// la pillola dopo un'esportazione riuscita si toglie da sola
    nota_esporta: slint::Timer,
    /// l'ultima cartella di arrivo, finché l'app è aperta
    cartella_esporta: RefCell<Option<PathBuf>>,
    /// il formato del foglio di esportazione l'ultima volta che si è guardato: cambiando, cambia l'estensione
    formato_visto: Cell<i32>,
}

impl Sessione {
    /// Riempie la finestra: i dati d'esempio, oppure la cartella e la prima foto. I cursori partono dalla ricetta.
    fn nuova(
        ui: &Finestra,
        aperta: Option<Apertura>,
        elenco: Option<Elenco>,
        motore: Option<Arc<Motore>>,
        puo_salvare: bool,
    ) -> Rc<Self> {
        ui.set_foto(dati::foto());
        ui.set_livelli(Rc::new(VecModel::from(dati::livelli())).into());
        ui.set_opacita(dati::opacita());
        // I formati dei cursori restano qui; il modello della finestra tiene solo i valori.
        let [b0, b1, b2] = dati::blocchi();
        let formati = [&b0, &b1, &b2]
            .iter()
            .map(|b| b.iter().map(|(_, f)| *f).collect())
            .collect();
        let modelli: Modelli = Rc::new([b0, b1, b2].map(|b| {
            Rc::new(VecModel::from(
                b.into_iter().map(|(p, _)| p).collect::<Vec<_>>(),
            ))
        }));
        ui.set_bianco(modelli[0].clone().into());
        ui.set_luce(modelli[1].clone().into());
        ui.set_colore(modelli[2].clone().into());

        let indice = elenco.as_ref().map_or(0, |e| e.corrente);
        let raccolta = match &elenco {
            Some(e) => mostra_cartella(ui, e),
            None => {
                ui.set_striscia(Rc::new(VecModel::from(dati::striscia())).into());
                Raccolta {
                    foto: Vec::new(),
                    fatte: Arc::new(AtomicUsize::new(0)),
                    ferma: Arc::new(AtomicBool::new(false)),
                }
            }
        };
        let s = Rc::new(Self {
            ui: ui.as_weak(),
            modelli,
            formati,
            corrente: RefCell::new(Corrente {
                lavoratore: None,
                percorso: None,
                salva: false,
                blocco: None,
                indice,
                centro: dodgeburn_motore::bianco::CENTRO_DI_SERIE,
            }),
            salvataggio: slint::Timer::default(),
            in_arrivo: RefCell::new(None),
            attesa: slint::Timer::default(),
            voluta: Cell::new(None),
            fallita: Cell::new(None),
            motore: RefCell::new(motore),
            puo_salvare,
            raccolta: RefCell::new(raccolta),
            cartella_in_arrivo: RefCell::new(None),
            attesa_cartella: slint::Timer::default(),
            dialogo: Cell::new(false),
            ritaglio: Default::default(),
            livelli: Default::default(),
            cronologie: Default::default(),
            fila: Fila::avvia(),
            sospese: Default::default(),
            scritture: slint::Timer::default(),
            avviso_file: Default::default(),
            nel_file: Default::default(),
            non_aperta: Default::default(),
            attesa_chiusura: Cell::new(ATTESA_CHIUSURA),
            abbandona: Cell::new(false),
            esportazione: Default::default(),
            attesa_esporta: slint::Timer::default(),
            nota_esporta: slint::Timer::default(),
            cartella_esporta: Default::default(),
            formato_visto: Cell::new(0),
        });
        ritaglia::collega(ui, &s);
        esporta::collega(ui, &s);
        // senza foto vera lo strumento lavora sull'immagine d'esempio
        let dimensioni = ui.get_foto().size();
        s.ritaglio_nuova_foto(
            (dimensioni.width, dimensioni.height),
            (dimensioni.width, dimensioni.height),
            None,
        );
        let dentro = s.clone();
        ui.on_modifica(move |blocco, i, v| dentro.modifica(blocco as usize, i as usize, v));
        let dentro = s.clone();
        ui.on_apri_foto(move |i| dentro.apri_indice(i as usize));
        let dentro = s.clone();
        ui.on_sfoglia(move |passo| dentro.sfoglia(passo));
        let dentro = s.clone();
        ui.on_scegli_cartella(move || dentro.scegli_cartella());
        let dentro = s.clone();
        ui.on_annulla(move || dentro.annulla());
        let dentro = s.clone();
        ui.on_ripeti(move || dentro.ripeti());
        let dentro = s.clone();
        ui.window().on_close_requested(move || {
            if dentro.puo_chiudere() {
                slint::CloseRequestResponse::HideWindow
            } else {
                slint::CloseRequestResponse::KeepWindowShown
            }
        });
        let dentro = s.clone();
        ui.on_chiudi_senza_salvare(move || {
            dentro.abbandona.set(true);
            dentro.chiudi_finestra();
        });
        if let Some(a) = aperta {
            s.installa(a);
        }
        s
    }

    fn chiudi_finestra(&self) {
        if let Some(ui) = self.ui.upgrade() {
            let _ = ui.hide();
        }
        // dopo un Esci fermato la finestra può essere già nascosta: il ciclo si chiude comunque
        let _ = slint::quit_event_loop();
    }

    /// Con la conferma aperta la foto non cambia: il foglio ferma clic e tasti, non le azioni di accessibilità, un
    /// trascinamento già cominciato né un'apertura già partita.
    fn sotto_il_foglio(&self) -> bool {
        self.ui
            .upgrade()
            .is_some_and(|ui| !ui.get_conferma().is_empty() || ui.get_esporta_aperto())
    }

    /// Mette la foto aperta al posto della precedente: cursori dalla sua ricetta, nuovo sviluppo.
    fn installa(self: &Rc<Self>, mut a: Apertura) {
        self.non_aperta.set("");
        self.fallita.set(None);
        let mut avviso = da_dire().remove(&a.percorso).unwrap_or_default();
        // una foto con modifiche non ancora nel file riparte da quelle in memoria, non dal disco
        let mut sospesa = self.sospese.borrow().contains_key(&a.percorso);
        let ricordata = self
            .cronologie
            .borrow()
            .get(&a.percorso)
            .map(|c| c.corrente().clone());
        // il file accanto è sparito mentre si era altrove
        let mut azzerata = false;
        if let Some(memoria) = ricordata {
            if !sospesa {
                // la lettura su un altro thread può essere di prima dell'ultima scrittura: si rilegge
                match sidecar::leggi(&a.percorso) {
                    Ok(Esito::Letta(r)) => a.iniziale = r,
                    esito
                        if avviso == ILLEGGIBILE
                            || matches!(esito, Ok(Esito::Illeggibile { .. }))
                            || (matches!(esito, Ok(Esito::Nuovo))
                                && memoria != Ricetta::default()
                                && sidecar::percorso(&a.percorso).exists()) =>
                    {
                        // il file si è rotto, o ha perso il nostro blocco: si riscrive da quello che c'è in memoria
                        self.nel_file.borrow_mut().remove(&a.percorso);
                        self.sospese
                            .borrow_mut()
                            .entry(a.percorso.clone())
                            .or_default();
                        sospesa = true;
                    }
                    // sparito: può essere un azzeramento voluto, vale il disco
                    Ok(Esito::Nuovo) if !sidecar::percorso(&a.percorso).exists() => {
                        a.iniziale = Ricetta::default();
                        azzerata = true;
                    }
                    // non si legge: resta la memoria, e non si scrive
                    Err(e) => {
                        eprintln!("errore: {e}");
                        a.iniziale = memoria.clone();
                        (a.salva, a.blocco) = (false, Some(Causa::NonLeggibile));
                    }
                    _ => {}
                }
            }
            if sospesa {
                a.iniziale = memoria;
                if avviso == ILLEGGIBILE {
                    avviso = ILLEGGIBILE_IN_MEMORIA;
                }
            }
        }
        let letta = a.iniziale.clone();
        let centro = a.sviluppo.centro();
        self.metti_cursori(centro, &a.iniziale.regolazioni, true);
        let Some(ui) = self.ui.upgrade() else { return };
        let nome: slint::SharedString = a
            .percorso
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into();
        ui.set_nome_file(nome.clone());
        // un trascinamento cominciato sulla foto di prima non vale su questa
        let presa = ui.global::<FotoInFinestra>();
        presa.set_numero(presa.get_numero().wrapping_add(1));
        // Di una foto vera c'è solo la base: i livelli d'esempio restano alla schermata senza foto, quelli letti
        // accanto non si mostrano ancora. La miniatura è quella della striscia (`miniatura_arrivata`).
        let miniatura = ui.get_striscia().row_data(self.corrente.borrow().indice);
        let base = Livello {
            nome: "Sviluppo".into(),
            sotto: nome,
            tipo: 2,
            selezionato: true,
            miniatura: miniatura.map(|f| f.miniatura).unwrap_or_default(),
            ..Default::default()
        };
        ui.set_livelli(Rc::new(VecModel::from(vec![base])).into());
        ui.set_zoom(Default::default()); // non c'è ancora uno zoom: un numero sarebbe falso
        self.avviso_file.set(avviso);
        let s = &a.scatto;
        ui.set_iso(s.etichetta_iso().unwrap_or_default().into());
        ui.set_focale(s.etichetta_focale().unwrap_or_default().into());
        ui.set_diaframma(s.etichetta_diaframma().unwrap_or_default().into());
        ui.set_tempo(s.etichetta_tempo().unwrap_or_default().into());
        let (originale, anteprima) = a.sviluppo.dimensioni();
        // un ritaglio che non sta nella foto (cambiata dopo, o file di un'altra) si lascia
        let ritaglio = a
            .iniziale
            .ritaglio
            .filter(|r| r.valido(originale.0, originale.1));
        self.ritaglio_nuova_foto(originale, anteprima, ritaglio);
        *self.livelli.borrow_mut() = a.iniziale.livelli;
        let lavoratore = Rc::new(avvia_lavoratore(a.sviluppo, ui.as_weak()));
        {
            let mut c = self.corrente.borrow_mut();
            c.lavoratore = Some(lavoratore);
            c.percorso = Some(a.percorso.clone());
            // modifiche fatte senza aver potuto leggere il file (o su uno più nuovo) non lo riscrivono mai più,
            // nemmeno se adesso si legge: butterebbero quello che c'era
            let mai = self
                .sospese
                .borrow()
                .get(&a.percorso)
                .and_then(|s| s.causa)
                .filter(|causa| causa.blocca());
            c.salva = a.salva && mai.is_none();
            c.blocco = mai.or(a.blocco);
            c.centro = centro;
        }
        // lo stato di partenza si legge dai cursori (i kelvin vanno e vengono): una cronologia di prima vale
        // solo se finisce dov'è la foto adesso
        if !sospesa {
            let partenza = self.ricetta();
            let mut cronologie = self.cronologie.borrow_mut();
            let resta = cronologie.get_mut(&a.percorso).is_some_and(|c| {
                // l'azzeramento è un passo in più: Annulla riporta i valori di prima
                if azzerata {
                    c.registra(partenza.clone(), None, Instant::now());
                }
                *c.corrente() == partenza
            });
            if !resta {
                cronologie.insert(a.percorso.clone(), Cronologia::nuova(partenza.clone()));
            }
            self.nel_file
                .borrow_mut()
                .insert(a.percorso.clone(), partenza);
            self.fila.letta(a.percorso.clone(), letta);
        }
        self.segna_selezionata();
        self.mostra();
        if sospesa && self.corrente.borrow().salva {
            self.spedisci(&a.percorso); // si riprova
        }
        self.aggiorna_stato();
        self.aggiorna_esporta();
    }

    /// Porta i cursori ai valori di `r`; con `centro_nuovo` la Temperatura cambia anche il suo centro (foto nuova).
    fn metti_cursori(&self, centro: f32, r: &Regolazioni, centro_nuovo: bool) {
        for (blocco, m) in self.modelli.iter().enumerate() {
            for i in 0..m.row_count() {
                let mut p = m.row_data(i).unwrap();
                p.valore =
                    sviluppo::valore_cursore(centro, r, &p.etichetta).clamp(p.minimo, p.massimo);
                if centro_nuovo && p.etichetta == "Temperatura" {
                    p.predefinito = centro;
                }
                p.testo = p.testo(&self.formati[blocco][i]);
                m.set_row_data(i, p);
            }
        }
    }

    /// Sulla striscia è evidenziata la foto corrente.
    fn segna_selezionata(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let m = ui.get_striscia();
        let corrente = self.corrente.borrow().indice;
        for i in 0..m.row_count() {
            let mut f = m.row_data(i).unwrap();
            if f.selezionata != (i == corrente) {
                f.selezionata = i == corrente;
                m.set_row_data(i, f);
            }
        }
        ui.set_foto_scelta(corrente as i32);
    }

    fn mostra(&self) {
        let c = self.corrente.borrow();
        if let Some(l) = &c.lavoratore {
            let ritaglio = self.ritaglio.borrow().da_mostrare();
            l.chiedi(sviluppo::regolazioni(c.centro, &*self.modelli), ritaglio);
        }
    }

    fn fermo(&self) -> bool {
        let r = self.raccolta.borrow();
        self.in_arrivo.borrow().is_none()
            && self.cartella_in_arrivo.borrow().is_none()
            && r.fatte.load(Ordering::Relaxed) >= r.foto.len()
            && self
                .corrente
                .borrow()
                .lavoratore
                .as_ref()
                .is_none_or(|l| l.fermo())
    }

    fn modifica(self: &Rc<Self>, blocco: usize, i: usize, v: f32) {
        if self.sotto_il_foglio() {
            return;
        }
        let mut p = self.modelli[blocco].row_data(i).unwrap();
        p.valore = v.clamp(p.minimo, p.massimo);
        p.testo = p.testo(&self.formati[blocco][i]);
        let gesto = p.etichetta.clone();
        self.modelli[blocco].set_row_data(i, p);
        self.mostra();
        self.registra(Some(&gesto));
    }

    /// Dopo una modifica: la mette nella cronologia (se è davvero un cambiamento) e fa partire il salvataggio.
    /// `gesto` unisce i movimenti ravvicinati dello stesso cursore in un passo solo.
    fn registra(self: &Rc<Self>, gesto: Option<&str>) {
        let nuova = self.ricetta();
        let percorso = self.corrente.borrow().percorso.clone();
        let cambiata = percorso.is_some_and(|p| {
            self.cronologie
                .borrow_mut()
                .get_mut(&p)
                .is_some_and(|c| c.registra(nuova, gesto, std::time::Instant::now()))
        });
        if cambiata {
            self.programma_salvataggio();
        }
    }

    /// Riparte a ogni modifica: si salva due secondi dopo l'ultima, in secondo piano. Se il file accanto non va
    /// riscritto la modifica resta in memoria.
    fn programma_salvataggio(self: &Rc<Self>) {
        let (salva, blocco, percorso) = {
            let c = self.corrente.borrow();
            (c.salva, c.blocco, c.percorso.clone())
        };
        let Some(percorso) = percorso.filter(|_| self.puo_salvare) else {
            return;
        };
        {
            let mut sospese = self.sospese.borrow_mut();
            let s = sospese.entry(percorso.clone()).or_default();
            if salva {
                s.in_attesa = true;
            } else {
                // una scrittura fallita prima resta da riprovare: la memoria parte dal file vero
                s.causa = s.causa.or(blocco);
            }
        }
        self.non_aperta.set("");
        if !self.togli_se_nel_file(&percorso) && salva {
            let dentro = self.clone();
            self.salvataggio.start(
                slint::TimerMode::SingleShot,
                ATTESA_SALVATAGGIO,
                move || dentro.spedisci(&percorso),
            );
        }
        self.aggiorna_stato();
    }

    /// Se la ricetta di `percorso` è tornata quella che sta nel file e niente è in fila, non c'è più niente in sospeso.
    fn togli_se_nel_file(&self, percorso: &Path) -> bool {
        let uguale = self.cronologie.borrow().get(percorso).map(|c| c.corrente())
            == self.nel_file.borrow().get(percorso);
        let mut sospese = self.sospese.borrow_mut();
        if !uguale || sospese.get(percorso).is_none_or(|s| s.in_volo.is_some()) {
            return false;
        }
        sospese.remove(percorso);
        // il timer è sempre quello della foto in finestra
        if self.corrente.borrow().percorso.as_deref() == Some(percorso) {
            self.salvataggio.stop();
        }
        true
    }

    /// Mette in fila la ricetta di adesso di `percorso`: quella della sua cronologia, anche se non è più in finestra.
    fn spedisci(self: &Rc<Self>, percorso: &Path) {
        let Some(ricetta) = self
            .cronologie
            .borrow()
            .get(percorso)
            .map(|c| c.corrente().clone())
        else {
            return;
        };
        let n = self.fila.manda(percorso.to_path_buf(), ricetta);
        {
            let mut sospese = self.sospese.borrow_mut();
            let s = sospese.entry(percorso.to_path_buf()).or_default();
            (s.in_attesa, s.in_volo) = (false, Some(n));
        }
        self.aggiorna_stato();
        if !self.scritture.running() {
            let dentro = self.clone();
            self.scritture.start(
                slint::TimerMode::Repeated,
                Duration::from_millis(20),
                move || dentro.scritture_arrivate(),
            );
        }
    }

    fn scritture_arrivate(&self) {
        while let Some(esito) = self.fila.esito(Duration::ZERO) {
            self.segna_scritta(esito);
        }
        self.aggiorna_conferma();
        if self.sospese.borrow().values().all(|s| s.in_volo.is_none()) {
            self.scritture.stop();
        }
    }

    /// La conferma aperta dice le cose come stanno adesso; se intanto tutto è stato scritto, la finestra si chiude
    /// com'era stato chiesto.
    fn aggiorna_conferma(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        if ui.get_conferma().is_empty() {
            return;
        }
        let sospese = self.sospese.borrow();
        if sospese.is_empty() {
            ui.set_conferma(Default::default());
            self.chiudi_finestra();
        } else {
            ui.set_conferma(salvataggio::testo_conferma(sospese.values()).into());
        }
    }

    /// L'esito di una scrittura: il segno sulla striscia (se la foto è nella cartella aperta) e lo stato.
    fn segna_scritta(&self, scritta: Scritta) {
        let Scritta {
            n,
            foto,
            ricetta,
            esito,
            persa,
        } = scritta;
        // quello che si credeva salvato non lo è più: la foto resta in sospeso anche annullando
        if persa {
            self.nel_file.borrow_mut().remove(&foto);
        }
        if let Ok(copia) = &esito {
            self.nel_file.borrow_mut().insert(foto.clone(), ricetta);
            if let Some(ui) = self.ui.upgrade()
                && let Some(i) = self.raccolta.borrow().foto.iter().position(|p| *p == foto)
            {
                let m = ui.get_striscia();
                if let Some(mut f) = m.row_data(i) {
                    f.modificata = true;
                    m.set_row_data(i, f);
                }
            }
            if let Some(copia) = copia {
                eprintln!(
                    "avviso: file accanto cambiato, conservato in {}",
                    copia.display()
                );
                if self.corrente.borrow().percorso.as_ref() == Some(&foto) {
                    self.avviso_file.set(CAMBIATO);
                } else {
                    da_dire().insert(foto.clone(), CAMBIATO);
                }
            }
        }
        {
            let causa = esito.err();
            let mut sospese = self.sospese.borrow_mut();
            // l'esito di una scrittura superata da una più nuova non dice niente
            if let Some(s) = sospese.get_mut(&foto).filter(|s| s.in_volo == Some(n)) {
                (s.in_volo, s.causa) = (None, causa);
                if causa.is_none() && !s.in_attesa {
                    sospese.remove(&foto);
                }
            }
        }
        self.togli_se_nel_file(&foto);
        self.aggiorna_stato();
    }

    /// La riga sotto il nome del file e l'avviso fisso, per la foto in finestra.
    fn aggiorna_stato(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let c = self.corrente.borrow();
        let Some(percorso) = &c.percorso else { return };
        let sospese = self.sospese.borrow();
        let sospesa = sospese.get(percorso);
        // mentre si apre altro la riga dice quello
        if self.in_arrivo.borrow().is_none() && self.cartella_in_arrivo.borrow().is_none() {
            let stato = match sospesa {
                Some(s) if s.si_sta_salvando() => "Salvataggio…",
                Some(_) => "Modifiche non salvate",
                None if !self.non_aperta.get().is_empty() => self.non_aperta.get(),
                None => "Modifiche salvate",
            };
            ui.set_stato_salvataggio(stato.into());
        }
        let avviso = sospesa
            .and_then(|s| s.causa)
            .or(c.blocco)
            .map_or_else(|| self.avviso_file.get(), Causa::avviso);
        ui.set_avviso(avviso.into());
    }

    /// Prima di lasciare la foto in finestra: il riquadro aperto diventa il suo ritaglio e quello che aspetta va
    /// subito in fila.
    fn lascia(self: &Rc<Self>) {
        if self.ritaglio.borrow().aperto() {
            if let Some(ui) = self.ui.upgrade() {
                ui.set_strumento(0);
            }
            self.ritaglio_applica();
        }
        self.salvataggio.stop();
        self.spedisci_se(|s| s.in_attesa);
    }

    fn spedisci_se(self: &Rc<Self>, quali: impl Fn(&salvataggio::Sospesa) -> bool) {
        let foto: Vec<PathBuf> = self
            .sospese
            .borrow()
            .iter()
            .filter(|(_, s)| quali(s))
            .map(|(p, _)| p.clone())
            .collect();
        for p in &foto {
            self.spedisci(p);
        }
    }

    /// Applica il ritaglio aperto, manda in fila ciò che aspetta (e riprova ciò che era fallito) e aspetta la fila,
    /// al più `attesa_chiusura`.
    fn salva_tutto(self: &Rc<Self>) {
        self.lascia();
        self.spedisci_se(|s| s.in_volo.is_none() && s.causa.is_some_and(|c| !c.blocca()));
        let limite = Instant::now() + self.attesa_chiusura.get();
        while self.sospese.borrow().values().any(|s| s.in_volo.is_some()) {
            let Some(esito) = self
                .fila
                .esito(limite.saturating_duration_since(Instant::now()))
            else {
                break;
            };
            self.segna_scritta(esito);
        }
    }

    /// La richiesta di chiusura (finestra o Esci): se dopo aver scritto qualcosa resta fuori dal disco, si chiede.
    fn puo_chiudere(self: &Rc<Self>) -> bool {
        if self.abbandona.get() {
            return true;
        }
        self.salva_tutto();
        // il testo prima di toccare la finestra: se mostrarla fa girare il ciclo, un timer trova `sospese` libera
        let esporta = self.esporta_in_corso();
        let (titolo, azione, testo) = {
            let sospese = self.sospese.borrow();
            match (sospese.is_empty(), esporta) {
                (true, false) => return true,
                (true, true) => (
                    "Esportazione in corso",
                    "Chiudi e ferma",
                    "Chiudendo l'esportazione si ferma e il file non viene scritto.".to_string(),
                ),
                (false, _) => {
                    let t = salvataggio::testo_conferma(sospese.values());
                    let t = if esporta {
                        format!("{t} L'esportazione in corso si ferma.")
                    } else {
                        t
                    };
                    ("Modifiche non salvate", "Chiudi senza salvare", t)
                }
            }
        };
        if let Some(ui) = self.ui.upgrade() {
            ui.set_conferma_titolo(titolo.into());
            ui.set_conferma_azione(azione.into());
            ui.set_conferma(testo.into());
            ui.window().set_minimized(false); // con Esci la finestra può essere ridotta a icona
        }
        self.mostra();
        false
    }

    /// Tutto quello che si salva accanto alla foto: cursori, ritaglio applicato e livelli.
    fn ricetta(&self) -> Ricetta {
        Ricetta {
            regolazioni: sviluppo::regolazioni(self.corrente.borrow().centro, &*self.modelli),
            ritaglio: self.ritaglio.borrow().applicato,
            livelli: self.livelli.borrow().clone(),
        }
    }

    fn annulla(self: &Rc<Self>) {
        self.torna(|c| c.annulla().cloned());
    }

    fn ripeti(self: &Rc<Self>) {
        self.torna(|c| c.ripeti().cloned());
    }

    /// Porta la foto allo stato che `passo` prende dalla cronologia. Con lo strumento Ritaglia aperto non fa nulla:
    /// il riquadro che si sta tirando entra nella cronologia solo con «Fine».
    fn torna(self: &Rc<Self>, passo: impl FnOnce(&mut Cronologia<Ricetta>) -> Option<Ricetta>) {
        if self.sotto_il_foglio() {
            return;
        }
        let Some(percorso) = self.corrente.borrow().percorso.clone() else {
            return;
        };
        if self.ritaglio.borrow().aperto() {
            return;
        }
        let Some(r) = self
            .cronologie
            .borrow_mut()
            .get_mut(&percorso)
            .and_then(passo)
        else {
            return;
        };
        let centro = self.corrente.borrow().centro;
        self.metti_cursori(centro, &r.regolazioni, false);
        self.ritaglio.borrow_mut().applicato = r.ritaglio;
        *self.livelli.borrow_mut() = r.livelli;
        self.mostra();
        self.programma_salvataggio();
    }

    /// Cambia i livelli della foto come un'azione dell'utente: va nella cronologia e nel file. L'interfaccia dei
    /// livelli passerà di qui.
    #[cfg_attr(not(test), allow(dead_code))]
    fn cambia_livelli(self: &Rc<Self>, f: impl FnOnce(&mut Vec<LivelloMotore>)) {
        f(&mut self.livelli.borrow_mut());
        self.registra(None);
    }

    /// PagSu e PagGiù: la foto accanto a quella voluta (se se ne sta aprendo una) o a quella in finestra.
    fn sfoglia(self: &Rc<Self>, passo: i32) {
        let ultima = self.raccolta.borrow().foto.len().saturating_sub(1);
        let da = self.voluta.get().or(self.fallita.get());
        let da = da.unwrap_or(self.corrente.borrow().indice);
        self.apri_indice(da.saturating_add_signed(passo as isize).min(ultima));
    }

    /// Il clic su una miniatura. La decodifica va su un thread e la finestra resta viva; se ne fa una sola alla volta
    /// e si ricorda solo l'ultima richiesta (`voluta`). Un clic sulla foto corrente annulla la richiesta.
    fn apri_indice(self: &Rc<Self>, i: usize) {
        if i >= self.raccolta.borrow().foto.len()
            || self.motore.borrow().is_none()
            || self.sotto_il_foglio()
        {
            return;
        }
        self.non_aperta.set("");
        self.fallita.set(None);
        if i == self.corrente.borrow().indice {
            self.voluta.set(None);
            if self.in_arrivo.borrow().is_none() {
                self.aggiorna_stato();
            }
            return;
        }
        self.voluta.set(Some(i));
        if self.in_arrivo.borrow().is_none() {
            if let Some(ui) = self.ui.upgrade() {
                ui.set_stato_salvataggio("Apertura della foto…".into());
            }
            self.avvia_apertura(i);
        }
    }

    fn avvia_apertura(self: &Rc<Self>, i: usize) {
        let Some(motore) = self.motore.borrow().clone() else {
            return;
        };
        let (invia, ricevi) = std::sync::mpsc::channel();
        let (percorso, puo_salvare) = (self.raccolta.borrow().foto[i].clone(), self.puo_salvare);
        std::thread::spawn(move || {
            let _ = invia.send(apri_foto(percorso, motore, puo_salvare));
        });
        *self.in_arrivo.borrow_mut() = Some((i, ricevi));
        let dentro = self.clone();
        self.attesa.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(20),
            move || dentro.foto_arrivata(),
        );
    }

    /// Se la foto in apertura è pronta: la mette in finestra (dopo aver mandato in fila le modifiche di quella lasciata) solo
    /// se è ancora quella voluta, altrimenti la scarta e parte la voluta, se c'è.
    fn foto_arrivata(self: &Rc<Self>) {
        if self.sotto_il_foglio() {
            return; // il timer riprova: la foto entra dopo «Annulla»
        }
        let (i, esito) = {
            let attesa = self.in_arrivo.borrow();
            let Some((i, ricevi)) = attesa.as_ref() else {
                return self.attesa.stop();
            };
            match ricevi.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Ok(e) => (*i, e),
                Err(_) => (*i, Err("il thread di apertura si è fermato".to_string())),
            }
        };
        self.attesa.stop();
        *self.in_arrivo.borrow_mut() = None;
        let voluta = self.voluta.get();
        if voluta != Some(i) {
            drop(esito); // superata: libera subito la memoria
            match voluta {
                Some(k) => self.avvia_apertura(k),
                None => self.aggiorna_stato(),
            }
            return;
        }
        self.voluta.set(None);
        match esito {
            Ok(a) => {
                self.lascia();
                self.corrente.borrow_mut().indice = i;
                self.installa(a);
            }
            Err(e) => {
                eprintln!("errore: {e}");
                self.fallita.set(Some(i));
                self.non_apribile("Foto non apribile");
            }
        }
    }
}

impl Sessione {
    /// Il dialogo di sistema per scegliere la cartella; la scelta si apre con `apri_cartella`.
    fn scegli_cartella(self: &Rc<Self>) {
        if self.sotto_il_foglio() || self.dialogo.replace(true) {
            return;
        }
        // si parte dalla cartella aperta, così la prossima è spesso a due passi
        let da = self
            .raccolta
            .borrow()
            .foto
            .first()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf);
        let dentro = self.clone();
        let avviato = slint::spawn_local(async move {
            let mut d = rfd::AsyncFileDialog::new().set_title("Apri una cartella");
            if let Some(da) = da {
                d = d.set_directory(da);
            }
            let scelta = d.pick_folder().await;
            dentro.dialogo.set(false);
            if let Some(c) = scelta {
                dentro.apri_cartella(c.path().to_path_buf());
            }
        });
        if avviato.is_err() {
            self.dialogo.set(false);
        }
    }

    /// Apre `percorso` (cartella o foto): elenco e prima foto su un thread, la finestra resta viva. Una richiesta
    /// nuova prende il posto di quella ancora in corso.
    fn apri_cartella(self: &Rc<Self>, percorso: PathBuf) {
        if self.sotto_il_foglio() {
            return;
        }
        self.non_aperta.set("");
        let (motore, puo_salvare) = (self.motore.borrow().clone(), self.puo_salvare);
        let (invia, ricevi) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = invia.send(apri_nuova_cartella(&percorso, motore, puo_salvare));
        });
        if let Some(ui) = self.ui.upgrade() {
            ui.set_stato_salvataggio("Apertura della cartella…".into());
        }
        *self.cartella_in_arrivo.borrow_mut() = Some(ricevi);
        let dentro = self.clone();
        self.attesa_cartella.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(20),
            move || dentro.cartella_arrivata(),
        );
    }

    fn cartella_arrivata(self: &Rc<Self>) {
        if self.sotto_il_foglio() {
            return;
        }
        let esito = {
            let attesa = self.cartella_in_arrivo.borrow();
            let Some(ricevi) = attesa.as_ref() else {
                return self.attesa_cartella.stop();
            };
            match ricevi.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Ok(e) => e,
                Err(_) => Err("il thread di apertura si è fermato".to_string()),
            }
        };
        self.attesa_cartella.stop();
        *self.cartella_in_arrivo.borrow_mut() = None;
        match esito {
            Ok(nuova) => self.sostituisci(nuova),
            Err(e) => {
                eprintln!("errore: {e}");
                self.non_apribile("Cartella non apribile");
            }
        }
    }

    /// Lo dice sotto il nome del file, anche dopo che una scrittura in attesa è finita.
    fn non_apribile(&self, testo: &'static str) {
        self.non_aperta.set(testo);
        if let Some(ui) = self.ui.upgrade() {
            ui.set_stato_salvataggio(testo.into());
        }
    }

    /// Mette la cartella nuova al posto di quella aperta: prima le modifiche della foto lasciata, poi la striscia, poi la foto.
    fn sostituisci(self: &Rc<Self>, (e, a, motore): Nuova) {
        let Some(ui) = self.ui.upgrade() else { return };
        self.lascia();
        // la foto che si stava aprendo e le miniature della cartella lasciata non servono più
        self.voluta.set(None);
        *self.in_arrivo.borrow_mut() = None;
        self.attesa.stop();
        self.raccolta.borrow().ferma.store(true, Ordering::Relaxed);
        *self.motore.borrow_mut() = Some(motore);
        *self.raccolta.borrow_mut() = mostra_cartella(&ui, &e);
        self.corrente.borrow_mut().indice = e.corrente;
        self.installa(a);
    }
}

/// Elenco della cartella e prima foto che si apre (quella scelta, poi le altre se è rotta). Serve il motore: se la
/// finestra è partita senza cartella si crea qui.
fn apri_nuova_cartella(
    percorso: &Path,
    motore: Option<Arc<Motore>>,
    puo_salvare: bool,
) -> Result<Nuova, String> {
    let mut elenco = cartella::apri(percorso)?;
    let motore = match motore {
        Some(m) => m,
        None => Sviluppo::motore().map_err(|e| e.to_string())?,
    };
    let n = elenco.foto.len();
    let mut ultimo = String::new();
    for k in 0..n {
        let i = (elenco.corrente + k) % n;
        match apri_foto(elenco.foto[i].clone(), motore.clone(), puo_salvare) {
            Ok(a) => {
                elenco.corrente = i;
                return Ok((elenco, a, motore));
            }
            Err(e) => ultimo = e, // una foto rotta non chiude la cartella
        }
    }
    Err(ultimo)
}

/// Riempie la striscia e il pannello con la cartella e ne avvia le miniature.
fn mostra_cartella(ui: &Finestra, e: &Elenco) -> Raccolta {
    ui.set_striscia(Rc::new(VecModel::from(striscia_vuota(e))).into());
    ui.set_cartella(
        e.cartella
            .file_name()
            .map_or_else(
                || e.cartella.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
            .into(),
    );
    ui.set_cartella_dettaglio(format!("{} foto", e.foto.len()).into());
    // niente dati d'esempio: ISO, focale, diaframma e tempo arrivano con la foto (`installa`)
    ui.set_iso(Default::default());
    ui.set_focale(Default::default());
    ui.set_diaframma(Default::default());
    ui.set_tempo(Default::default());
    let r = Raccolta {
        foto: e.foto.clone(),
        fatte: Arc::new(AtomicUsize::new(0)),
        ferma: Arc::new(AtomicBool::new(false)),
    };
    carica_miniature(
        ui.as_weak(),
        e.foto.clone(),
        r.fatte.clone(),
        r.ferma.clone(),
    );
    r
}

/// Le caselle della striscia, con il nome e il segno delle foto già modificate; le miniature arrivano dopo.
fn striscia_vuota(e: &Elenco) -> Vec<Fotogramma> {
    e.foto
        .iter()
        .enumerate()
        .map(|(i, p)| Fotogramma {
            nome: p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
                .into(),
            miniatura: Default::default(),
            modificata: sidecar::percorso(p).exists(),
            selezionata: i == e.corrente,
        })
        .collect()
}

/// Le miniature si fanno una dopo l'altra su un thread, e ognuna entra nella striscia appena è pronta.
fn carica_miniature(
    finestra: slint::Weak<Finestra>,
    foto: Vec<PathBuf>,
    fatte: Arc<AtomicUsize>,
    ferma: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        for (i, p) in foto.iter().enumerate() {
            if ferma.load(Ordering::Relaxed) {
                return; // la cartella è stata sostituita
            }
            let buf = immagine::miniatura(p, 270, 180).ok().map(|(l, a, rgb)| {
                slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(&rgb, l, a)
            });
            let (fatte, ferma) = (fatte.clone(), ferma.clone());
            if finestra
                .upgrade_in_event_loop(move |ui| {
                    if ferma.load(Ordering::Relaxed) {
                        return; // la striscia ora è di un'altra cartella
                    }
                    if let Some(buf) = buf {
                        miniatura_arrivata(&ui, i, slint::Image::from_rgb8(buf));
                    }
                    fatte.fetch_add(1, Ordering::Relaxed);
                })
                .is_err()
            {
                return; // la finestra è chiusa
            }
        }
    });
}

/// La miniatura della foto `i` entra nella striscia; se è la foto in finestra è anche quella del livello di base.
fn miniatura_arrivata(ui: &Finestra, i: usize, miniatura: slint::Image) {
    let m = ui.get_striscia();
    let Some(mut f) = m.row_data(i) else { return };
    if f.selezionata {
        let livelli = ui.get_livelli();
        if let Some(mut base) = livelli.row_data(0) {
            base.miniatura = miniatura.clone();
            livelli.set_row_data(0, base);
        }
    }
    f.miniatura = miniatura;
    m.set_row_data(i, f);
}

/// Il lavoratore che porta ogni foto sviluppata nella finestra (sul thread della finestra).
fn avvia_lavoratore(s: Sviluppo, finestra: slint::Weak<Finestra>) -> Lavoratore {
    Lavoratore::avvia(s, move |pronta| {
        let _ = finestra.upgrade_in_event_loop(move |ui| {
            if let Some(s) = pronta.lock().unwrap().take() {
                ui.set_foto(slint::Image::from_rgb8(s.pixel));
                istogramma::mostra(&ui, &s.istogramma);
            }
        });
    })
}

/// Muove il cursore `nome` a `valore` come farebbe chi lo trascina (per le catture automatiche).
fn imposta(ui: &Finestra, modelli: &Modelli, nome: &str, valore: f32) {
    for (blocco, m) in modelli.iter().enumerate() {
        if let Some(i) = m.iter().position(|p| p.etichetta == nome) {
            return ui.invoke_modifica(blocco as i32, i as i32, valore);
        }
    }
    panic!("nessun cursore si chiama {nome}");
}

fn main() {
    let ui = Finestra::new().unwrap();
    let (mut percorso, mut cattura, mut valori, mut misura) =
        (None, None, Vec::new(), (1440.0, 900.0));
    let mut ritaglia_riga = None;
    let (mut stato, mut avviso, mut conferma, mut esporta) = (None, None, None, None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--cattura" => cattura = args.next(),
            // per le catture: apre lo strumento Ritaglia, con «Angolo=-1.8,Rapporto=5,Quarti=1» (Rapporto è la voce)
            "--ritaglia" => ritaglia_riga = Some(args.next().unwrap_or_default()),
            "--dimensione" => {
                let d = args.next().unwrap_or_default();
                let (l, a) = d.split_once('x').expect("--dimensione vuole LxA");
                misura = (l.parse().expect("larghezza"), a.parse().expect("altezza"));
            }
            "--senza-pannelli" => ui.set_alterna(true),
            // per le catture: il cassetto dei Livelli aperto (conta solo sotto 1100 px)
            "--cassetto" => ui.set_cassetto_aperto(true),
            // per le catture: la riga sotto il nome del file
            "--stato" => stato = args.next(),
            // per le catture: l'avviso fisso e la conferma di chiusura, che senza scrivere non compaiono
            "--avviso" => avviso = args.next(),
            "--conferma" => conferma = args.next(),
            // per le catture: il foglio di esportazione («foglio»), la pillola in corso o quella di un guasto
            "--esporta" => esporta = args.next(),
            "--imposta" => {
                valori = args
                    .next()
                    .unwrap_or_default()
                    .split(',')
                    .map(String::from)
                    .collect()
            }
            _ => percorso = Some(PathBuf::from(a)),
        }
    }
    let puo_salvare = cattura.is_none(); // le catture non scrivono accanto alle foto d'esempio
    let (aperta, elenco, motore) = match percorso {
        None => (None, None, None),
        Some(p) => {
            let fallisci = |e: String| -> ! {
                eprintln!("errore: {e}");
                std::process::exit(1)
            };
            let elenco = cartella::apri(&p).unwrap_or_else(|e| fallisci(e));
            let motore = Sviluppo::motore().unwrap_or_else(|e| fallisci(e.to_string()));
            let aperta = apri_foto(
                elenco.foto[elenco.corrente].clone(),
                motore.clone(),
                puo_salvare,
            )
            .unwrap_or_else(|e| fallisci(e));
            (Some(aperta), Some(elenco), Some(motore))
        }
    };
    let sessione = Sessione::nuova(&ui, aperta, elenco, motore, puo_salvare);
    #[cfg(target_os = "macos")]
    {
        let s = sessione.clone();
        mac::intercetta_esci(move || s.puo_chiudere());
    }
    for v in valori.iter().filter(|v| !v.is_empty()) {
        let (nome, numero) = v.split_once('=').expect("--imposta vuole Nome=valore");
        imposta(
            &ui,
            &sessione.modelli,
            nome,
            numero
                .replace(',', ".")
                .parse()
                .expect("valore non numerico"),
        );
    }
    if let Some(riga) = ritaglia_riga {
        ritaglia::da_riga(&ui, &sessione, &riga);
    }
    if let Some(testo) = stato {
        ui.set_stato_salvataggio(testo.into());
    }
    if let Some(testo) = avviso {
        ui.set_avviso(testo.into());
    }
    if let Some(testo) = conferma {
        ui.set_conferma(testo.into());
    }
    if let Some(cosa) = esporta {
        let g = ui.global::<Esportatore>();
        match cosa.as_str() {
            "pillola" => {
                (
                    g.set_in_corso(true),
                    g.set_pillola("Esportazione in corso…".into()),
                )
                    .0
            }
            "guasto" => {
                (
                    g.set_guasto(true),
                    g.set_pillola(
                        "Esportazione non riuscita: Permission denied (os error 13)".into(),
                    ),
                )
                    .0
            }
            _ => sessione.apri_foglio(),
        }
    }
    let timer = slint::Timer::default();
    if let Some(file) = cattura {
        // dimensione fissa: la cattura non deve dipendere dallo schermo della macchina
        ui.window()
            .set_size(slint::LogicalSize::new(misura.0, misura.1));
        let u = ui.as_weak();
        let inizio = std::time::Instant::now();
        // dopo almeno un secondo e quando la foto sviluppata è arrivata in finestra
        let sessione = sessione.clone();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(100),
            move || {
                if inizio.elapsed() < std::time::Duration::from_secs(1) || !sessione.fermo() {
                    return;
                }
                let img = u.upgrade().unwrap().window().take_snapshot().unwrap();
                let f = std::fs::File::create(&file).unwrap();
                let mut enc =
                    png::Encoder::new(std::io::BufWriter::new(f), img.width(), img.height());
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header()
                    .unwrap()
                    .write_image_data(img.as_bytes())
                    .unwrap();
                slint::quit_event_loop().unwrap();
            },
        );
    }
    let esito = ui.run();
    // il ciclo può finire anche senza una richiesta di chiusura
    if !sessione.abbandona.get() {
        sessione.salva_tutto();
    }
    sessione.ferma_e_aspetta(Duration::from_secs(2));
    esito.unwrap();
}

// Le prove cercano gli elementi per tipo e nome, e quelle informazioni (build.rs) ci sono solo in debug.
#[cfg(all(test, debug_assertions))]
mod prove {
    use super::*;
    use dodgeburn_motore::ritaglio::{Rapporto, Ritaglio};
    use i_slint_backend_testing::{ElementHandle, init_no_event_loop};

    fn nuova() -> Finestra {
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let _ = Sessione::nuova(&ui, None, None, None, false);
        ui.show().unwrap(); // i cursori nei cicli esistono solo dopo il primo layout
        ui
    }

    fn cursore(ui: &Finestra, nome: &str) -> ElementHandle {
        ElementHandle::find_by_accessible_label(ui, nome)
            .next()
            .unwrap_or_else(|| panic!("manca {nome}"))
    }

    #[test]
    fn le_azioni_di_accessibilita_muovono_cursore_e_testo() {
        let ui = nuova();
        let e = cursore(&ui, "Esposizione");
        assert_eq!(e.accessible_value().unwrap(), "+0,35");
        e.invoke_accessible_increment_action();
        assert_eq!(e.accessible_value().unwrap(), "+0,40");
        e.invoke_accessible_decrement_action();
        e.invoke_accessible_decrement_action();
        assert_eq!(e.accessible_value().unwrap(), "+0,30");
    }

    fn premi_tab(ui: &Finestra) {
        use slint::platform::{Key, WindowEvent};
        let text: slint::SharedString = Key::Tab.into();
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }

    /// Aspetta che la foto richiesta sia in finestra: chiede il risultato a mano, senza far correre i timer
    /// (così il salvataggio, che aspetta due secondi, non scatta mentre si aspetta).
    fn attendi(s: &Rc<Sessione>) {
        let limite = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while s.in_arrivo.borrow().is_some() || s.voluta.get().is_some() {
            assert!(std::time::Instant::now() < limite, "la foto non arriva");
            std::thread::sleep(std::time::Duration::from_millis(10));
            s.foto_arrivata();
        }
    }

    fn valore(s: &Sessione, nome: &str) -> f32 {
        s.modelli
            .iter()
            .flat_map(|m| m.iter())
            .find(|p| p.etichetta == nome)
            .unwrap()
            .valore
    }

    #[test]
    fn la_cartella_si_sfoglia_e_ogni_foto_ha_la_sua_ricetta() {
        let d = std::env::temp_dir().join(format!("dodgeburn-app-cartella-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let demo = concat!(env!("CARGO_MANIFEST_DIR"), "/demo/hero.jpg");
        let (a, b) = (d.join("a.jpg"), d.join("b.jpg"));
        std::fs::copy(demo, &a).unwrap();
        std::fs::copy(demo, &b).unwrap();
        let mut r = Ricetta::default();
        r.regolazioni.esposizione = 0.5;
        r.regolazioni.ombre = 40.0;
        sidecar::salva(&b, &r).unwrap();

        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let elenco = cartella::apri(&d).unwrap();
        let motore = Sviluppo::motore().unwrap();
        let aperta = apri_foto(a.clone(), motore.clone(), false).unwrap();
        assert!(!aperta.salva);
        let s = Sessione::nuova(&ui, Some(aperta), Some(elenco), Some(motore), false);
        ui.show().unwrap();
        assert_eq!(ui.get_nome_file(), "a.jpg");
        assert_eq!(ui.get_cartella_dettaglio(), "2 foto");
        let striscia = ui.get_striscia();
        let segni: Vec<_> = striscia
            .iter()
            .map(|f| (f.modificata, f.selezionata))
            .collect();
        assert_eq!(
            segni,
            [(false, true), (true, false)],
            "il segno è sulla foto con la ricetta"
        );
        assert_eq!((valore(&s, "Esposizione"), valore(&s, "Ombre")), (0.0, 0.0));

        ui.invoke_apri_foto(1); // un clic sulla seconda miniatura
        attendi(&s);
        assert_eq!(ui.get_nome_file(), "b.jpg");
        assert_eq!(
            (valore(&s, "Esposizione"), valore(&s, "Ombre")),
            (0.5, 40.0)
        );
        assert!((valore(&s, "Temperatura") - 5350.0).abs() < 1.0);
        let segni: Vec<_> = ui.get_striscia().iter().map(|f| f.selezionata).collect();
        assert_eq!(segni, [false, true]);

        ui.invoke_apri_foto(0);
        attendi(&s);
        assert_eq!(
            (valore(&s, "Esposizione"), ui.get_nome_file().as_str()),
            (0.0, "a.jpg")
        );
    }

    #[test]
    fn clic_rapidi_vince_l_ultimo_e_una_sola_apertura_alla_volta() {
        let d = std::env::temp_dir().join(format!("dodgeburn-app-clic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let demo = concat!(env!("CARGO_MANIFEST_DIR"), "/demo/hero.jpg");
        for n in ["a", "b", "c", "d"] {
            std::fs::copy(demo, d.join(format!("{n}.jpg"))).unwrap();
        }
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let motore = Sviluppo::motore().unwrap();
        let aperta = apri_foto(d.join("a.jpg"), motore.clone(), false).unwrap();
        let s = Sessione::nuova(
            &ui,
            Some(aperta),
            cartella::apri(&d).ok(),
            Some(motore),
            false,
        );
        ui.show().unwrap();
        let nome = || ui.get_nome_file().to_string();

        // da A clic su B e poi di nuovo su A prima che B arrivi: resta A
        ui.invoke_apri_foto(1);
        ui.invoke_apri_foto(0);
        attendi(&s);
        assert_eq!(nome(), "a.jpg");
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche salvate");

        // B, C, D di fila: si apre solo B (una alla volta), si ricorda D, e alla fine si è su D senza passare da C
        ui.invoke_apri_foto(1);
        ui.invoke_apri_foto(2);
        ui.invoke_apri_foto(3);
        assert_eq!(s.in_arrivo.borrow().as_ref().map(|(i, _)| *i), Some(1));
        assert_eq!(s.voluta.get(), Some(3));
        attendi(&s);
        assert_eq!(nome(), "d.jpg");
        let scelte: Vec<_> = ui.get_striscia().iter().map(|f| f.selezionata).collect();
        assert_eq!(scelte, [false, false, false, true]);
    }

    #[test]
    fn annullare_l_apertura_non_nasconde_una_modifica_ancora_da_salvare() {
        let d = std::env::temp_dir().join(format!("dodgeburn-app-annulla-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let demo = concat!(env!("CARGO_MANIFEST_DIR"), "/demo/hero.jpg");
        for n in ["a", "b"] {
            std::fs::copy(demo, d.join(format!("{n}.jpg"))).unwrap();
        }
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let motore = Sviluppo::motore().unwrap();
        let aperta = apri_foto(d.join("a.jpg"), motore.clone(), true).unwrap();
        let s = Sessione::nuova(
            &ui,
            Some(aperta),
            cartella::apri(&d).ok(),
            Some(motore),
            true,
        );
        ui.show().unwrap();
        ui.invoke_apri_foto(1);
        imposta(&ui, &s.modelli, "Esposizione", 0.5); // mentre B si apre si muove un cursore di A
        ui.invoke_apri_foto(0); // e si torna ad A
        attendi(&s);
        assert_eq!(ui.get_nome_file(), "a.jpg");
        assert_eq!(ui.get_stato_salvataggio(), "Salvataggio…");
    }

    /// Un livello di regolazione con una maschera di luminanza e una di colore (le forme più nuove).
    fn livello_di_prova() -> LivelloMotore {
        use dodgeburn_motore::livelli::Contenuto;
        use dodgeburn_motore::maschere::{Forma, Maschera, Operazione, Parte};
        let mut l = LivelloMotore::nuovo(
            "Occhi",
            Contenuto::Regolazione(Regolazioni {
                esposizione: 0.4,
                ..Regolazioni::default()
            }),
        );
        l.opacita = 0.8;
        l.maschera = Some(Maschera {
            parti: vec![
                Parte {
                    forma: Forma::Luminanza {
                        da: 0.2,
                        a: 0.7,
                        morbidezza: 0.05,
                    },
                    operazione: Operazione::Somma,
                    inverti: false,
                },
                Parte {
                    forma: Forma::Colore {
                        centro: [0.2, 0.1, 0.05],
                        tolleranza: 0.05,
                        morbidezza: 0.01,
                    },
                    operazione: Operazione::Sottrai,
                    inverti: true,
                },
            ],
            inverti: false,
        });
        l
    }

    fn con_tasti(ui: &Finestra, control: bool, maiusc: bool, lettera: &str) {
        use slint::platform::{Key, WindowEvent};
        let premi = |t: slint::SharedString| {
            ui.window()
                .dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
            t
        };
        let rilascia = |t: slint::SharedString| {
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text: t })
        };
        let c = control.then(|| premi(Key::Control.into()));
        let m = maiusc.then(|| premi(Key::Shift.into()));
        let l = premi(lettera.into());
        rilascia(l);
        m.map(rilascia);
        c.map(rilascia);
    }

    #[test]
    fn ritaglio_e_livelli_si_salvano_e_tornano_cambiando_foto() {
        let d = cartella_di_prova("ritaglio-livelli", &["a.jpg", "b.jpg"]);
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let motore = Sviluppo::motore().unwrap();
        let aperta = apri_foto(d.join("a.jpg"), motore.clone(), true).unwrap();
        let s = Sessione::nuova(
            &ui,
            Some(aperta),
            cartella::apri(&d).ok(),
            Some(motore),
            true,
        );
        ui.show().unwrap();
        ritaglia::da_riga(&ui, &s, "Angolo=2,Rapporto=5,Quarti=1,Fine=1");
        s.cambia_livelli(|l| l.push(livello_di_prova()));
        imposta(&ui, &s.modelli, "Ombre", 30.0);
        let voluta = s.ricetta();
        assert!(voluta.ritaglio.is_some() && voluta.livelli.len() == 1);
        assert!(
            s.salvataggio.running(),
            "la modifica programma il salvataggio"
        );

        ui.invoke_apri_foto(1); // cambiando foto la ricetta si scrive
        attendi(&s);
        assert_eq!(ui.get_nome_file(), "b.jpg");
        assert_eq!(s.ricetta(), Ricetta::default(), "b non ha niente");
        assert!(s.ritaglio.borrow().da_mostrare().is_none() && s.livelli.borrow().is_empty());

        ui.invoke_apri_foto(0);
        attendi(&s);
        assert_eq!(ui.get_nome_file(), "a.jpg");
        assert_eq!(
            s.ricetta(),
            voluta,
            "ritaglio, livelli e maschere tornano com'erano"
        );
        assert_eq!(s.ritaglio.borrow().da_mostrare(), voluta.ritaglio);
        // la cronologia di a è rimasta: si annulla anche dopo il cambio foto
        s.annulla();
        assert_eq!(valore(&s, "Ombre"), 0.0);
        s.annulla();
        assert!(s.livelli.borrow().is_empty());
        s.annulla();
        assert!(s.ritaglio.borrow().applicato.is_none());
        // e quello che si è annullato è anche nel file
        s.spedisci(&d.join("a.jpg"));
        attendi_scritture(&s);
        assert_eq!(
            sidecar::apri(&d.join("a.jpg")).unwrap(),
            Esito::Letta(Ricetta::default())
        );
    }

    #[test]
    fn un_ritaglio_che_non_si_puo_applicare_si_lascia() {
        let d = cartella_di_prova("ritaglio-storto", &["a.jpg"]);
        let foto = d.join("a.jpg");
        let motore = Sviluppo::motore().unwrap();
        let (l, a) = Sviluppo::apri(&foto, motore.clone())
            .unwrap()
            .dimensioni()
            .0;
        init_no_event_loop();
        let buono = Ritaglio::massimo(l, a, 2.0, Rapporto::Libero);
        for (storto, accettato) in [
            (buono, true),
            (Ritaglio { quarti: 9, ..buono }, false),
            (
                Ritaglio {
                    larghezza: 0.0,
                    ..buono
                },
                false,
            ),
            (
                Ritaglio {
                    angolo: 80.0,
                    ..buono
                },
                false,
            ),
            (
                Ritaglio {
                    cx: l as f32 * 3.0,
                    ..buono
                },
                false,
            ),
            (
                Ritaglio {
                    rapporto: Rapporto::Fisso(0.0),
                    ..buono
                },
                false,
            ),
        ] {
            let r = Ricetta {
                ritaglio: Some(storto),
                ..Ricetta::default()
            };
            sidecar::salva(&foto, &r).unwrap();
            let ui = Finestra::new().unwrap();
            let aperta = apri_foto(foto.clone(), motore.clone(), false).unwrap();
            let s = Sessione::nuova(&ui, Some(aperta), None, Some(motore.clone()), false);
            assert_eq!(
                s.ritaglio.borrow().applicato.is_some(),
                accettato,
                "{storto:?}"
            );
        }
    }

    #[test]
    fn annulla_e_ripeti_coprono_cursori_ritaglio_e_livelli() {
        let d = cartella_di_prova("annulla-tutto", &["a.jpg"]);
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let motore = Sviluppo::motore().unwrap();
        let aperta = apri_foto(d.join("a.jpg"), motore.clone(), false).unwrap();
        let s = Sessione::nuova(
            &ui,
            Some(aperta),
            cartella::apri(&d).ok(),
            Some(motore),
            false,
        );
        ui.show().unwrap();
        let (vuota, mut dopo) = (s.ricetta(), Vec::new());

        // un trascinamento (più movimenti dello stesso cursore) è un passo solo
        for v in [0.1, 0.3, 0.5] {
            imposta(&ui, &s.modelli, "Esposizione", v);
        }
        dopo.push(s.ricetta());
        ritaglia::da_riga(&ui, &s, "Angolo=-1.5,Rapporto=4,Fine=1");
        dopo.push(s.ricetta());
        s.cambia_livelli(|l| l.push(livello_di_prova()));
        dopo.push(s.ricetta());
        s.cambia_livelli(|l| l[0].visibile = false);
        dopo.push(s.ricetta());
        assert_eq!(valore(&s, "Esposizione"), 0.5);
        assert!(dopo.windows(2).all(|w| w[0] != w[1]));

        // lo strumento Ritaglia aperto: il riquadro non è un passo e annulla aspetta «Fine»
        ui.set_strumento(1);
        s.strumento_scelto(1);
        s.annulla();
        assert_eq!(
            s.ricetta(),
            dopo[3],
            "con lo strumento aperto non succede nulla"
        );
        ui.set_strumento(0);
        s.strumento_scelto(0);
        assert_eq!(s.ricetta(), dopo[3], "chiuso senza cambiare non è un passo");

        for passo in [&dopo[2], &dopo[1], &dopo[0], &vuota] {
            s.annulla();
            assert_eq!(&s.ricetta(), passo);
        }
        assert_eq!(valore(&s, "Esposizione"), 0.0);
        s.annulla(); // più indietro non si va
        assert_eq!(s.ricetta(), vuota);
        for passo in &dopo {
            s.ripeti();
            assert_eq!(&s.ricetta(), passo);
        }
        s.ripeti();
        assert_eq!(s.ricetta(), dopo[3]);
        assert_eq!(s.ritaglio.borrow().da_mostrare(), dopo[3].ritaglio);

        // una modifica dopo un annulla butta quello che si poteva ripetere
        s.annulla();
        imposta(&ui, &s.modelli, "Ombre", 20.0);
        s.ripeti();
        assert_eq!(valore(&s, "Ombre"), 20.0);
        assert_eq!(s.ricetta().livelli.len(), 1);
        assert!(
            s.ricetta().livelli[0].visibile,
            "la ripetizione di prima è persa"
        );
    }

    #[test]
    fn i_tasti_e_i_pulsanti_annullano_e_ripetono() {
        let d = cartella_di_prova("annulla-tasti", &["a.jpg"]);
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let motore = Sviluppo::motore().unwrap();
        let aperta = apri_foto(d.join("a.jpg"), motore.clone(), false).unwrap();
        let s = Sessione::nuova(
            &ui,
            Some(aperta),
            cartella::apri(&d).ok(),
            Some(motore),
            false,
        );
        ui.show().unwrap();
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        con_tasti(&ui, true, false, "z");
        assert_eq!(valore(&s, "Esposizione"), 0.0);
        con_tasti(&ui, true, true, "z");
        assert_eq!(valore(&s, "Esposizione"), 0.5);
        con_tasti(&ui, true, false, "z");
        con_tasti(&ui, true, false, "y");
        assert_eq!(valore(&s, "Esposizione"), 0.5);
        // i pulsanti della barra
        ElementHandle::find_by_accessible_label(&ui, "Annulla")
            .next()
            .unwrap()
            .invoke_accessible_default_action();
        assert_eq!(valore(&s, "Esposizione"), 0.0);
        ElementHandle::find_by_accessible_label(&ui, "Ripeti")
            .next()
            .unwrap()
            .invoke_accessible_default_action();
        assert_eq!(valore(&s, "Esposizione"), 0.5);
    }

    /// Aspetta che la fila abbia scritto (o rinunciato), raccogliendo gli esiti a mano.
    fn attendi_scritture(s: &Sessione) {
        let limite = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while s.sospese.borrow().values().any(|s| s.in_volo.is_some()) {
            assert!(
                std::time::Instant::now() < limite,
                "la scrittura non finisce"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
            s.scritture_arrivate();
        }
    }

    fn attendi_cartella(s: &Rc<Sessione>) {
        let limite = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while s.cartella_in_arrivo.borrow().is_some() {
            assert!(std::time::Instant::now() < limite, "la cartella non arriva");
            std::thread::sleep(std::time::Duration::from_millis(10));
            s.cartella_arrivata();
        }
    }

    fn cartella_di_prova(nome: &str, file: &[&str]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dodgeburn-app-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let demo = concat!(env!("CARGO_MANIFEST_DIR"), "/demo/hero.jpg");
        for f in file {
            std::fs::copy(demo, d.join(f)).unwrap();
        }
        // il nome vero, quello che la sessione dà alle foto (su Mac `/var` è un collegamento)
        cartella::vera(&d)
    }

    #[test]
    fn aprire_un_altra_cartella_sostituisce_striscia_e_foto_e_salva_la_ricetta_lasciata() {
        let (da, a) = (
            cartella_di_prova("da", &["a.jpg", "b.jpg"]),
            cartella_di_prova("a", &["x.jpg", "y.jpg", "z.jpg"]),
        );
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let motore = Sviluppo::motore().unwrap();
        let aperta = apri_foto(da.join("a.jpg"), motore.clone(), true).unwrap();
        let s = Sessione::nuova(
            &ui,
            Some(aperta),
            cartella::apri(&da).ok(),
            Some(motore),
            true,
        );
        ui.show().unwrap();
        let vecchia = s.raccolta.borrow().ferma.clone();
        imposta(&ui, &s.modelli, "Esposizione", 0.5); // si muove un cursore e si cambia cartella prima dei due secondi

        s.apri_cartella(a.clone());
        assert_eq!(ui.get_stato_salvataggio(), "Apertura della cartella…");
        attendi_cartella(&s);
        assert!(
            vecchia.load(Ordering::Relaxed),
            "il filo delle miniature vecchie va fermato"
        );
        assert_eq!(ui.get_nome_file(), "x.jpg");
        assert_eq!(ui.get_cartella_dettaglio(), "3 foto");
        assert_eq!(ui.get_striscia().row_count(), 3);
        assert_eq!(
            ui.get_cartella().to_string(),
            a.file_name().unwrap().to_string_lossy()
        );
        assert_eq!(
            valore(&s, "Esposizione"),
            0.0,
            "i cursori ripartono dalla foto nuova"
        );
        assert!(!s.salvataggio.running());
        // la ricetta della foto lasciata è andata in fila subito, e non ha toccato la striscia nuova
        attendi_scritture(&s);
        let r = sidecar::apri(&da.join("a.jpg")).unwrap();
        assert!(matches!(r, Esito::Letta(r) if r.regolazioni.esposizione == 0.5));
        assert!(ui.get_striscia().iter().all(|f| !f.modificata));
        // dopo il cambio si naviga nella cartella nuova
        ui.invoke_apri_foto(2);
        attendi(&s);
        assert_eq!(ui.get_nome_file(), "z.jpg");
    }

    #[test]
    fn una_cartella_senza_foto_non_toglie_quella_aperta() {
        let (da, vuota) = (
            cartella_di_prova("tiene", &["a.jpg"]),
            cartella_di_prova("vuota", &[]),
        );
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let motore = Sviluppo::motore().unwrap();
        let aperta = apri_foto(da.join("a.jpg"), motore.clone(), false).unwrap();
        let s = Sessione::nuova(
            &ui,
            Some(aperta),
            cartella::apri(&da).ok(),
            Some(motore),
            false,
        );
        ui.show().unwrap();
        s.apri_cartella(vuota);
        attendi_cartella(&s);
        assert_eq!(ui.get_stato_salvataggio(), "Cartella non apribile");
        assert_eq!(ui.get_nome_file(), "a.jpg");
        assert_eq!(ui.get_striscia().row_count(), 1);
    }

    #[test]
    fn da_una_finestra_senza_cartella_se_ne_apre_una_e_il_motore_si_crea() {
        let d = cartella_di_prova("dalla-demo", &["a.jpg", "b.jpg"]);
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let s = Sessione::nuova(&ui, None, None, None, false); // schermata d'esempio: niente motore
        ui.show().unwrap();
        assert!(s.motore.borrow().is_none());
        s.apri_cartella(d);
        attendi_cartella(&s);
        assert_eq!(ui.get_nome_file(), "a.jpg");
        assert!(s.motore.borrow().is_some());
        ui.invoke_apri_foto(1);
        attendi(&s);
        assert_eq!(ui.get_nome_file(), "b.jpg");
    }

    #[test]
    fn ctrl_o_apre_il_dialogo_della_cartella() {
        use slint::platform::{Key, WindowEvent};
        let ui = nuova();
        let chiamate = Rc::new(Cell::new(0));
        let c = chiamate.clone();
        ui.on_scegli_cartella(move || c.set(c.get() + 1));
        let tasto = |t: slint::SharedString, giu: bool| {
            let e = if giu {
                WindowEvent::KeyPressed { text: t }
            } else {
                WindowEvent::KeyReleased { text: t }
            };
            ui.window().dispatch_event(e);
        };
        tasto("o".into(), true); // senza Ctrl non fa niente
        tasto("o".into(), false);
        assert_eq!(chiamate.get(), 0);
        tasto(Key::Control.into(), true);
        tasto("o".into(), true);
        tasto("o".into(), false);
        tasto(Key::Control.into(), false);
        assert_eq!(chiamate.get(), 1);
    }

    #[test]
    fn sotto_1100_px_livelli_e_un_cassetto_che_si_apre_dalla_barra() {
        use i_slint_backend_testing::mock_elapsed_time;
        use slint::LogicalSize;
        use slint::platform::{Key, WindowEvent};
        let ui = nuova();
        // dove sta il pannello: None se non si vede
        let x_livelli = |ui: &Finestra| {
            ElementHandle::find_by_accessible_label(ui, "Livelli")
                .next()
                .map(|e| e.absolute_position().x)
                .filter(|x| *x >= 0.0)
        };
        let bottone =
            |ui: &Finestra| ElementHandle::find_by_accessible_label(ui, "Mostra i livelli").next();

        ui.window().set_size(LogicalSize::new(1200.0, 760.0));
        mock_elapsed_time(std::time::Duration::from_millis(300));
        assert_eq!(
            x_livelli(&ui),
            Some(8.0),
            "sopra 1100 px il pannello sta fisso a sinistra"
        );
        assert!(
            bottone(&ui).is_none(),
            "e il pulsante della barra non serve"
        );

        for larghezza in [1099.0, 1000.0, 800.0] {
            ui.window().set_size(LogicalSize::new(larghezza, 760.0));
            mock_elapsed_time(std::time::Duration::from_millis(300));
            assert_eq!(
                x_livelli(&ui),
                None,
                "a {larghezza} px il cassetto è chiuso"
            );
            bottone(&ui)
                .unwrap_or_else(|| panic!("a {larghezza} px manca il pulsante"))
                .invoke_accessible_default_action();
            mock_elapsed_time(std::time::Duration::from_millis(300));
            assert!(ui.get_cassetto_aperto());
            assert_eq!(
                x_livelli(&ui),
                Some(8.0),
                "a {larghezza} px il cassetto è aperto"
            );
            // Esc lo chiude
            let esc: slint::SharedString = Key::Escape.into();
            ui.window()
                .dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text: esc });
            mock_elapsed_time(std::time::Duration::from_millis(300));
            assert!(!ui.get_cassetto_aperto());
            assert_eq!(x_livelli(&ui), None);
        }

        // un clic sulla foto lo chiude, il pulsante lo apre e lo richiude
        ui.window().set_size(LogicalSize::new(1000.0, 760.0));
        bottone(&ui).unwrap().invoke_accessible_default_action();
        assert!(ui.get_cassetto_aperto());
        bottone(&ui).unwrap().invoke_accessible_default_action();
        assert!(!ui.get_cassetto_aperto());
        bottone(&ui).unwrap().invoke_accessible_default_action();
        let fuori = slint::LogicalPosition::new(700.0, 400.0);
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position: fuori });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: fuori,
            button: slint::platform::PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: fuori,
            button: slint::platform::PointerEventButton::Left,
        });
        assert!(
            !ui.get_cassetto_aperto(),
            "un clic fuori dal cassetto lo chiude"
        );

        // allargando la finestra il cassetto aperto non resta in memoria
        bottone(&ui).unwrap().invoke_accessible_default_action();
        ui.window().set_size(LogicalSize::new(1200.0, 760.0));
        mock_elapsed_time(std::time::Duration::from_millis(1)); // i `changed` girano al giro dopo
        assert!(!ui.get_cassetto_aperto());
        ui.window().set_size(LogicalSize::new(1000.0, 760.0));
        mock_elapsed_time(std::time::Duration::from_millis(300));
        assert_eq!(x_livelli(&ui), None);

        // Tab nasconde tutto, anche il cassetto
        bottone(&ui).unwrap().invoke_accessible_default_action();
        premi_tab(&ui);
        mock_elapsed_time(std::time::Duration::from_millis(300));
        assert_eq!(x_livelli(&ui), None);
        assert!(bottone(&ui).is_none());
    }

    #[test]
    fn la_barra_tiene_lo_stato_e_il_pulsante_esporta_a_ogni_larghezza() {
        let ui = nuova();
        ui.set_stato_salvataggio("Modifiche non salvate".into());
        for larghezza in [
            800.0, 900.0, 927.0, 928.0, 935.0, 936.0, 943.0, 944.0, 967.0, 968.0, 1000.0, 1099.0,
            1100.0, 1215.0, 1216.0, 1231.0, 1232.0, 1255.0, 1256.0, 1395.0, 1396.0, 1440.0,
        ] {
            ui.window()
                .set_size(slint::LogicalSize::new(larghezza, 760.0));
            let barra = cursore_gruppo(&ui, "Barra degli strumenti");
            let (bx, bl) = (barra.absolute_position().x, barra.size().width);
            let mut visti = 0;
            for nome in [
                "Mostra i livelli",
                "DSC_4127.NEF",
                "Modifiche non salvate",
                "Regola",
                "Ritaglia",
                "Ripara",
                "Annulla",
                "Ripeti",
                "Mostra originale",
                "Zoom 52%",
                "Esporta…",
            ] {
                for e in ElementHandle::find_by_accessible_label(&ui, nome) {
                    let (x, l) = (e.absolute_position().x, e.size().width);
                    visti += 1;
                    assert!(
                        x >= bx + 8.0 && x + l <= bx + bl - 8.0 + 0.5,
                        "a {larghezza} px «{nome}» esce dalla barra: {x}+{l} contro {bx}+{bl}"
                    );
                }
            }
            assert!(visti >= 8, "a {larghezza} px si vedono {visti} elementi");
            for nome in ["Modifiche non salvate", "Esporta…"] {
                cursore(&ui, nome);
            }
        }
    }

    fn cursore_gruppo(ui: &Finestra, nome: &str) -> ElementHandle {
        ElementHandle::find_by_accessible_label(ui, nome)
            .next()
            .unwrap_or_else(|| panic!("manca {nome}"))
    }

    #[test]
    fn tab_nasconde_e_rimostra_i_pannelli() {
        let ui = nuova();
        assert!(!ui.get_alterna());
        premi_tab(&ui);
        assert!(ui.get_alterna());
        premi_tab(&ui);
        assert!(!ui.get_alterna());
    }

    #[test]
    fn il_pannello_di_destra_scorre_quando_non_ci_sta() {
        use slint::platform::WindowEvent;
        use slint::{LogicalPosition, LogicalSize};
        let ui = nuova();
        ui.window().set_size(LogicalSize::new(1440.0, 700.0));
        assert!(
            ui.get_corsa_regolazioni() > 0.0,
            "a 700 px di altezza il pannello non ci sta"
        );
        let sopra = LogicalPosition::new(1300.0, 400.0);
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position: sopra });
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: sopra,
            delta_x: 0.0,
            delta_y: -300.0,
        });
        assert!(
            ui.get_scorrimento_regolazioni() < -50.0,
            "la rotella non ha mosso il pannello"
        );
    }

    #[test]
    fn il_valore_non_esce_dalla_corsa() {
        let ui = nuova();
        let e = cursore(&ui, "Vividezza");
        for _ in 0..200 {
            e.invoke_accessible_increment_action();
        }
        assert_eq!(e.accessible_value().unwrap(), "+100");
    }

    /// La finestra d'esempio con lo strumento Ritaglia aperto.
    fn con_ritaglio() -> (Finestra, Rc<Sessione>) {
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let s = Sessione::nuova(&ui, None, None, None, false);
        ui.window().set_size(slint::LogicalSize::new(1440.0, 900.0));
        ui.show().unwrap();
        s.strumento_scelto(1);
        ui.set_strumento(1);
        // i `changed` valutano il valore a ogni giro: senza un giro qui, 1 e poi 0 non sarebbero un cambio
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
        (ui, s)
    }

    /// Il riquadro com'è in finestra: (x, y, larghezza, altezza) in pixel di schermo, con la foto dritta.
    fn riquadro(ui: &Finestra) -> (f32, f32, f32, f32) {
        let area = cursore(ui, "Riquadro di ritaglio");
        let (p, d) = (area.absolute_position(), area.size());
        let g = ui.global::<Ritagliatore>();
        let scala = ((d.width - 6.0) / g.get_foto_l()).min((d.height - 6.0) / g.get_foto_a());
        let (w, h) = (g.get_w() * scala, g.get_h() * scala);
        let x = p.x + d.width / 2.0 + (g.get_cx() - g.get_foto_l() / 2.0) * scala - w / 2.0;
        let y = p.y + d.height / 2.0 + (g.get_cy() - g.get_foto_a() / 2.0) * scala - h / 2.0;
        (x, y, w, h)
    }

    /// Un gesto del puntatore: preme in `da`, va in `a` e rilascia.
    fn trascina_puntatore(ui: &Finestra, da: (f32, f32), a: (f32, f32)) {
        use slint::LogicalPosition;
        use slint::platform::{PointerEventButton, WindowEvent};
        let w = ui.window();
        let pos = |p: (f32, f32)| LogicalPosition::new(p.0, p.1);
        w.dispatch_event(WindowEvent::PointerMoved { position: pos(da) });
        w.dispatch_event(WindowEvent::PointerPressed {
            position: pos(da),
            button: PointerEventButton::Left,
        });
        w.dispatch_event(WindowEvent::PointerMoved {
            position: pos(((da.0 + a.0) / 2.0, (da.1 + a.1) / 2.0)),
        });
        w.dispatch_event(WindowEvent::PointerMoved { position: pos(a) });
        w.dispatch_event(WindowEvent::PointerReleased {
            position: pos(a),
            button: PointerEventButton::Left,
        });
    }

    #[test]
    fn il_riquadro_si_tira_dalle_maniglie_e_si_sposta_dal_corpo() {
        let (ui, _s) = con_ritaglio();
        let (x0, y0, w0, h0) = riquadro(&ui);
        assert!(
            w0 > 300.0 && h0 > 200.0,
            "il riquadro parte dalla foto intera"
        );
        // l'angolo in alto a sinistra, verso l'interno
        trascina_puntatore(&ui, (x0, y0), (x0 + 40.0, y0 + 30.0));
        let (x1, y1, w1, h1) = riquadro(&ui);
        assert!(
            (x1 - x0 - 40.0).abs() < 1.0 && (y1 - y0 - 30.0).abs() < 1.0,
            "{x1} {y1}"
        );
        assert!((w0 - w1 - 40.0).abs() < 1.0 && (h0 - h1 - 30.0).abs() < 1.0);
        // il corpo: si sposta tutto, senza cambiare misura
        trascina_puntatore(
            &ui,
            (x1 + w1 / 2.0, y1 + h1 / 2.0),
            (x1 + w1 / 2.0 - 25.0, y1 + h1 / 2.0 - 10.0),
        );
        let (x2, y2, w2, h2) = riquadro(&ui);
        assert!(
            (x2 - x1 + 25.0).abs() < 1.0 && (y2 - y1 + 10.0).abs() < 1.0,
            "{x2} {y2}"
        );
        assert!((w2 - w1).abs() < 0.1 && (h2 - h1).abs() < 0.1);
        // un bordo: solo il lato destro
        trascina_puntatore(
            &ui,
            (x2 + w2, y2 + h2 / 2.0),
            (x2 + w2 - 60.0, y2 + h2 / 2.0 + 99.0),
        );
        let (x3, y3, w3, h3) = riquadro(&ui);
        assert!(
            (w3 - w2 + 60.0).abs() < 1.0
                && (h3 - h2).abs() < 0.1
                && (x3 - x2).abs() < 0.1
                && (y3 - y2).abs() < 0.1
        );
        // fuori dal riquadro non succede niente
        trascina_puntatore(&ui, (x3 + w3 + 60.0, y3 + h3 / 2.0), (x3 + w3 + 10.0, y3));
        assert_eq!(riquadro(&ui), (x3, y3, w3, h3));
    }

    /// Il clic vero sui segmenti della barra: le altre prove cambiano `strumento` da codice e non lo coprono.
    #[test]
    fn i_segmenti_della_barra_cambiano_strumento() {
        let ui = nuova();
        ui.window().set_size(slint::LogicalSize::new(1440.0, 900.0));
        let g = ui.global::<Ritagliatore>();
        let clic = |nome: &str| {
            let e = cursore(&ui, nome);
            let (p, d) = (e.absolute_position(), e.size());
            let centro = (p.x + d.width / 2.0, p.y + d.height / 2.0);
            trascina_puntatore(&ui, centro, centro);
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
        };
        clic("Ritaglia");
        assert_eq!(ui.get_strumento(), 1);
        assert!(g.get_foto_l() > 0.0, "lo strumento si è aperto sulla foto");
        clic("Regola");
        assert_eq!(ui.get_strumento(), 0);
        // anche dall'accessibilità (VoiceOver)
        cursore(&ui, "Ritaglia").invoke_accessible_default_action();
        assert_eq!(ui.get_strumento(), 1);
    }

    #[test]
    fn angolo_rapporti_e_quarti_cambiano_il_riquadro_e_le_scritte() {
        let (ui, s) = con_ritaglio();
        let g = ui.global::<Ritagliatore>();
        let (l, a) = (g.get_foto_l(), g.get_foto_a());
        assert_eq!(
            (g.get_rapporto().as_str(), g.get_angolo().testo.as_str()),
            ("Libero", "0°")
        );
        g.invoke_angolo_cambiato(-1.84);
        assert_eq!(
            (g.get_angolo().valore, g.get_angolo().testo.as_str()),
            (-1.8, "−1,8°")
        );
        assert_eq!(g.get_rotazione(), -1.8);
        assert!(
            g.get_w() < l && g.get_h() < a,
            "raddrizzare stringe il riquadro per non uscire dalla foto"
        );
        g.invoke_scegli_rapporto(5);
        assert_eq!((g.get_rapporto().as_str(), g.get_voce()), ("3 : 2", 5));
        assert!((g.get_w() / g.get_h() - 1.5).abs() < 0.01);
        g.invoke_scambia();
        assert_eq!(g.get_rapporto().as_str(), "2 : 3");
        assert!(g.get_h() > g.get_w());
        g.invoke_ruota();
        assert_eq!(g.get_rotazione(), 88.2);
        assert_eq!(
            g.get_rapporto().as_str(),
            "3 : 2",
            "dopo un quarto di giro il 2 : 3 esce 3 : 2"
        );
        assert!(g.get_w() > g.get_h(), "le misure sono quelle dell'uscita");
        g.invoke_tasto(10.0, 0.0, false);
        g.invoke_ripristina();
        assert_eq!(
            (g.get_rapporto().as_str(), g.get_rotazione(), g.get_w()),
            ("Libero", 0.0, l)
        );
        assert!(s.ritaglio.borrow().applicato.is_none());
    }

    #[test]
    fn il_menu_dei_rapporti_si_apre_e_sceglie() {
        let (ui, _s) = con_ritaglio();
        let g = ui.global::<Ritagliatore>();
        cursore(&ui, "Rapporto").invoke_accessible_default_action();
        let voce = ElementHandle::find_by_accessible_label(&ui, "16 : 9")
            .next()
            .expect("il menu aperto elenca i rapporti");
        voce.invoke_accessible_default_action();
        assert_eq!(g.get_rapporto().as_str(), "16 : 9");
        assert!((g.get_w() / g.get_h() - 16.0 / 9.0).abs() < 0.01);
    }

    #[test]
    fn fine_applica_il_ritaglio_e_ripristina_lo_toglie() {
        let (ui, s) = con_ritaglio();
        let g = ui.global::<Ritagliatore>();
        g.invoke_scegli_rapporto(2); // 1 : 1
        cursore(&ui, "Fine").invoke_accessible_default_action();
        assert_eq!(ui.get_strumento(), 0);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
        let r = s
            .ritaglio
            .borrow()
            .applicato
            .expect("il ritaglio è applicato");
        assert!((r.larghezza - r.altezza).abs() < 0.01);
        // riaprendo lo strumento si riparte dal ritaglio applicato
        ui.set_strumento(1);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
        assert_eq!(g.get_rapporto().as_str(), "1 : 1");
        g.invoke_ripristina();
        ui.set_strumento(0);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
        assert!(
            s.ritaglio.borrow().applicato.is_none(),
            "la foto intera non è un ritaglio"
        );
    }

    #[test]
    fn la_barra_del_ritaglio_sta_nello_spazio_della_foto_a_ogni_larghezza() {
        let (ui, _s) = con_ritaglio();
        for (larghezza, altezza) in [
            (800.0, 700.0),
            (1000.0, 760.0),
            (1099.0, 760.0),
            (1440.0, 900.0),
        ] {
            ui.window()
                .set_size(slint::LogicalSize::new(larghezza, altezza));
            let barra = cursore_gruppo(&ui, "Opzioni del ritaglio");
            let area = cursore(&ui, "Riquadro di ritaglio");
            let (px, pl) = (area.absolute_position().x, area.size().width);
            let (bx, bl) = (barra.absolute_position().x, barra.size().width);
            assert!(
                bx >= px - 0.5 && bx + bl <= px + pl + 0.5,
                "a {larghezza} px la barra esce: {bx}+{bl} contro {px}+{pl}"
            );
            // la barra e il cursore dell'angolo non toccano il riquadro della foto
            assert!(
                barra.absolute_position().y + barra.size().height <= area.absolute_position().y
            );
            let angolo = cursore(&ui, "Angolo");
            assert!(
                angolo.absolute_position().y >= area.absolute_position().y + area.size().height
            );
            for nome in ["Ripristina", "Fine"] {
                let e = cursore(&ui, nome);
                assert!(
                    e.absolute_position().x + e.size().width <= bx + bl + 0.5,
                    "a {larghezza} px «{nome}» esce"
                );
            }
        }
    }

    #[test]
    fn ogni_controllo_ha_un_nome() {
        let ui = nuova();
        for tipo in ["Cursore", "Pulsante", "PulsanteIcona", "MenuAComparsa"] {
            let tutti: Vec<_> = ElementHandle::find_by_element_type_name(&ui, tipo).collect();
            assert!(!tutti.is_empty(), "{tipo}: nessun elemento");
            for e in tutti {
                assert!(
                    e.accessible_label().is_some_and(|n| !n.is_empty()),
                    "{tipo} senza nome"
                );
            }
        }
    }

    // --- nessuna modifica si perde ---

    /// La sessione su `d/a.jpg` che scrive davvero, in una finestra 1440 × 900.
    fn con_salvataggio(d: &Path) -> (Finestra, Rc<Sessione>) {
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let motore = Sviluppo::motore().unwrap();
        let aperta = apri_foto(d.join("a.jpg"), motore.clone(), true).unwrap();
        let s = Sessione::nuova(
            &ui,
            Some(aperta),
            cartella::apri(d).ok(),
            Some(motore),
            true,
        );
        ui.window().set_size(slint::LogicalSize::new(1440.0, 900.0));
        ui.show().unwrap();
        gira();
        (ui, s)
    }

    fn gira() {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
    }

    fn letta(foto: &Path) -> Ricetta {
        match sidecar::apri(foto).unwrap() {
            Esito::Letta(r) => r,
            altro => panic!("{}: {altro:?}", foto.display()),
        }
    }

    /// Fa fallire ogni scrittura accanto a `foto` (le prove girano anche come root: `chmod` non basta).
    fn blocca(foto: &Path) {
        std::fs::create_dir(sidecar::percorso(foto)).unwrap();
    }

    fn vai(ui: &Finestra, s: &Rc<Sessione>, i: i32) {
        ui.invoke_apri_foto(i);
        attendi(s);
        gira();
    }

    fn premi(ui: &Finestra, tasto: slint::platform::Key) {
        use slint::platform::WindowEvent;
        let text: slint::SharedString = tasto.into();
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        gira();
    }

    fn chiudi(ui: &Finestra) {
        ui.window()
            .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        gira();
    }

    /// Il testo dell'avviso o della conferma, se c'è.
    fn etichetta(ui: &Finestra, tipo: &str) -> Option<String> {
        ElementHandle::find_by_element_type_name(ui, tipo)
            .next()
            .and_then(|e| e.accessible_label())
            .map(String::from)
            .filter(|t| !t.is_empty())
    }

    fn pulsante(ui: &Finestra, nome: &str) -> ElementHandle {
        ElementHandle::find_by_element_type_name(ui, "Pulsante")
            .find(|e| e.accessible_label().is_some_and(|l| l == nome))
            .unwrap_or_else(|| panic!("manca il pulsante «{nome}»"))
    }

    /// Apre Ritaglia con il rapporto 1 : 1, senza «Fine».
    fn ritaglio_aperto(ui: &Finestra, s: &Rc<Sessione>) {
        ritaglia::da_riga(ui, s, "Rapporto=2");
        gira();
    }

    #[test]
    fn due_salvataggi_ravvicinati_vince_l_ultimo() {
        let d = cartella_di_prova("fila", &["a.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        for k in 1..=60 {
            imposta(&ui, &s.modelli, "Esposizione", k as f32 * 0.05);
            s.spedisci(&d.join("a.jpg"));
        }
        attendi_scritture(&s);
        assert_eq!(letta(&d.join("a.jpg")).regolazioni.esposizione, 3.0);
    }

    #[test]
    fn una_foto_non_scritta_torna_con_i_suoi_cursori_e_il_suo_annulla() {
        let d = cartella_di_prova("non-scritta", &["a.jpg", "b.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        blocca(&d.join("a.jpg"));
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        vai(&ui, &s, 1);
        vai(&ui, &s, 0);
        assert_eq!(valore(&s, "Esposizione"), 0.5);
        s.annulla();
        assert_eq!(valore(&s, "Esposizione"), 0.0);
        s.ripeti();
        assert_eq!(valore(&s, "Esposizione"), 0.5);
    }

    #[test]
    fn il_ritaglio_aperto_si_applica_cambiando_foto() {
        let d = cartella_di_prova("ritaglio-foto", &["a.jpg", "b.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        ritaglio_aperto(&ui, &s);
        vai(&ui, &s, 1);
        attendi_scritture(&s);
        assert!(letta(&d.join("a.jpg")).ritaglio.is_some());
        assert_eq!(ui.get_strumento(), 0);
    }

    #[test]
    fn il_ritaglio_aperto_si_applica_cambiando_cartella() {
        let d = cartella_di_prova("ritaglio-da", &["a.jpg"]);
        let altra = cartella_di_prova("ritaglio-a", &["x.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        ritaglio_aperto(&ui, &s);
        s.apri_cartella(altra);
        attendi_cartella(&s);
        attendi_scritture(&s);
        assert!(letta(&d.join("a.jpg")).ritaglio.is_some());
    }

    #[test]
    fn il_ritaglio_aperto_si_applica_chiudendo() {
        let d = cartella_di_prova("ritaglio-chiusura", &["a.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        ritaglio_aperto(&ui, &s);
        chiudi(&ui);
        assert!(letta(&d.join("a.jpg")).ritaglio.is_some());
        assert!(!ui.window().is_visible());
    }

    #[test]
    fn un_riquadro_non_toccato_non_e_un_passo_ne_un_file() {
        let d = cartella_di_prova("ritaglio-intatto", &["a.jpg", "b.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        ritaglia::da_riga(&ui, &s, "");
        gira();
        vai(&ui, &s, 1);
        ritaglia::da_riga(&ui, &s, "");
        gira();
        chiudi(&ui);
        for f in ["a.jpg", "b.jpg"] {
            assert!(!sidecar::percorso(&d.join(f)).exists(), "{f}");
        }
    }

    #[test]
    fn esc_in_ritaglia_abbandona_il_riquadro() {
        use slint::platform::Key;
        let d = cartella_di_prova("ritaglio-esc", &["a.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        ritaglia::da_riga(&ui, &s, "Rapporto=5,Fine=1");
        gira();
        let prima = s.ricetta();
        ritaglio_aperto(&ui, &s);
        premi(&ui, Key::Escape);
        assert_eq!(ui.get_strumento(), 0);
        assert_eq!(s.ricetta(), prima);
        assert_eq!(s.ritaglio.borrow().da_mostrare(), prima.ritaglio);
        // nessun passo di cronologia: un solo annulla torna alla foto intera
        s.annulla();
        assert!(s.ritaglio.borrow().applicato.is_none());
    }

    #[test]
    fn con_il_menu_dei_rapporti_aperto_esc_chiude_solo_il_menu() {
        use slint::platform::Key;
        let (ui, s) = con_ritaglio();
        let menu = cursore(&ui, "Rapporto");
        let (p, m) = (menu.absolute_position(), menu.size());
        let centro = (p.x + m.width / 2.0, p.y + m.height / 2.0);
        trascina_puntatore(&ui, centro, centro);
        gira();
        let voce = || ElementHandle::find_by_accessible_label(&ui, "16 : 9").next();
        assert!(voce().is_some(), "il menu è aperto");
        premi(&ui, Key::Escape);
        assert!(voce().is_none(), "il menu è chiuso");
        assert_eq!(ui.get_strumento(), 1);
        assert!(s.ritaglio.borrow().aperto());
        premi(&ui, Key::Escape);
        assert_eq!(ui.get_strumento(), 0);
    }

    #[test]
    fn chiudendo_entro_due_secondi_la_modifica_si_scrive() {
        let d = cartella_di_prova("chiusura", &["a.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        chiudi(&ui);
        assert_eq!(letta(&d.join("a.jpg")).regolazioni.esposizione, 0.5);
        assert!(!ui.window().is_visible());
    }

    #[test]
    fn chiudendo_con_modifiche_che_non_si_scrivono_si_avvisa() {
        use slint::platform::Key;
        let d = cartella_di_prova("avviso-chiusura", &["a.jpg", "b.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        blocca(&d.join("a.jpg"));
        blocca(&d.join("b.jpg"));
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        chiudi(&ui);
        assert!(ui.window().is_visible());
        let testo = etichetta(&ui, "Conferma").expect("la conferma");
        assert!(
            testo.starts_with("Modifiche non salvate. Le modifiche di una foto"),
            "{testo}"
        );
        // è un foglio: né tasti né clic arrivano a ciò che sta sotto
        premi(&ui, Key::Tab);
        assert!(!ui.get_alterna());
        con_tasti(&ui, true, false, "z");
        assert_eq!(valore(&s, "Esposizione"), 0.5);
        for nome in ["Ritaglia", "Modifiche non salvate"] {
            if let Some(e) = ElementHandle::find_by_accessible_label(&ui, nome).next() {
                let (p, m) = (e.absolute_position(), e.size());
                let centro = (p.x + m.width / 2.0, p.y + m.height / 2.0);
                trascina_puntatore(&ui, centro, centro);
            }
        }
        gira();
        assert_eq!(ui.get_strumento(), 0);
        premi(&ui, Key::Escape);
        assert!(etichetta(&ui, "Conferma").is_none() && ui.window().is_visible());

        // due foto, e «Annulla»
        vai(&ui, &s, 1);
        imposta(&ui, &s.modelli, "Ombre", 20.0);
        chiudi(&ui);
        let testo = etichetta(&ui, "Conferma").expect("la conferma");
        assert!(testo.contains("di 2 foto"), "{testo}");
        pulsante(&ui, "Annulla").invoke_accessible_default_action();
        gira();
        assert!(etichetta(&ui, "Conferma").is_none() && ui.window().is_visible());
        chiudi(&ui);
        pulsante(&ui, "Chiudi senza salvare").invoke_accessible_default_action();
        gira();
        assert!(!ui.window().is_visible());
    }

    #[test]
    fn lo_stato_dice_il_vero_e_l_avviso_resta_finche_dura_la_causa() {
        let d = cartella_di_prova("stato", &["a.jpg", "b.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        let y_foto = |ui: &Finestra| cursore(ui, "Foto aperta").absolute_position().y;
        let y0 = y_foto(&ui);
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        assert_eq!(ui.get_stato_salvataggio(), "Salvataggio…");
        assert!(etichetta(&ui, "Avviso").is_none());
        let aspetta = |stato: &str| {
            i_slint_backend_testing::mock_elapsed_time(ATTESA_SALVATAGGIO);
            let limite = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while ui.get_stato_salvataggio() != stato {
                assert!(std::time::Instant::now() < limite, "manca «{stato}»");
                std::thread::sleep(std::time::Duration::from_millis(10));
                gira();
            }
        };
        aspetta("Modifiche salvate");
        assert!(ui.get_striscia().row_data(0).unwrap().modificata);

        std::fs::remove_file(sidecar::percorso(&d.join("a.jpg"))).unwrap();
        blocca(&d.join("a.jpg"));
        imposta(&ui, &s.modelli, "Esposizione", 1.0);
        aspetta("Modifiche non salvate");
        let testo = etichetta(&ui, "Avviso").expect("l'avviso fisso");
        assert!(testo.starts_with("Modifiche non salvate."), "{testo}");
        for (l, a) in [(1440.0, 900.0), (800.0, 700.0)] {
            ui.window().set_size(slint::LogicalSize::new(l, a));
            gira();
            let avviso = ElementHandle::find_by_element_type_name(&ui, "Avviso")
                .next()
                .unwrap();
            let sotto = avviso.absolute_position().y + avviso.size().height;
            assert!(y_foto(&ui) >= sotto, "a {l} px l'avviso copre la foto");
            assert!(
                avviso.absolute_position().x + avviso.size().width <= l,
                "a {l} px l'avviso esce"
            );
            // con lo strumento Ritaglia anche la barra di contesto scende sotto l'avviso
            ui.set_strumento(1);
            gira();
            let barra = cursore_gruppo(&ui, "Opzioni del ritaglio");
            assert!(barra.absolute_position().y >= sotto, "a {l} px");
            ui.set_strumento(0);
            gira();
        }
        // resta mentre si riprova, e sparisce quando la scrittura riesce
        imposta(&ui, &s.modelli, "Esposizione", 1.5);
        assert_eq!(ui.get_stato_salvataggio(), "Salvataggio…");
        assert!(etichetta(&ui, "Avviso").is_some());
        // sull'altra foto non c'è
        vai(&ui, &s, 1);
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche salvate");
        assert!(etichetta(&ui, "Avviso").is_none());
        // tornando su A, con la cartella di nuovo scrivibile, si riprova da sola
        std::fs::remove_dir(sidecar::percorso(&d.join("a.jpg"))).unwrap();
        vai(&ui, &s, 0);
        aspetta("Modifiche salvate");
        assert_eq!(letta(&d.join("a.jpg")).regolazioni.esposizione, 1.5);
        assert!(etichetta(&ui, "Avviso").is_none());
        ui.window().set_size(slint::LogicalSize::new(1440.0, 900.0));
        gira();
        assert_eq!(y_foto(&ui), y0);
    }

    #[test]
    fn una_ricetta_piu_nuova_resta_in_memoria_e_il_file_non_si_tocca() {
        let d = cartella_di_prova("piu-nuova", &["a.jpg", "b.jpg"]);
        let a = d.join("a.jpg");
        sidecar::salva(&a, &Ricetta::default()).unwrap();
        let file = sidecar::percorso(&a);
        let testo = std::fs::read_to_string(&file)
            .unwrap()
            .replace("Versione>2<", "Versione>9<")
            .replace("Versione=\"2\"", "Versione=\"9\"");
        std::fs::write(&file, &testo).unwrap();
        let (ui, s) = con_salvataggio(&d);
        let avviso = etichetta(&ui, "Avviso").expect("l'avviso");
        assert!(avviso.contains("versione più nuova"), "{avviso}");
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche salvate");
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche non salvate");
        vai(&ui, &s, 1);
        vai(&ui, &s, 0);
        assert_eq!(valore(&s, "Esposizione"), 0.5);
        chiudi(&ui);
        let conferma = etichetta(&ui, "Conferma").expect("la conferma");
        assert!(conferma.contains("versione più nuova"), "{conferma}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), testo);
    }

    /// Un file accanto che non si lascia leggere finché nessuno ci scrive: la scrittura resta appesa.
    #[cfg(unix)]
    #[test]
    fn un_disco_lento_non_blocca_la_chiusura() {
        let d = cartella_di_prova("disco-lento", &["a.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        s.attesa_chiusura.set(std::time::Duration::from_millis(300));
        let fifo = std::process::Command::new("mkfifo")
            .arg(sidecar::percorso(&d.join("a.jpg")))
            .status()
            .unwrap();
        assert!(fifo.success());
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        chiudi(&ui);
        assert!(ui.window().is_visible());
        let testo = etichetta(&ui, "Conferma").expect("la conferma");
        assert!(testo.contains("non è ancora finito"), "{testo}");
        assert_eq!(ui.get_stato_salvataggio(), "Salvataggio…");
    }

    #[test]
    fn un_file_illeggibile_conservato_in_copia_si_dice_nell_avviso() {
        let d = cartella_di_prova("conservato", &["a.jpg", "b.jpg"]);
        std::fs::write(sidecar::percorso(&d.join("a.jpg")), "<x:xmpmeta").unwrap();
        let (ui, s) = con_salvataggio(&d);
        let avviso = etichetta(&ui, "Avviso").expect("l'avviso");
        assert!(avviso.contains("conservato in copia"), "{avviso}");
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche salvate");
        vai(&ui, &s, 1);
        assert!(etichetta(&ui, "Avviso").is_none());
    }

    /// Aperta senza poter leggere il file, la modifica parte dai valori di partenza: se poi il file torna
    /// leggibile, scriverla butterebbe la ricetta che c'era.
    #[test]
    fn una_modifica_fatta_senza_leggere_il_file_non_lo_riscrive_mai() {
        let d = cartella_di_prova("mai-letto", &["a.jpg", "b.jpg"]);
        let a = d.join("a.jpg");
        blocca(&a);
        let (ui, s) = con_salvataggio(&d);
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        vai(&ui, &s, 1);
        std::fs::remove_dir(sidecar::percorso(&a)).unwrap();
        let mut c_era = Ricetta::default();
        c_era.regolazioni.ombre = 40.0;
        sidecar::salva(&a, &c_era).unwrap();
        vai(&ui, &s, 0);
        imposta(&ui, &s.modelli, "Esposizione", 1.0);
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche non salvate");
        chiudi(&ui);
        assert!(etichetta(&ui, "Conferma").is_some());
        assert_eq!(letta(&a), c_era);
    }

    #[test]
    fn le_catture_non_scrivono_e_non_avvisano() {
        let d = cartella_di_prova("cattura", &["a.jpg"]);
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let motore = Sviluppo::motore().unwrap();
        let aperta = apri_foto(d.join("a.jpg"), motore.clone(), false).unwrap();
        let s = Sessione::nuova(&ui, Some(aperta), None, Some(motore), false);
        ui.show().unwrap();
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        chiudi(&ui);
        assert!(!ui.window().is_visible());
        assert!(!sidecar::percorso(&d.join("a.jpg")).exists());
    }

    #[test]
    fn le_catture_leggono_senza_toccare_il_file_accanto() {
        let d = cartella_di_prova("cattura-rotta", &["a.jpg", "b.jpg"]);
        let (a, b) = (d.join("a.jpg"), d.join("b.jpg"));
        std::fs::write(sidecar::percorso(&a), "<x:xmpmeta").unwrap();
        sidecar::salva(&b, &una_ricetta(40.0)).unwrap();
        let t = std::fs::read_to_string(sidecar::percorso(&b))
            .unwrap()
            .replace("Versione>2<", "Versione>9<")
            .replace("Versione=\"2\"", "Versione=\"9\"");
        std::fs::write(sidecar::percorso(&b), &t).unwrap();
        init_no_event_loop();
        let motore = Sviluppo::motore().unwrap();
        for (foto, ombre) in [(&a, 0.0), (&b, 40.0)] {
            let ui = Finestra::new().unwrap();
            let aperta = apri_foto(foto.clone(), motore.clone(), false).unwrap();
            let s = Sessione::nuova(&ui, Some(aperta), None, Some(motore.clone()), false);
            ui.show().unwrap();
            gira();
            assert_eq!(valore(&s, "Ombre"), ombre);
            assert_eq!(avviso(&ui), "");
        }
        assert_eq!(std::fs::read(sidecar::percorso(&a)).unwrap(), b"<x:xmpmeta");
        assert_eq!(std::fs::read_to_string(sidecar::percorso(&b)).unwrap(), t);
    }

    // --- dopo la prima revisione ---

    fn copie(d: &Path, parola: &str) -> Vec<PathBuf> {
        let mut c: Vec<_> = std::fs::read_dir(d)
            .unwrap()
            .flatten()
            .map(|v| v.path())
            .filter(|p| p.to_string_lossy().contains(&format!(".xmp.{parola}-")))
            .collect();
        c.sort();
        c
    }

    fn avviso(ui: &Finestra) -> String {
        etichetta(ui, "Avviso").unwrap_or_default()
    }

    /// Manda in fila senza aspettare i due secondi, e aspetta l'esito.
    fn scrivi_subito(s: &Rc<Sessione>, foto: &Path) {
        s.salvataggio.stop();
        s.spedisci(foto);
        attendi_scritture(s);
        gira();
    }

    fn una_ricetta(ombre: f32) -> Ricetta {
        let mut r = Ricetta::default();
        r.regolazioni.ombre = ombre;
        r
    }

    #[test]
    fn la_stessa_cartella_con_un_altro_nome_e_la_stessa_foto() {
        let d = cartella_di_prova("due-nomi", &["a.jpg"]);
        std::fs::create_dir(d.join("sotto")).unwrap();
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let motore = Sviluppo::motore().unwrap();
        let elenco = cartella::apri(&d.join("sotto/..")).unwrap();
        let aperta = apri_foto(elenco.foto[0].clone(), motore.clone(), true).unwrap();
        let s = Sessione::nuova(&ui, Some(aperta), Some(elenco), Some(motore), true);
        ui.show().unwrap();
        gira();
        ritaglio_aperto(&ui, &s);
        s.apri_cartella(d.clone()); // come dal dialogo: senza `..`
        attendi_cartella(&s);
        attendi_scritture(&s);
        assert!(s.ritaglio.borrow().applicato.is_some(), "in finestra");
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        chiudi(&ui);
        assert!(letta(&d.join("a.jpg")).ritaglio.is_some(), "su disco");
    }

    #[test]
    fn un_file_cambiato_da_fuori_si_conserva_in_copia_prima_di_riscriverlo() {
        let d = cartella_di_prova("cambiato", &["a.jpg", "b.jpg"]);
        let a = d.join("a.jpg");
        let file = sidecar::percorso(&a);
        let (ui, s) = con_salvataggio(&d);
        blocca(&a);
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        vai(&ui, &s, 1);
        attendi_scritture(&s);
        // al posto del blocco arriva la ricetta di un altro computer
        std::fs::remove_dir(&file).unwrap();
        sidecar::salva(&a, &una_ricetta(40.0)).unwrap();
        let trovato = std::fs::read(&file).unwrap();
        vai(&ui, &s, 0); // si riprova
        attendi_scritture(&s);
        gira();
        assert_eq!(letta(&a).regolazioni.esposizione, 0.5);
        let c = copie(&d, "precedente");
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!(std::fs::read(&c[0]).unwrap(), trovato);
        assert!(
            avviso(&ui).contains("conservato in copia"),
            "{}",
            avviso(&ui)
        );

        // cambiato mentre la foto è aperta, rispetto all'ultima scritta da noi
        sidecar::salva(&a, &una_ricetta(10.0)).unwrap();
        imposta(&ui, &s.modelli, "Esposizione", 1.0);
        scrivi_subito(&s, &a);
        assert_eq!(copie(&d, "precedente").len(), 2);

        // un altro programma tocca il file senza cambiare la nostra ricetta: niente copie
        let t = std::fs::read_to_string(&file).unwrap();
        let toccato = t.replacen(
            "rdf:about=\"\"",
            "rdf:about=\"\" xmlns:darktable=\"http://darktable.sf.net/\" darktable:history_end=\"3\"",
            1,
        );
        assert_ne!(t, toccato);
        std::fs::write(&file, toccato).unwrap();
        imposta(&ui, &s.modelli, "Esposizione", 1.5);
        scrivi_subito(&s, &a);
        assert_eq!(copie(&d, "precedente").len(), 2);
        assert!(
            std::fs::read_to_string(&file)
                .unwrap()
                .contains("history_end")
        );
    }

    #[test]
    fn un_apertura_superata_non_perde_l_avviso_del_file_conservato() {
        let d = cartella_di_prova("superata", &["a.jpg", "b.jpg", "c.jpg"]);
        std::fs::write(sidecar::percorso(&d.join("b.jpg")), "<x:xmpmeta").unwrap();
        let (ui, s) = con_salvataggio(&d);
        ui.invoke_apri_foto(1);
        ui.invoke_apri_foto(2);
        attendi(&s);
        gira();
        assert_eq!(ui.get_nome_file(), "c.jpg");
        assert_eq!(avviso(&ui), "");
        vai(&ui, &s, 1);
        assert!(
            avviso(&ui).contains("conservato in copia"),
            "{}",
            avviso(&ui)
        );
    }

    #[test]
    fn una_cartella_superata_non_perde_l_avviso_del_file_conservato() {
        let d = cartella_di_prova("superata-da", &["a.jpg"]);
        let x = cartella_di_prova("superata-x", &["b.jpg"]);
        let y = cartella_di_prova("superata-y", &["c.jpg"]);
        let rotto = sidecar::percorso(&x.join("b.jpg"));
        std::fs::write(&rotto, "<x:xmpmeta").unwrap();
        let (ui, s) = con_salvataggio(&d);
        s.apri_cartella(x.clone());
        s.apri_cartella(y);
        attendi_cartella(&s);
        let limite = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while rotto.exists() {
            assert!(std::time::Instant::now() < limite);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        gira();
        assert_eq!(avviso(&ui), "");
        s.apri_cartella(x);
        attendi_cartella(&s);
        gira();
        assert!(
            avviso(&ui).contains("conservato in copia"),
            "{}",
            avviso(&ui)
        );
    }

    #[test]
    fn un_file_rotto_da_fuori_si_riscrive_da_quello_che_c_e_in_memoria() {
        let d = cartella_di_prova("rotto-fuori", &["a.jpg", "b.jpg"]);
        let a = d.join("a.jpg");
        let (ui, s) = con_salvataggio(&d);
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        vai(&ui, &s, 1);
        attendi_scritture(&s);
        std::fs::write(sidecar::percorso(&a), "<x:xmpmeta").unwrap();
        vai(&ui, &s, 0);
        attendi_scritture(&s);
        gira();
        assert_eq!(valore(&s, "Esposizione"), 0.5);
        assert_eq!(letta(&a).regolazioni.esposizione, 0.5);
        assert!(avviso(&ui).contains("in memoria"), "{}", avviso(&ui));
        assert_eq!(copie(&d, "illeggibile").len(), 1);
        s.annulla();
        assert_eq!(valore(&s, "Esposizione"), 0.0);
    }

    #[test]
    fn tornati_alla_ricetta_di_apertura_non_c_e_niente_in_sospeso() {
        // file di una versione più nuova: non si scrive, e annullando non resta niente da perdere
        let d = cartella_di_prova("torna-nuova", &["a.jpg"]);
        let file = sidecar::percorso(&d.join("a.jpg"));
        sidecar::salva(&d.join("a.jpg"), &Ricetta::default()).unwrap();
        let t = std::fs::read_to_string(&file)
            .unwrap()
            .replace("Versione>2<", "Versione>9<")
            .replace("Versione=\"2\"", "Versione=\"9\"");
        std::fs::write(&file, &t).unwrap();
        let (ui, s) = con_salvataggio(&d);
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        s.annulla();
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche salvate");
        s.ripeti();
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche non salvate");
        imposta(&ui, &s.modelli, "Esposizione", 0.0);
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche salvate");
        chiudi(&ui);
        assert!(!ui.window().is_visible());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), t);
    }

    /// Una scrittura fallita, poi annullata: il file contiene già quella ricetta.
    #[test]
    fn annullata_una_scrittura_fallita_non_c_e_niente_in_sospeso() {
        let d = cartella_di_prova("torna-fallita", &["a.jpg"]);
        let a = d.join("a.jpg");
        let (ui, s) = con_salvataggio(&d);
        blocca(&a);
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        scrivi_subito(&s, &a);
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche non salvate");
        s.annulla();
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche salvate");
        assert!(!s.salvataggio.running());
        chiudi(&ui);
        assert!(!ui.window().is_visible());
    }

    #[cfg(unix)]
    #[test]
    fn la_conferma_si_toglie_se_intanto_tutto_e_scritto() {
        let d = cartella_di_prova("disco-sveglio", &["a.jpg"]);
        let a = d.join("a.jpg");
        let (ui, s) = con_salvataggio(&d);
        s.attesa_chiusura.set(std::time::Duration::from_millis(300));
        let fifo = std::process::Command::new("mkfifo")
            .arg(sidecar::percorso(&a))
            .status()
            .unwrap();
        assert!(fifo.success());
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        chiudi(&ui);
        assert!(etichetta(&ui, "Conferma").is_some());
        // il disco si sveglia
        std::fs::write(
            sidecar::percorso(&a),
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>",
        )
        .unwrap();
        attendi_scritture(&s);
        gira();
        assert!(etichetta(&ui, "Conferma").is_none());
        assert!(
            !ui.window().is_visible(),
            "si chiude, com'era stato chiesto"
        );
        assert_eq!(letta(&a).regolazioni.esposizione, 0.5);
    }

    /// Un clic in mezzo al riquadro, il gesto che gli dà il fuoco.
    fn clic(ui: &Finestra, nome: &str) {
        let e = cursore(ui, nome);
        let (p, m) = (e.absolute_position(), e.size());
        let centro = (p.x + m.width / 2.0, p.y + m.height / 2.0);
        trascina_puntatore(ui, centro, centro);
        gira();
    }

    /// Clic vero su «Esposizione», poi Tab due volte: i pannelli spariscono e tornano.
    fn clic_su_un_cursore_e_due_tab(ui: &Finestra) {
        use slint::platform::Key;
        let e = cursore(ui, "Esposizione");
        let (p, m) = (e.absolute_position(), e.size());
        let punto = (p.x + m.width * 0.6, p.y + 28.0);
        trascina_puntatore(ui, punto, punto);
        gira();
        assert_eq!(
            cursore(ui, "Esposizione").accessible_value().unwrap(),
            "+1,00"
        );
        premi(ui, Key::Tab);
        assert!(ui.get_alterna(), "il primo Tab nasconde");
        premi(ui, Key::Tab);
        assert!(!ui.get_alterna(), "il secondo Tab rimostra");
    }

    #[test]
    fn dopo_un_cursore_tab_non_va_perso() {
        let d = cartella_di_prova("tab-cursore", &["a.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        clic_su_un_cursore_e_due_tab(&ui);
        con_tasti(&ui, true, false, "z");
        assert_eq!(valore(&s, "Esposizione"), 0.0, "Ctrl+Z dopo i due Tab");
    }

    #[test]
    fn dopo_un_cursore_tab_non_va_perso_nemmeno_in_ritaglia() {
        use slint::platform::Key;
        let d = cartella_di_prova("tab-cursore-ritaglio", &["a.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        ritaglio_aperto(&ui, &s);
        clic_su_un_cursore_e_due_tab(&ui);
        premi(&ui, Key::Escape);
        assert_eq!(ui.get_strumento(), 0, "Esc dopo i due Tab");
        con_tasti(&ui, true, false, "z");
        assert_eq!(valore(&s, "Esposizione"), 0.0, "Ctrl+Z dopo Esc");
    }

    /// Tab non nasconde Ritaglia: il fuoco sul riquadro o sull'angolo resta dov'è.
    #[test]
    fn in_ritaglia_tab_lascia_il_fuoco_al_riquadro_e_all_angolo() {
        use slint::platform::Key;
        let d = cartella_di_prova("tab-riquadro", &["a.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        ritaglio_aperto(&ui, &s);
        let g = ui.global::<Ritagliatore>();
        clic(&ui, "Riquadro di ritaglio");
        let x = g.get_cx();
        premi(&ui, Key::Tab);
        premi(&ui, Key::LeftArrow);
        assert!(g.get_cx() < x, "la freccia sposta ancora il riquadro");
        premi(&ui, Key::Tab);
        assert!(!ui.get_alterna());
        clic(&ui, "Angolo");
        let gradi = g.get_angolo().valore;
        premi(&ui, Key::Tab);
        premi(&ui, Key::RightArrow);
        assert!(
            g.get_angolo().valore > gradi,
            "la freccia muove ancora l'angolo"
        );
    }

    #[test]
    fn dopo_un_clic_sul_riquadro_la_tastiera_risponde_ancora() {
        use slint::platform::Key;
        let d = cartella_di_prova("fuoco", &["a.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        blocca(&d.join("a.jpg"));
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        ritaglio_aperto(&ui, &s);
        clic(&ui, "Riquadro di ritaglio");
        premi(&ui, Key::Escape);
        assert_eq!(ui.get_strumento(), 0);
        con_tasti(&ui, true, false, "z");
        assert_eq!(valore(&s, "Esposizione"), 0.0, "Ctrl+Z dopo Esc");
        s.ripeti();
        ritaglio_aperto(&ui, &s);
        clic(&ui, "Riquadro di ritaglio");
        chiudi(&ui);
        assert!(etichetta(&ui, "Conferma").is_some());
        premi(&ui, Key::Escape);
        assert!(etichetta(&ui, "Conferma").is_none(), "Esc sul foglio");
    }

    #[test]
    fn la_conferma_si_usa_tutta_da_tastiera() {
        use slint::platform::Key;
        let d = cartella_di_prova("tastiera", &["a.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        blocca(&d.join("a.jpg"));
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        let aperta = |ui: &Finestra| etichetta(ui, "Conferma").is_some();
        let spazio = |ui: &Finestra| {
            con_tasti(ui, false, false, " ");
            gira();
        };
        // all'apertura è scelto «Annulla»
        chiudi(&ui);
        spazio(&ui);
        assert!(!aperta(&ui) && ui.window().is_visible());
        // Tab due volte: di nuovo «Annulla»
        chiudi(&ui);
        premi(&ui, Key::Tab);
        premi(&ui, Key::Tab);
        premi(&ui, Key::Return);
        assert!(!aperta(&ui) && ui.window().is_visible());
        // riaperta riparte da «Annulla», anche se prima la scelta era l'altra
        chiudi(&ui);
        premi(&ui, Key::Tab);
        premi(&ui, Key::Escape);
        chiudi(&ui);
        spazio(&ui);
        assert!(!aperta(&ui) && ui.window().is_visible());
        chiudi(&ui);
        premi(&ui, Key::LeftArrow);
        spazio(&ui);
        assert!(!ui.window().is_visible(), "«Chiudi senza salvare»");
    }

    #[test]
    fn chiudendo_con_il_menu_aperto_il_menu_si_chiude() {
        use slint::platform::Key;
        let d = cartella_di_prova("menu", &["a.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        blocca(&d.join("a.jpg"));
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        ritaglio_aperto(&ui, &s);
        clic(&ui, "Rapporto");
        let voce = || ElementHandle::find_by_accessible_label(&ui, "16 : 9").next();
        assert!(voce().is_some(), "il menu è aperto");
        chiudi(&ui);
        gira();
        assert!(voce().is_none(), "il menu è chiuso");
        premi(&ui, Key::Escape);
        assert!(etichetta(&ui, "Conferma").is_none(), "basta un Esc");
    }

    #[test]
    fn sotto_il_foglio_la_foto_non_cambia() {
        use slint::LogicalPosition;
        use slint::platform::{PointerEventButton, WindowEvent};
        let d = cartella_di_prova("sotto", &["a.jpg", "b.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        blocca(&d.join("a.jpg"));
        // un trascinamento già in corso quando arriva la richiesta di chiusura
        let e = cursore(&ui, "Esposizione");
        let (p, m) = (e.absolute_position(), e.size());
        let a = |x: f32| LogicalPosition::new(p.x + m.width * x, p.y + 28.0);
        let w = ui.window();
        w.dispatch_event(WindowEvent::PointerMoved { position: a(0.6) });
        w.dispatch_event(WindowEvent::PointerPressed {
            position: a(0.6),
            button: PointerEventButton::Left,
        });
        gira();
        let premuto = valore(&s, "Esposizione");
        assert!(premuto > 0.0);
        chiudi(&ui);
        w.dispatch_event(WindowEvent::PointerMoved { position: a(0.95) });
        w.dispatch_event(WindowEvent::PointerReleased {
            position: a(0.95),
            button: PointerEventButton::Left,
        });
        gira();
        assert_eq!(valore(&s, "Esposizione"), premuto, "trascinamento");
        // le azioni di accessibilità e le altre vie
        cursore(&ui, "Esposizione").invoke_accessible_increment_action();
        assert_eq!(valore(&s, "Esposizione"), premuto, "lettore di schermo");
        s.annulla();
        assert_eq!(valore(&s, "Esposizione"), premuto, "annulla");
        ui.invoke_apri_foto(1);
        assert!(s.in_arrivo.borrow().is_none(), "apri foto");
        s.apri_cartella(d.clone());
        assert!(s.cartella_in_arrivo.borrow().is_none(), "apri cartella");
    }

    #[test]
    fn foto_non_apribile_non_la_copre_la_scrittura_che_finisce() {
        let d = cartella_di_prova("rotta", &["a.jpg"]);
        std::fs::write(d.join("b.jpg"), b"x").unwrap();
        let (ui, s) = con_salvataggio(&d);
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        vai(&ui, &s, 1);
        assert_eq!(ui.get_stato_salvataggio(), "Foto non apribile");
        scrivi_subito(&s, &d.join("a.jpg"));
        assert_eq!(ui.get_stato_salvataggio(), "Foto non apribile");
        // alla modifica successiva lo stato torna a parlare del salvataggio
        imposta(&ui, &s.modelli, "Esposizione", 1.0);
        scrivi_subito(&s, &d.join("a.jpg"));
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche salvate");
    }

    /// `n` copie di una foto piccola d'esempio, «00.jpg», «01.jpg»…: la prima che si apre è `apri`.
    fn tante_foto(nome: &str, n: usize, apri: usize) -> (Finestra, Rc<Sessione>) {
        let d = std::env::temp_dir().join(format!("dodgeburn-app-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for i in 0..n {
            std::fs::copy(dati::demo("s177.jpg"), d.join(format!("{i:02}.jpg"))).unwrap();
        }
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let elenco = cartella::apri(&d.join(format!("{apri:02}.jpg"))).unwrap();
        let motore = Sviluppo::motore().unwrap();
        let aperta =
            apri_foto(elenco.foto[elenco.corrente].clone(), motore.clone(), false).unwrap();
        let s = Sessione::nuova(&ui, Some(aperta), Some(elenco), Some(motore), false);
        ui.window().set_size(slint::LogicalSize::new(1440.0, 900.0));
        ui.show().unwrap();
        gira();
        (ui, s)
    }

    /// Dove sta la casella della foto `i`: (sinistra, destra, centro in altezza). Le caselle fuori dalla striscia
    /// non si trovano.
    fn casella(ui: &Finestra, i: usize) -> (f32, f32, f32) {
        // il nome del file sta anche nella barra: la casella è quella larga quanto una miniatura
        let e = ElementHandle::find_by_accessible_label(ui, &format!("{i:02}.jpg"))
            .find(|e| e.size().width == 90.0)
            .unwrap_or_else(|| panic!("la casella {i} non è in vista"));
        let (p, d) = (e.absolute_position(), e.size());
        (p.x, p.x + d.width, p.y + d.height / 2.0)
    }

    fn estremi_striscia(ui: &Finestra) -> (f32, f32) {
        let e = cursore(ui, "Foto della cartella");
        (
            e.absolute_position().x,
            e.absolute_position().x + e.size().width,
        )
    }

    /// Le sfumature presenti ai bordi della striscia: (a sinistra, a destra).
    fn sfumature(ui: &Finestra) -> (bool, bool) {
        let c = |id: &str| ElementHandle::find_by_element_id(ui, id).next().is_some();
        (
            c("Finestra::sfumatura-sinistra"),
            c("Finestra::sfumatura-destra"),
        )
    }

    fn rotella(ui: &Finestra, dove: (f32, f32), dx: f32, dy: f32) {
        use slint::platform::WindowEvent;
        let position = slint::LogicalPosition::new(dove.0, dove.1);
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x: dx,
            delta_y: dy,
        });
        // lo scorrimento della rotella è una breve animazione
        for _ in 0..20 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
        }
    }

    /// Preme in `da`, aspetta `ms` e rilascia lì.
    fn clic_lungo(ui: &Finestra, da: (f32, f32), ms: u64) {
        use slint::platform::{PointerEventButton, WindowEvent};
        let position = slint::LogicalPosition::new(da.0, da.1);
        let button = PointerEventButton::Left;
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        ui.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
        ui.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1));
    }

    #[test]
    fn la_striscia_tiene_in_vista_la_foto_scelta() {
        let (ui, s) = tante_foto("vista", 16, 13);
        let intera = |i: usize| {
            let (sx, dx) = estremi_striscia(&ui);
            let (a, b, _) = casella(&ui, i);
            // con l'anello di selezione, 2 px per lato
            assert!(
                a - 2.0 >= sx && b + 2.0 <= dx,
                "la foto {i} ({a}..{b}) non sta intera nella striscia ({sx}..{dx})"
            );
        };
        intera(13);
        assert_eq!(sfumature(&ui), (true, true));
        vai(&ui, &s, 0);
        intera(0);
        assert_eq!(sfumature(&ui), (false, true), "all'inizio");
        vai(&ui, &s, 15);
        intera(15);
        assert_eq!(sfumature(&ui), (true, false), "in fondo");
        // stringendo la finestra la scelta resta in vista
        ui.window().set_size(slint::LogicalSize::new(800.0, 700.0));
        gira();
        intera(15);
        vai(&ui, &s, 8);
        intera(8);
        // un'altra cartella, con poche foto: si riparte dall'inizio, senza sfumature
        let altra = cartella_di_prova("vista-poche", &["x.jpg", "y.jpg"]);
        s.apri_cartella(altra);
        attendi_cartella(&s);
        gira();
        assert_eq!(sfumature(&ui), (false, false));
        let (sx, _) = estremi_striscia(&ui);
        let x = cursore(&ui, "y.jpg").absolute_position().x;
        assert!(x > sx, "la seconda casella è in vista: {x}");
    }

    #[test]
    fn la_striscia_scorre_con_rotella_trackpad_e_trascinamento() {
        let (ui, s) = tante_foto("scorre", 16, 0);
        let (sx, dx) = estremi_striscia(&ui);
        let y = casella(&ui, 0).2;
        let mezzo = ((sx + dx) / 2.0, y);
        let prima = casella(&ui, 0).0;
        let x0 = casella(&ui, 5).0;

        rotella(&ui, mezzo, 0.0, -300.0);
        let x1 = casella(&ui, 5).0;
        assert!(
            (x0 - x1 - 300.0).abs() < 1.0,
            "rotella verticale: {x0} {x1}"
        );
        rotella(&ui, mezzo, -100.0, 0.0);
        let x2 = casella(&ui, 5).0;
        assert!(x2 < x1 - 50.0, "scorrimento orizzontale: {x1} {x2}");
        // non si va oltre i due capi
        rotella(&ui, mezzo, 0.0, -10000.0);
        let (_, fine, _) = casella(&ui, 15);
        assert!(
            (dx - fine - 12.0).abs() < 1.0,
            "in fondo: {fine} contro {dx}"
        );
        rotella(&ui, mezzo, 0.0, 10000.0);
        assert!((casella(&ui, 0).0 - prima).abs() < 1.0, "in cima");

        // il trascinamento scorre e non apre la foto da cui si è partiti
        let (a, _, _) = casella(&ui, 5);
        trascina_puntatore(&ui, (a + 45.0, y), (a + 45.0 - 200.0, y));
        for _ in 0..30 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
        }
        assert!(casella(&ui, 5).0 < a - 100.0, "trascinamento");
        assert!(s.in_arrivo.borrow().is_none(), "nessuna foto aperta");
        assert_eq!(ui.get_nome_file(), "00.jpg");
    }

    #[test]
    fn un_clic_breve_su_una_miniatura_apre_la_foto() {
        let (ui, s) = tante_foto("breve", 12, 0);
        for (i, ms) in [(1, 0), (2, 50), (3, 90), (4, 150)] {
            let (a, _, y) = casella(&ui, i);
            clic_lungo(&ui, (a + 45.0, y), ms);
            attendi(&s);
            gira();
            assert_eq!(ui.get_nome_file(), format!("{i:02}.jpg"), "clic di {ms} ms");
        }
    }

    #[test]
    fn pagsu_e_paggiu_aprono_la_foto_precedente_e_successiva() {
        use slint::platform::Key;
        let (ui, s) = tante_foto("pagine", 4, 0);
        let premi_e_attendi = |tasto| {
            premi(&ui, tasto);
            attendi(&s);
            gira();
            ui.get_nome_file().to_string()
        };
        assert_eq!(premi_e_attendi(Key::PageDown), "01.jpg");
        assert_eq!(premi_e_attendi(Key::PageUp), "00.jpg");
        assert_eq!(premi_e_attendi(Key::PageUp), "00.jpg", "al primo capo");
        // due volte di fila: si parte da quella che si sta aprendo
        premi(&ui, Key::PageDown);
        premi(&ui, Key::PageDown);
        attendi(&s);
        assert_eq!(ui.get_nome_file(), "02.jpg");
        premi(&ui, Key::PageDown);
        premi(&ui, Key::PageDown);
        premi(&ui, Key::PageDown);
        attendi(&s);
        assert_eq!(ui.get_nome_file(), "03.jpg", "all'ultimo capo");
        // con un cursore a fuoco: il clic sulla sua traccia glielo dà
        let e = cursore(&ui, "Esposizione");
        let p = e.absolute_position();
        clic_lungo(&ui, (p.x + e.size().width / 2.0, p.y + 28.0), 150);
        assert_eq!(premi_e_attendi(Key::PageUp), "02.jpg", "cursore a fuoco");
        // con il riquadro di Ritaglia a fuoco
        ui.set_strumento(1);
        s.strumento_scelto(1);
        gira();
        let (x, y, w, h) = riquadro(&ui);
        clic_lungo(&ui, (x + w / 2.0, y + h / 2.0), 10);
        assert_eq!(premi_e_attendi(Key::PageUp), "01.jpg", "riquadro a fuoco");
        assert_eq!(premi_e_attendi(Key::PageUp), "00.jpg", "e di nuovo");
    }

    #[test]
    fn con_una_foto_vera_resta_solo_il_livello_di_base() {
        let (ui, s) = tante_foto("base", 3, 0);
        let livelli = || {
            ui.get_livelli()
                .iter()
                .map(|l| {
                    (
                        l.nome.to_string(),
                        l.sotto.to_string(),
                        l.tipo,
                        l.selezionato,
                    )
                })
                .collect::<Vec<_>>()
        };
        let base = |file: &str| vec![("Sviluppo".to_string(), file.to_string(), 2, true)];
        assert_eq!(livelli(), base("00.jpg"));
        vai(&ui, &s, 1);
        assert_eq!(livelli(), base("01.jpg"));
        // la miniatura arriva dopo: è quella della foto in finestra, non di un'altra
        let lato = || ui.get_livelli().row_data(0).unwrap().miniatura.size().width;
        let prova =
            |l| slint::Image::from_rgb8(slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(l, l));
        miniatura_arrivata(&ui, 2, prova(3));
        assert_eq!(lato(), 0);
        miniatura_arrivata(&ui, 1, prova(5));
        assert_eq!(lato(), 5);
        // e tornando su una foto con la miniatura già fatta c'è subito
        vai(&ui, &s, 2);
        assert_eq!(lato(), 3);
    }

    #[test]
    fn i_comandi_senza_funzione_sono_spenti() {
        let ui = nuova();
        ui.window().set_size(slint::LogicalSize::new(1440.0, 900.0));
        gira();
        for nome in [
            "Aggiungi livello",
            "Ripara",
            "Mostra originale",
            "Esporta…",
            "Ripristina le regolazioni di questo livello",
            "Contagocce sul grigio",
            "Predefinito del bianco",
            "Metodo di fusione",
            "Zoom 52%",
            "Comprimi Bilanciamento del bianco",
            "Comprimi Luce",
            "Comprimi Colore",
        ] {
            assert_eq!(
                cursore(&ui, nome).accessible_enabled(),
                Some(false),
                "{nome}"
            );
        }
        for nome in ["Apri una cartella…", "Regola", "Ritaglia", "Annulla"] {
            assert_ne!(
                cursore(&ui, nome).accessible_enabled(),
                Some(false),
                "{nome}"
            );
        }
        let ripara = cursore(&ui, "Ripara");
        let (p, d) = (ripara.absolute_position(), ripara.size());
        clic_lungo(&ui, (p.x + d.width / 2.0, p.y + d.height / 2.0), 10);
        ripara.invoke_accessible_default_action();
        assert_eq!(ui.get_strumento(), 0, "Ripara non si sceglie");
        // nel cassetto il clic su «+» non arriva a ciò che sta sotto
        ui.window().set_size(slint::LogicalSize::new(1000.0, 760.0));
        ui.set_cassetto_aperto(true);
        for _ in 0..4 {
            gira();
        }
        let piu = cursore(&ui, "Aggiungi livello");
        let (p, d) = (piu.absolute_position(), piu.size());
        clic_lungo(&ui, (p.x + d.width / 2.0, p.y + d.height / 2.0), 10);
        assert!(ui.get_cassetto_aperto(), "il cassetto resta aperto");
    }

    #[test]
    fn con_una_foto_vera_lo_zoom_non_si_mostra() {
        let (ui, _s) = tante_foto("zoom", 2, 0);
        assert!(
            ElementHandle::find_by_accessible_label(&ui, "Zoom 52%")
                .next()
                .is_none()
        );
    }

    #[test]
    fn i_menu_a_comparsa_sono_alti_una_riga() {
        let (ui, _s) = con_ritaglio();
        for nome in ["Metodo di fusione", "Predefinito del bianco", "Rapporto"] {
            assert_eq!(cursore(&ui, nome).size().height, 28.0, "{nome}");
        }
    }

    #[test]
    fn un_clic_breve_sulla_traccia_vale_anche_se_il_pannello_scorre() {
        let ui = nuova();
        for altezza in [760.0, 900.0] {
            ui.window()
                .set_size(slint::LogicalSize::new(1440.0, altezza));
            gira();
            assert_eq!(
                ui.get_corsa_regolazioni() > 0.0,
                altezza == 760.0,
                "a {altezza} px"
            );
            let valore = || cursore(&ui, "Esposizione").accessible_value().unwrap();
            let e = cursore(&ui, "Esposizione");
            let (p, d) = (e.absolute_position(), e.size());
            let traccia = |parte: f32| (p.x + d.width * parte, p.y + 28.0);
            for (ms, parte, atteso) in [
                (0, 0.6, "+1,00"),
                (50, 0.7, "+2,00"),
                (90, 0.8, "+3,00"),
                (150, 0.9, "+4,00"),
            ] {
                // ben oltre l'intervallo del doppio clic
                i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(2));
                clic_lungo(&ui, traccia(parte), ms);
                assert_eq!(valore(), atteso, "clic di {ms} ms a {altezza} px");
            }
            // doppio clic: torna al valore di partenza
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(2));
            clic_lungo(&ui, traccia(0.8), 40);
            clic_lungo(&ui, traccia(0.8), 40);
            assert_eq!(valore(), "0", "doppio clic a {altezza} px");
            // trascinamento orizzontale, dopo un momento fermi
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(2));
            use slint::platform::{PointerEventButton, WindowEvent};
            let button = PointerEventButton::Left;
            let pos = |q: (f32, f32)| slint::LogicalPosition::new(q.0, q.1);
            let w = ui.window();
            w.dispatch_event(WindowEvent::PointerMoved {
                position: pos(traccia(0.5)),
            });
            w.dispatch_event(WindowEvent::PointerPressed {
                position: pos(traccia(0.5)),
                button,
            });
            gira();
            w.dispatch_event(WindowEvent::PointerMoved {
                position: pos(traccia(0.9)),
            });
            w.dispatch_event(WindowEvent::PointerReleased {
                position: pos(traccia(0.9)),
                button,
            });
            assert_eq!(valore(), "+4,00", "trascinamento a {altezza} px");
            // trascinamento verticale dalla traccia: scorre il pannello e il valore resta
            if altezza == 760.0 {
                i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(2));
                let (x, y) = traccia(0.2);
                trascina_puntatore(&ui, (x, y), (x, y - 60.0));
                for _ in 0..30 {
                    gira();
                }
                // a 760 px la corsa è di pochi pixel: si arriva in fondo
                let (scorso, corsa) =
                    (ui.get_scorrimento_regolazioni(), ui.get_corsa_regolazioni());
                assert!(
                    (scorso + corsa).abs() < 1.0,
                    "non scorre: {scorso} su {corsa}"
                );
                assert_eq!(valore(), "+4,00", "scorrendo il valore non cambia");
            }
        }
    }

    // --- dopo la seconda revisione ---

    /// Fa fallire la scrittura del temporaneo accanto a `foto`, lasciando leggibile il file accanto.
    fn occupa_temporaneo(foto: &Path) -> PathBuf {
        let nome = foto.file_name().unwrap().to_string_lossy();
        let t = foto.with_file_name(format!(".{nome}.xmp.{}.tmp", std::process::id()));
        std::fs::create_dir(&t).unwrap();
        t
    }

    /// Un XMP di un altro programma, senza il blocco di Dodgeburn.
    const DI_ALTRI: &str = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:darktable=\"http://darktable.sf.net/\" darktable:history_end=\"3\"/></rdf:RDF></x:xmpmeta>";

    fn piu_nuova(foto: &Path) -> String {
        sidecar::salva(foto, &Ricetta::default()).unwrap();
        let file = sidecar::percorso(foto);
        let testo = std::fs::read_to_string(&file)
            .unwrap()
            .replace("Versione>2<", "Versione>9<")
            .replace("Versione=\"2\"", "Versione=\"9\"");
        std::fs::write(&file, &testo).unwrap();
        testo
    }

    #[test]
    fn un_file_rotto_e_una_scrittura_fallita_restano_in_sospeso_anche_annullando() {
        let d = cartella_di_prova("rotto-fallita", &["a.jpg"]);
        let a = d.join("a.jpg");
        sidecar::salva(&a, &una_ricetta(40.0)).unwrap();
        let (ui, s) = con_salvataggio(&d);
        std::fs::write(sidecar::percorso(&a), "<x:xmpmeta").unwrap();
        let temp = occupa_temporaneo(&a);
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        scrivi_subito(&s, &a);
        s.annulla();
        // non è «salvata»: si riprova, e se la scrittura non riesce ancora lo si dice
        assert_ne!(ui.get_stato_salvataggio(), "Modifiche salvate");
        scrivi_subito(&s, &a);
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche non salvate");
        std::fs::remove_dir(temp).unwrap();
        chiudi(&ui);
        assert!(!ui.window().is_visible());
        assert_eq!(letta(&a), una_ricetta(40.0), "la chiusura ha riprovato");
    }

    #[test]
    fn tornando_su_una_foto_senza_il_suo_blocco_vale_la_memoria() {
        let d = cartella_di_prova("senza-blocco", &["a.jpg", "b.jpg"]);
        let (a, b) = (d.join("a.jpg"), d.join("b.jpg"));
        std::fs::write(sidecar::percorso(&b), DI_ALTRI).unwrap();
        let (ui, s) = con_salvataggio(&d);
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        vai(&ui, &s, 1);
        attendi_scritture(&s);
        // una foto mai toccata non riscrive il file di un altro programma
        vai(&ui, &s, 0);
        std::fs::write(sidecar::percorso(&a), DI_ALTRI).unwrap();
        vai(&ui, &s, 1);
        attendi_scritture(&s);
        assert_eq!(
            std::fs::read_to_string(sidecar::percorso(&b)).unwrap(),
            DI_ALTRI
        );
        vai(&ui, &s, 0);
        attendi_scritture(&s);
        gira();
        assert_eq!(valore(&s, "Esposizione"), 0.5);
        assert_eq!(letta(&a).regolazioni.esposizione, 0.5);
        let testo = std::fs::read_to_string(sidecar::percorso(&a)).unwrap();
        assert!(testo.contains("history_end"), "{testo}");
        s.annulla();
        assert_eq!(valore(&s, "Esposizione"), 0.0);
    }

    #[test]
    fn tornando_su_una_foto_che_non_si_legge_resta_la_memoria() {
        let d = cartella_di_prova("non-si-legge", &["a.jpg", "b.jpg"]);
        let a = d.join("a.jpg");
        let (ui, s) = con_salvataggio(&d);
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        vai(&ui, &s, 1);
        attendi_scritture(&s);
        std::fs::remove_file(sidecar::percorso(&a)).unwrap();
        blocca(&a);
        vai(&ui, &s, 0);
        assert_eq!(valore(&s, "Esposizione"), 0.5);
        assert!(
            avviso(&ui).contains("non si può leggere"),
            "{}",
            avviso(&ui)
        );
        s.annulla();
        assert_eq!(valore(&s, "Esposizione"), 0.0);
        s.ripeti();
        assert_eq!(valore(&s, "Esposizione"), 0.5);
        // non si scrive, nemmeno se intanto torna leggibile
        std::fs::remove_dir(sidecar::percorso(&a)).unwrap();
        imposta(&ui, &s.modelli, "Esposizione", 1.0);
        chiudi(&ui);
        assert!(!sidecar::percorso(&a).exists());
    }

    #[test]
    fn un_file_accanto_sparito_azzera_la_foto_e_annulla_la_riporta() {
        let d = cartella_di_prova("sparito", &["a.jpg", "b.jpg"]);
        let a = d.join("a.jpg");
        let (ui, s) = con_salvataggio(&d);
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        vai(&ui, &s, 1);
        attendi_scritture(&s);
        std::fs::remove_file(sidecar::percorso(&a)).unwrap();
        vai(&ui, &s, 0);
        assert_eq!(valore(&s, "Esposizione"), 0.0, "vale il disco");
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche salvate");
        assert!(!sidecar::percorso(&a).exists());
        s.annulla();
        assert_eq!(valore(&s, "Esposizione"), 0.5);
        chiudi(&ui);
        assert_eq!(letta(&a).regolazioni.esposizione, 0.5);
    }

    #[test]
    fn un_rifiuto_per_versione_piu_nuova_dice_il_motivo_vero() {
        let d = cartella_di_prova("rifiuto", &["a.jpg"]);
        let a = d.join("a.jpg");
        let (ui, s) = con_salvataggio(&d);
        let testo = piu_nuova(&a); // arriva mentre la foto è aperta
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        scrivi_subito(&s, &a);
        assert!(
            avviso(&ui).contains("versione più nuova"),
            "{}",
            avviso(&ui)
        );
        chiudi(&ui);
        let conferma = etichetta(&ui, "Conferma").expect("la conferma");
        assert!(conferma.contains("versione più nuova"), "{conferma}");
        assert_eq!(
            std::fs::read_to_string(sidecar::percorso(&a)).unwrap(),
            testo
        );
    }

    #[test]
    fn pagsu_e_paggiu_passano_oltre_una_foto_che_non_si_apre() {
        use slint::platform::Key;
        let d = cartella_di_prova("salta", &["a.jpg", "c.jpg"]);
        std::fs::write(d.join("b.jpg"), b"x").unwrap();
        let (ui, s) = con_salvataggio(&d);
        let premi_e_attendi = |tasto| {
            premi(&ui, tasto);
            attendi(&s);
            gira();
            ui.get_nome_file().to_string()
        };
        assert_eq!(premi_e_attendi(Key::PageDown), "a.jpg");
        assert_eq!(ui.get_stato_salvataggio(), "Foto non apribile");
        assert_eq!(premi_e_attendi(Key::PageDown), "c.jpg");
        assert_eq!(premi_e_attendi(Key::PageUp), "c.jpg");
        assert_eq!(premi_e_attendi(Key::PageUp), "a.jpg");
        // dopo un errore, tornare indietro di uno resta sulla foto in finestra
        assert_eq!(premi_e_attendi(Key::PageDown), "a.jpg");
        assert_eq!(premi_e_attendi(Key::PageUp), "a.jpg");
        assert_eq!(ui.get_stato_salvataggio(), "Modifiche salvate");
    }

    /// Trascina la striscia in fretta e rilascia: resta a scorrere per inerzia.
    fn lancia_striscia(ui: &Finestra, x: f32, y: f32) {
        use slint::platform::{PointerEventButton, WindowEvent};
        let w = ui.window();
        let button = PointerEventButton::Left;
        let pos = |x: f32| slint::LogicalPosition::new(x, y);
        let passa =
            |ms| i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
        w.dispatch_event(WindowEvent::PointerMoved { position: pos(x) });
        w.dispatch_event(WindowEvent::PointerPressed {
            position: pos(x),
            button,
        });
        for k in 1..=7 {
            passa(16);
            w.dispatch_event(WindowEvent::PointerMoved {
                position: pos(x - 50.0 * k as f32),
            });
        }
        w.dispatch_event(WindowEvent::PointerReleased {
            position: pos(x - 350.0),
            button,
        });
        passa(16);
    }

    #[test]
    fn l_inerzia_della_striscia_non_porta_via_la_foto_scelta() {
        use slint::platform::Key;
        let (ui, s) = tante_foto("inerzia", 40, 0);
        let (sx, dx) = estremi_striscia(&ui);
        let y = casella(&ui, 0).2;
        lancia_striscia(&ui, dx - 100.0, y);
        premi(&ui, Key::PageDown);
        attendi(&s);
        for _ in 0..30 {
            gira();
        }
        let (a, b, _) = casella(&ui, 1);
        assert!(a >= sx && b <= dx, "la 01 è fuori vista: {a}..{b}");
        // anche la rotella ferma l'inerzia
        lancia_striscia(&ui, dx - 100.0, y);
        rotella(&ui, ((sx + dx) / 2.0, y), 0.0, 10000.0);
        for _ in 0..30 {
            gira();
        }
        let a = casella(&ui, 0).0;
        assert!(
            (a - sx - 12.0).abs() < 2.0,
            "in cima e ferma: {a} contro {sx}"
        );
    }

    #[test]
    fn due_dita_sulla_striscia_seguono_il_gesto_anche_con_un_po_di_orizzontale() {
        use slint::platform::WindowEvent;
        let (ui, _s) = tante_foto("diagonale", 16, 0);
        let (sx, dx) = estremi_striscia(&ui);
        let position = slint::LogicalPosition::new((sx + dx) / 2.0, casella(&ui, 0).2);
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        let prima = casella(&ui, 5).0;
        for (delta_x, delta_y) in [
            (0.0, -1.0),
            (-1.0, -1.0),
            (-2.0, -20.0),
            (-2.0, -30.0),
            (-1.0, -30.0),
            (-1.0, -10.0),
        ] {
            ui.window().dispatch_event(WindowEvent::PointerScrolled {
                position,
                delta_x,
                delta_y,
            });
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(10));
        }
        for _ in 0..20 {
            gira();
        }
        let mossa = prima - casella(&ui, 5).0;
        assert!((mossa - 92.0).abs() < 1.0, "{mossa} px su 92");
    }

    #[test]
    fn un_trascinamento_cominciato_su_un_altra_foto_non_tocca_quella_nuova() {
        use slint::LogicalPosition;
        use slint::platform::{PointerEventButton, WindowEvent};
        let d = cartella_di_prova("presa", &["a.jpg", "b.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        let e = cursore(&ui, "Esposizione");
        let (p, m) = (e.absolute_position(), e.size());
        let a = |x: f32| LogicalPosition::new(p.x + m.width * x, p.y + 28.0);
        let button = PointerEventButton::Left;
        let w = ui.window();
        let premi = || {
            w.dispatch_event(WindowEvent::PointerMoved { position: a(0.6) });
            w.dispatch_event(WindowEvent::PointerPressed {
                position: a(0.6),
                button,
            });
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(1));
        };
        premi();
        assert!((valore(&s, "Esposizione") - 1.0).abs() < 1e-3);
        vai(&ui, &s, 1);
        for x in [0.61, 0.9] {
            w.dispatch_event(WindowEvent::PointerMoved { position: a(x) });
        }
        w.dispatch_event(WindowEvent::PointerReleased {
            position: a(0.9),
            button,
        });
        gira();
        assert_eq!(valore(&s, "Esposizione"), 0.0);
        assert!(!s.salvataggio.running());
        // il clic dopo vale di nuovo
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(2));
        premi();
        assert!((valore(&s, "Esposizione") - 1.0).abs() < 1e-3);
    }

    #[test]
    fn un_riquadro_tirato_mentre_cambia_la_foto_non_tocca_quella_nuova() {
        use slint::LogicalPosition;
        use slint::platform::{PointerEventButton, WindowEvent};
        let d = cartella_di_prova("presa-riquadro", &["a.jpg", "b.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        ritaglia::da_riga(&ui, &s, "");
        gira();
        let (x, y, _, _) = riquadro(&ui);
        let w = ui.window();
        let button = PointerEventButton::Left;
        let position = LogicalPosition::new(x, y);
        w.dispatch_event(WindowEvent::PointerMoved { position });
        w.dispatch_event(WindowEvent::PointerPressed { position, button });
        vai(&ui, &s, 1);
        let position = LogicalPosition::new(x + 60.0, y + 40.0);
        w.dispatch_event(WindowEvent::PointerMoved { position });
        w.dispatch_event(WindowEvent::PointerReleased { position, button });
        gira();
        assert!(s.ricetta().ritaglio.is_none() && !s.ritaglio.borrow().aperto());
        assert!(!sidecar::percorso(&d.join("b.jpg")).exists());
    }

    #[test]
    fn un_trascinamento_rapido_arriva_dove_sta_il_puntatore() {
        use slint::platform::{PointerEventButton, WindowEvent};
        let ui = nuova();
        for altezza in [760.0, 900.0] {
            ui.window()
                .set_size(slint::LogicalSize::new(1440.0, altezza));
            gira();
            let e = cursore(&ui, "Esposizione");
            let (p, d) = (e.absolute_position(), e.size());
            let pos = |x: f32| slint::LogicalPosition::new(p.x + d.width * x, p.y + 28.0);
            let button = PointerEventButton::Left;
            let w = ui.window();
            let passa = |ms| {
                i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms))
            };
            for fermo in [0, 300] {
                passa(2000);
                w.dispatch_event(WindowEvent::PointerMoved { position: pos(0.6) });
                w.dispatch_event(WindowEvent::PointerPressed {
                    position: pos(0.6),
                    button,
                });
                for x in [0.7, 0.8, 0.9] {
                    passa(29);
                    w.dispatch_event(WindowEvent::PointerMoved { position: pos(x) });
                }
                passa(fermo);
                w.dispatch_event(WindowEvent::PointerReleased {
                    position: pos(0.9),
                    button,
                });
                passa(200);
                assert_eq!(
                    cursore(&ui, "Esposizione").accessible_value().unwrap(),
                    "+4,00",
                    "a {altezza} px, {fermo} ms fermi"
                );
            }
        }
    }

    /// Un'apertura già partita il cui risultato è pronto, come se il thread avesse appena finito.
    fn apertura_pronta(s: &Sessione, i: usize) {
        let foto = s.raccolta.borrow().foto[i].clone();
        let motore = s.motore.borrow().clone().unwrap();
        let (invia, ricevi) = std::sync::mpsc::channel();
        invia.send(apri_foto(foto, motore, true)).unwrap();
        s.voluta.set(Some(i));
        *s.in_arrivo.borrow_mut() = Some((i, ricevi));
    }

    #[test]
    fn con_la_conferma_aperta_una_foto_gia_partita_aspetta() {
        let d = cartella_di_prova("in-volo", &["a.jpg", "b.jpg"]);
        let altra = cartella_di_prova("in-volo-altra", &["x.jpg"]);
        let (ui, s) = con_salvataggio(&d);
        blocca(&d.join("a.jpg"));
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        chiudi(&ui);
        apertura_pronta(&s, 1);
        s.foto_arrivata();
        assert_eq!(ui.get_nome_file(), "a.jpg", "foto sotto il foglio");
        let (invia, ricevi) = std::sync::mpsc::channel();
        let motore = s.motore.borrow().clone();
        invia
            .send(apri_nuova_cartella(&altra, motore, true))
            .unwrap();
        *s.cartella_in_arrivo.borrow_mut() = Some(ricevi);
        s.cartella_arrivata();
        assert_eq!(ui.get_nome_file(), "a.jpg", "cartella sotto il foglio");
        // con «Annulla» quello che aspettava entra
        pulsante(&ui, "Annulla").invoke_accessible_default_action();
        gira();
        s.foto_arrivata();
        assert_eq!(ui.get_nome_file(), "b.jpg");
        s.cartella_arrivata();
        assert_eq!(ui.get_nome_file(), "x.jpg");
    }

    // --- Esporta… ---

    /// Una sessione su `a.jpg` e `b.jpg` che esporta in `fuori`, senza scrivere ricette accanto alle foto.
    fn per_esportare(nome: &str) -> (Finestra, Rc<Sessione>, PathBuf, PathBuf) {
        let d = cartella_di_prova(nome, &["a.jpg", "b.jpg"]);
        let fuori =
            std::env::temp_dir().join(format!("dodgeburn-fuori-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&fuori);
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let motore = Sviluppo::motore().unwrap();
        let aperta = apri_foto(d.join("a.jpg"), motore.clone(), false).unwrap();
        let s = Sessione::nuova(
            &ui,
            Some(aperta),
            cartella::apri(&d).ok(),
            Some(motore),
            false,
        );
        ui.window().set_size(slint::LogicalSize::new(1440.0, 900.0));
        ui.show().unwrap();
        gira();
        *s.cartella_esporta.borrow_mut() = Some(fuori.clone());
        (ui, s, d, fuori)
    }

    /// Aspetta che il thread dell'esportazione finisca e ne raccoglie l'esito, come farebbe il timer.
    fn finita(s: &Rc<Sessione>) {
        let limite = Instant::now() + Duration::from_secs(120);
        while s.esporta_in_corso() {
            assert!(Instant::now() < limite, "l'esportazione non finisce");
            std::thread::sleep(Duration::from_millis(10));
            s.esportazione_arrivata();
        }
    }

    fn pillola(ui: &Finestra) -> String {
        ui.global::<Esportatore>().get_pillola().to_string()
    }

    #[test]
    fn esporta_scrive_la_foto_con_regolazioni_ritaglio_e_misure_scelte() {
        let (ui, s, d, fuori) = per_esportare("esporta");
        let g = ui.global::<Esportatore>();
        assert_ne!(cursore(&ui, "Esporta…").accessible_enabled(), Some(false));
        imposta(&ui, &s.modelli, "Esposizione", 1.0);
        g.invoke_apri();
        assert!(ui.get_esporta_aperto());
        assert_eq!(g.get_titolo(), "Esporta a.jpg");
        assert_eq!(g.get_nome(), "a.jpg");
        assert_eq!(g.get_misure(), "2.880 × 1.800 px");
        // il formato cambia l'estensione; il lato lungo cambia le misure
        g.set_formato(2);
        g.invoke_cambiato();
        assert_eq!(g.get_nome(), "a.png");
        g.set_formato(0);
        g.invoke_cambiato();
        assert_eq!(g.get_nome(), "a.jpg");
        g.set_lato(3);
        g.invoke_cambiato();
        assert_eq!(g.get_misure(), "2.048 × 1.280 px");
        g.set_nome("scelta".into());
        g.invoke_cambiato();
        g.invoke_esporta();
        assert!(!ui.get_esporta_aperto());
        assert!(s.esporta_in_corso());
        assert_eq!(pillola(&ui), "Esportazione in corso…");
        assert_eq!(cursore(&ui, "Esporta…").accessible_enabled(), Some(false));
        finita(&s);
        let file = fuori.join("scelta.jpg");
        assert_eq!(pillola(&ui), "Esportata: scelta.jpg");
        assert_ne!(cursore(&ui, "Esporta…").accessible_enabled(), Some(false));
        let fuori_img = immagine::apri(&file).unwrap();
        assert_eq!((fuori_img.larghezza, fuori_img.altezza), (2048, 1280));
        // +1 EV: più chiara dell'originale ridotto allo stesso modo
        let media = |i: &immagine::Immagine| i.rgb.iter().sum::<f32>() / i.rgb.len() as f32;
        let prima = immagine::apri(&d.join("a.jpg")).unwrap();
        assert!(
            media(&fuori_img) > 1.3 * media(&prima),
            "{} contro {}",
            media(&fuori_img),
            media(&prima)
        );
        // e non resta nessun temporaneo
        let nomi: Vec<_> = std::fs::read_dir(&fuori)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(nomi, ["scelta.jpg"]);
        // un secondo giro: ritaglio, PNG a 16 bit, senza metadati, con la pillola che si toglie da sola
        s.ritaglio.borrow_mut().applicato = Some(Ritaglio {
            cx: 1000.0,
            cy: 900.0,
            larghezza: 800.0,
            altezza: 600.0,
            ..Ritaglio::intero(2880, 1800)
        });
        g.invoke_apri();
        assert_eq!(
            g.get_misure(),
            "800 × 600 px",
            "le misure sono quelle del ritaglio"
        );
        g.set_formato(2);
        g.set_profondita(1);
        g.set_profilo(1);
        g.set_metadati(1);
        g.set_lato(0);
        g.invoke_cambiato();
        g.invoke_esporta();
        finita(&s);
        let png = immagine::apri(&fuori.join("a.png")).unwrap();
        assert_eq!((png.larghezza, png.altezza), (800, 600));
        i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(7));
        assert_eq!(pillola(&ui), "", "la nota si toglie da sola");
    }

    #[test]
    fn esporta_rifiuta_un_originale_e_per_un_file_che_c_e_gia_chiede_di_sostituirlo() {
        let (ui, s, d, _fuori) = per_esportare("esporta-rifiuti");
        let g = ui.global::<Esportatore>();
        *s.cartella_esporta.borrow_mut() = Some(d.clone());
        g.invoke_apri();
        // nella cartella delle foto il nome proposto è l'originale stesso
        assert_eq!(g.get_nome(), "a.jpg");
        assert!(!g.get_si_puo());
        assert!(g.get_rifiuto().contains("originale"), "{}", g.get_rifiuto());
        cursore(&ui, &g.get_rifiuto()); // VoiceOver deve leggerlo
        g.invoke_esporta();
        assert!(!s.esporta_in_corso(), "su un originale non si parte");
        // un altro originale, con un altro nome dello stesso file
        g.set_nome("../a.jpg".into());
        g.invoke_cambiato();
        assert!(!g.get_si_puo(), "il nome non può avere cartelle");
        g.set_nome("".into());
        g.invoke_cambiato();
        assert!(!g.get_si_puo());
        // un nome nuovo va
        g.set_nome("nuova".into());
        g.invoke_cambiato();
        assert!(g.get_si_puo() && !g.get_sostituisce() && g.get_rifiuto().is_empty());
        // uno che c'è già (non originale): si sostituisce solo dicendolo
        std::fs::write(d.join("nuova.jpg"), b"vecchio").unwrap();
        g.invoke_cambiato();
        assert!(g.get_si_puo() && g.get_sostituisce());
        cursore(&ui, &g.get_richiamo());
        g.invoke_esporta();
        finita(&s);
        assert!(
            std::fs::metadata(d.join("nuova.jpg")).unwrap().len() > 1000,
            "sostituito"
        );
        // gli originali sono intatti
        assert_eq!(
            std::fs::read(d.join("a.jpg")).unwrap(),
            std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/demo/hero.jpg")).unwrap()
        );
    }

    #[test]
    fn fermare_l_esportazione_non_lascia_nulla_e_la_pillola_sparisce() {
        let (ui, s, _d, fuori) = per_esportare("esporta-ferma");
        let g = ui.global::<Esportatore>();
        g.invoke_apri();
        g.invoke_esporta();
        assert!(s.esporta_in_corso());
        g.invoke_ferma();
        assert_eq!(pillola(&ui), "Interruzione in corso…");
        finita(&s);
        assert_eq!(pillola(&ui), "");
        assert!(!g.get_guasto());
        let resta = std::fs::read_dir(&fuori).map(|d| d.count()).unwrap_or(0);
        assert_eq!(resta, 0, "né il file né il temporaneo");
    }

    #[test]
    fn un_guasto_resta_in_pillola_finche_non_si_chiude() {
        let (ui, s, _d, fuori) = per_esportare("esporta-guasto");
        let g = ui.global::<Esportatore>();
        // la cartella di arrivo è un file: non si può creare
        std::fs::write(&fuori, b"non sono una cartella").unwrap();
        g.invoke_apri();
        g.invoke_esporta();
        finita(&s);
        assert!(g.get_guasto());
        assert!(
            pillola(&ui).starts_with("Esportazione non riuscita: "),
            "{}",
            pillola(&ui)
        );
        i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(30));
        assert!(g.get_guasto(), "un guasto non si toglie da solo");
        g.invoke_chiudi_pillola();
        assert_eq!(pillola(&ui), "");
        assert_ne!(cursore(&ui, "Esporta…").accessible_enabled(), Some(false));
        std::fs::remove_file(&fuori).unwrap();
    }

    #[test]
    fn il_foglio_di_esportazione_e_un_foglio_esc_lo_chiude_e_niente_va_alla_foto_sotto() {
        use slint::platform::Key;
        let (ui, s, _d, _fuori) = per_esportare("esporta-foglio");
        let g = ui.global::<Esportatore>();
        imposta(&ui, &s.modelli, "Esposizione", 0.5);
        g.invoke_apri();
        gira();
        // né annulla, né cambio foto, né pannelli nascosti, né cursori
        con_tasti(&ui, true, false, "z");
        premi(&ui, Key::PageDown);
        premi(&ui, Key::Tab);
        imposta(&ui, &s.modelli, "Esposizione", 1.5);
        assert_eq!(valore(&s, "Esposizione"), 0.5);
        assert_eq!(ui.get_nome_file(), "a.jpg");
        assert!(!ui.get_alterna());
        assert!(ui.get_esporta_aperto());
        premi(&ui, Key::Escape);
        assert!(!ui.get_esporta_aperto());
        assert!(!s.esporta_in_corso());
        // chiuso, Cmd+Z torna a funzionare
        con_tasti(&ui, true, false, "z");
        assert_eq!(valore(&s, "Esposizione"), 0.0);
        // Invio nel foglio esporta
        g.invoke_apri();
        gira();
        premi(&ui, Key::Return);
        assert!(s.esporta_in_corso());
        finita(&s);
    }

    #[test]
    fn chiudendo_durante_l_esportazione_si_chiede_e_poi_si_ferma_senza_lasciare_nulla() {
        let (ui, s, _d, fuori) = per_esportare("esporta-chiudi");
        let g = ui.global::<Esportatore>();
        g.invoke_apri();
        g.invoke_esporta();
        assert!(!s.puo_chiudere(), "si chiede prima");
        assert_eq!(ui.get_conferma_titolo(), "Esportazione in corso");
        assert_eq!(ui.get_conferma_azione(), "Chiudi e ferma");
        s.ferma_e_aspetta(Duration::from_secs(30));
        assert!(!s.esporta_in_corso());
        let resta = std::fs::read_dir(&fuori).map(|d| d.count()).unwrap_or(0);
        assert_eq!(resta, 0, "né il file né il temporaneo");
        // finita l'esportazione, chiudere non chiede più niente
        assert!(s.puo_chiudere());
    }
}
