//! Finestra di Dodgeburn. Schermata 01 (Regola).
//! `dodgeburn-app [foto.jpg|png|tif] [--imposta Nome=valore,...] [--cattura file.png]`: con una foto, i cursori
//! partono dalla ricetta nel file XMP accanto (o dai valori di partenza) e la foto si sviluppa sulla GPU a ogni
//! modifica, che si salva nell'XMP due secondi dopo; senza, la schermata resta
//! quella d'esempio. `--cattura` salva la finestra dopo un secondo ed esce (prove automatiche).

mod dati;
mod formato;
mod sviluppo;

use dodgeburn_motore::regolazioni::Regolazioni;
use dodgeburn_motore::sidecar::{self, Esito, Ricetta};
use slint::{ComponentHandle, Model, VecModel};
use std::path::PathBuf;
use std::rc::Rc;
use sviluppo::{Lavoratore, Sviluppo};

slint::include_modules!();

type Modelli = Rc<[Rc<VecModel<Parametro>>; 3]>;

/// Il lavoratore che porta ogni foto sviluppata nella finestra (sul thread della finestra).
fn avvia_lavoratore(s: Sviluppo, finestra: slint::Weak<Finestra>) -> Lavoratore {
    Lavoratore::avvia(s, move |pronta| {
        let _ = finestra.upgrade_in_event_loop(move |ui| {
            if let Some(b) = pronta.lock().unwrap().take() {
                ui.set_foto(slint::Image::from_rgb8(b));
            }
        });
    })
}

/// Una foto aperta: lo sviluppo, dove sta e da quale ricetta si parte.
struct Apertura {
    sviluppo: Sviluppo,
    percorso: PathBuf,
    iniziale: Regolazioni,
    /// false per una ricetta di una versione più nuova, per una cartella illeggibile e per le catture
    salva: bool,
}

/// Quanto aspettare dopo l'ultima modifica prima di scrivere la ricetta (SPEC §3.7).
const ATTESA_SALVATAGGIO: std::time::Duration = std::time::Duration::from_secs(2);

/// Riempie la finestra con i dati d'esempio e collega i cursori. Con `apertura` i cursori partono dalla
/// ricetta della foto e muovono la foto vera; ogni modifica si salva nel file XMP accanto dopo due secondi.
fn collega(ui: &Finestra, apertura: Option<Apertura>) -> (Modelli, Option<Rc<Lavoratore>>) {
    ui.set_foto(dati::foto());
    ui.set_livelli(Rc::new(VecModel::from(dati::livelli())).into());
    ui.set_striscia(Rc::new(VecModel::from(dati::striscia())).into());
    ui.set_opacita(dati::opacita());

    // I formati dei cursori restano qui; il modello della finestra tiene solo i valori.
    let [b0, b1, b2] = dati::blocchi();
    let formati: Rc<Vec<Vec<dati::Formato>>> = Rc::new(
        [&b0, &b1, &b2]
            .iter()
            .map(|b| b.iter().map(|(_, f)| *f).collect())
            .collect(),
    );
    let (sviluppo, percorso, iniziale, salva) = match apertura {
        Some(a) => (Some(a.sviluppo), Some(a.percorso), a.iniziale, a.salva),
        None => (None, None, Regolazioni::default(), false),
    };
    let con_foto = sviluppo.is_some();
    let modelli: Modelli = Rc::new([b0, b1, b2].map(|b| {
        Rc::new(VecModel::from(
            b.into_iter()
                .map(|(mut p, f)| {
                    if con_foto {
                        p.valore = sviluppo::valore_cursore(&iniziale, &p.etichetta)
                            .clamp(p.minimo, p.massimo);
                        p.testo = p.testo(&f);
                    }
                    p
                })
                .collect::<Vec<_>>(),
        ))
    }));
    ui.set_bianco(modelli[0].clone().into());
    ui.set_luce(modelli[1].clone().into());
    ui.set_colore(modelli[2].clone().into());
    let lavoratore = sviluppo.map(|s| Rc::new(avvia_lavoratore(s, ui.as_weak())));
    let mostra = {
        let (lavoratore, modelli) = (lavoratore.clone(), modelli.clone());
        move || {
            if let Some(l) = &lavoratore {
                l.chiedi(sviluppo::regolazioni(&*modelli));
            }
        }
    };
    mostra();
    let dentro = modelli.clone();
    let finestra = ui.as_weak();
    let timer = slint::Timer::default();
    ui.on_modifica(move |blocco, i, v| {
        let modelli = &dentro;
        let (blocco, i) = (blocco as usize, i as usize);
        let mut p = modelli[blocco].row_data(i).unwrap();
        p.valore = v.clamp(p.minimo, p.massimo);
        p.testo = p.testo(&formati[blocco][i]);
        modelli[blocco].set_row_data(i, p);
        mostra();
        if let (true, Some(percorso)) = (salva, &percorso) {
            if let Some(ui) = finestra.upgrade() {
                ui.set_stato_salvataggio("Modifiche non salvate".into());
            }
            // riparte a ogni modifica: si salva due secondi dopo l'ultima, in secondo piano
            let (percorso, modelli, finestra) =
                (percorso.clone(), dentro.clone(), finestra.clone());
            timer.start(
                slint::TimerMode::SingleShot,
                ATTESA_SALVATAGGIO,
                move || {
                    let ricetta = Ricetta {
                        regolazioni: sviluppo::regolazioni(&*modelli),
                    };
                    let (percorso, finestra) = (percorso.clone(), finestra.clone());
                    std::thread::spawn(move || {
                        let esito = sidecar::salva(&percorso, &ricetta);
                        if let Err(e) = &esito {
                            eprintln!("errore: ricetta non salvata: {e}");
                        }
                        let _ = finestra.upgrade_in_event_loop(move |ui| {
                            ui.set_stato_salvataggio(
                                if esito.is_ok() {
                                    "Modifiche salvate"
                                } else {
                                    "Modifiche non salvate"
                                }
                                .into(),
                            );
                        });
                    });
                },
            );
        }
    });
    (modelli, lavoratore)
}

