//! Finestra di Dodgeburn. Schermata 01 (Regola) con dati d'esempio.
//! `dodgeburn-app --cattura <file.png>` salva la finestra dopo un secondo ed esce (prove automatiche).

mod dati;
mod formato;

use slint::{ComponentHandle, Model, VecModel};
use std::rc::Rc;

slint::include_modules!();

/// Riempie la finestra con i dati d'esempio e collega i cursori.
fn collega(ui: &Finestra) {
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
    let modelli: Rc<[Rc<VecModel<Parametro>>; 3]> = Rc::new([b0, b1, b2].map(|b| {
        Rc::new(VecModel::from(
            b.into_iter().map(|(p, _)| p).collect::<Vec<_>>(),
        ))
    }));
    ui.set_bianco(modelli[0].clone().into());
    ui.set_luce(modelli[1].clone().into());
    ui.set_colore(modelli[2].clone().into());
    ui.on_modifica(move |blocco, i, v| {
        let (blocco, i) = (blocco as usize, i as usize);
        let mut p = modelli[blocco].row_data(i).unwrap();
        p.valore = v.clamp(p.minimo, p.massimo);
        p.testo = p.testo(&formati[blocco][i]);
        modelli[blocco].set_row_data(i, p);
    });
}

fn main() {
    let ui = Finestra::new().unwrap();
    collega(&ui);
    let args: Vec<String> = std::env::args().collect();
    if let [_, flag, file] = args.as_slice()
        && flag == "--cattura"
    {
        // dimensione fissa: la cattura non deve dipendere dallo schermo della macchina
        ui.window().set_size(slint::LogicalSize::new(1440.0, 900.0));
        let (u, file) = (ui.as_weak(), file.clone());
        slint::Timer::single_shot(std::time::Duration::from_secs(1), move || {
            let img = u.upgrade().unwrap().window().take_snapshot().unwrap();
            let f = std::fs::File::create(&file).unwrap();
            let mut enc = png::Encoder::new(std::io::BufWriter::new(f), img.width(), img.height());
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .unwrap()
                .write_image_data(img.as_bytes())
                .unwrap();
            slint::quit_event_loop().unwrap();
        });
    }
    ui.run().unwrap();
}

#[cfg(test)]
mod prove {
    use super::*;
    use i_slint_backend_testing::{ElementHandle, init_no_event_loop};

    fn nuova() -> Finestra {
        init_no_event_loop();
        let ui = Finestra::new().unwrap();
        collega(&ui);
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