/// Muove il cursore `nome` a `valore` come farebbe chi lo trascina (per le catture automatiche).
fn imposta(ui: &Finestra, modelli: &[Rc<VecModel<Parametro>>; 3], nome: &str, valore: f32) {
    for (blocco, m) in modelli.iter().enumerate() {
        if let Some(i) = m.iter().position(|p| p.etichetta == nome) {
            return ui.invoke_modifica(blocco as i32, i as i32, valore);
        }
    }
    panic!("nessun cursore si chiama {nome}");
}

/// Apre la foto e la ricetta accanto: letta, messa da parte se illeggibile, in sola lettura se di una versione
/// più nuova. Con `puo_salvare` falso (le catture) non si scrive mai. Restituisce anche l'avviso da mostrare.
fn apri_foto(f: &str, puo_salvare: bool) -> (Apertura, Option<&'static str>) {
    let percorso = PathBuf::from(f);
    let sviluppo = Sviluppo::apri(&percorso).unwrap_or_else(|e| {
        eprintln!("errore: {f}: {e}");
        std::process::exit(1)
    });
    let (iniziale, salva, avviso) = match sidecar::apri(&percorso) {
        Ok(Esito::Nuovo) => (Regolazioni::default(), true, None),
        Ok(Esito::Letta(r)) => (r.regolazioni, true, None),
        Ok(Esito::PiuNuova(r)) => (
            r.regolazioni,
            false,
            Some("Ricetta di una versione più nuova: sola lettura"),
        ),
        Ok(Esito::Illeggibile { copia }) => {
            eprintln!(
                "avviso: file accanto illeggibile, conservato in {}",
                copia.display()
            );
            (
                Regolazioni::default(),
                true,
                Some("File accanto illeggibile, conservato in copia"),
            )
        }
        Err(e) => {
            eprintln!("errore: {e}");
            (Regolazioni::default(), false, Some("Modifiche non salvate"))
        }
    };
    let apertura = Apertura {
        sviluppo,
        percorso,
        iniziale,
        salva: salva && puo_salvare,
    };
    (apertura, avviso)
}

fn main() {
    let ui = Finestra::new().unwrap();
    let (mut foto, mut cattura, mut valori, mut misura) = (None, None, Vec::new(), (1440.0, 900.0));
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--cattura" => cattura = args.next(),
            "--dimensione" => {
                let d = args.next().unwrap_or_default();
                let (l, a) = d.split_once('x').expect("--dimensione vuole LxA");
                misura = (l.parse().expect("larghezza"), a.parse().expect("altezza"));
            }
            "--senza-pannelli" => ui.set_alterna(true),
            // per le catture: la riga sotto il nome del file
            "--stato" => ui.set_stato_salvataggio(args.next().unwrap_or_default().into()),
            "--imposta" => {
                valori = args
                    .next()
                    .unwrap_or_default()
                    .split(',')
                    .map(String::from)
                    .collect()
            }
            _ => foto = Some(a),
        }
    }
    let apertura = foto.map(|f| {
        // le catture automatiche non scrivono accanto alle foto d'esempio
        let (apertura, avviso) = apri_foto(&f, cattura.is_none());
        if let Some(a) = avviso {
            ui.set_stato_salvataggio(a.into());
        }
        apertura
    });
    let (modelli, lavoratore) = collega(&ui, apertura);
    for v in valori.iter().filter(|v| !v.is_empty()) {
        let (nome, numero) = v.split_once('=').expect("--imposta vuole Nome=valore");
        imposta(
            &ui,
            &modelli,
            nome,
            numero
                .replace(',', ".")
                .parse()
                .expect("valore non numerico"),
        );
    }
    let timer = slint::Timer::default();
    if let Some(file) = cattura {
        // dimensione fissa: la cattura non deve dipendere dallo schermo della macchina
        ui.window()
            .set_size(slint::LogicalSize::new(misura.0, misura.1));
        let u = ui.as_weak();
        let inizio = std::time::Instant::now();
        // dopo almeno un secondo e quando la foto sviluppata è arrivata in finestra
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(100),
            move || {
                let fermo = lavoratore.as_ref().is_none_or(|l| l.fermo());
                if inizio.elapsed() < std::time::Duration::from_secs(1) || !fermo {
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
    // `lavoratore` vive nella chiusura della cattura; senza cattura lo tiene la finestra (callback)
    ui.run().unwrap();
}

// Le prove cercano gli elementi per tipo e nome, e quelle informazioni (build.rs) ci sono solo in debug.
#[cfg(all(test, debug_assertions))]
mod prove {
    use super::*;
    use i_slint_backend_testing::{ElementHandle, init_no_event_loop};

    fn nuova() -> Finestra {
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let _ = collega(&ui, None);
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

    #[test]
    fn la_ricetta_accanto_alla_foto_riporta_i_cursori() {
        let d = std::env::temp_dir().join(format!("dodgeburn-app-ricetta-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let foto = d.join("hero.jpg");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/demo/hero.jpg"), &foto).unwrap();
        let mut r = Ricetta::default();
        r.regolazioni.esposizione = 0.5;
        r.regolazioni.ombre = 40.0;
        sidecar::salva(&foto, &r).unwrap();

        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        let (apertura, avviso) = apri_foto(foto.to_str().unwrap(), false);
        assert!(avviso.is_none() && !apertura.salva);
        let (modelli, _l) = collega(&ui, Some(apertura));
        ui.show().unwrap();
        let valore = |nome: &str| {
            modelli
                .iter()
                .flat_map(|m| m.iter())
                .find(|p| p.etichetta == nome)
                .unwrap()
                .valore
        };
        assert_eq!((valore("Esposizione"), valore("Ombre")), (0.5, 40.0));
        assert!((valore("Temperatura") - 5350.0).abs() < 1.0);
    }

    #[test]
    fn la_barra_tiene_lo_stato_e_il_pulsante_esporta_a_ogni_larghezza() {
        let ui = nuova();
        ui.set_stato_salvataggio("Modifiche non salvate".into());
        for larghezza in [
            800.0, 900.0, 967.0, 968.0, 1000.0, 1099.0, 1100.0, 1255.0, 1256.0, 1440.0,
        ] {
            ui.window()
                .set_size(slint::LogicalSize::new(larghezza, 760.0));
            let barra = cursore_gruppo(&ui, "Barra degli strumenti");
            let (bx, bl) = (barra.absolute_position().x, barra.size().width);
            for nome in ["Modifiche non salvate", "Esporta…"] {
                let e = ElementHandle::find_by_accessible_label(&ui, nome)
                    .next()
                    .unwrap_or_else(|| panic!("a {larghezza} px manca «{nome}»"));
                let (x, l) = (e.absolute_position().x, e.size().width);
                assert!(
                    x >= bx && x + l <= bx + bl + 0.5,
                    "a {larghezza} px «{nome}» esce dalla barra: {x}+{l} contro {bx}+{bl}"
                );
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
}
