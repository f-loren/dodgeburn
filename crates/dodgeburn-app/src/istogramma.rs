//! L'istogramma in finestra: le curve del motore diventano i tracciati (dati di percorso SVG) che disegna
//! `Istogramma` in `finestra.slint`, nella tela 276×76 del mockup (DESIGN.md, schermata 01).

use crate::Finestra;
use dodgeburn_motore::istogramma::{B, G, Istogramma, LUMINANZA, R};

const COLONNE: usize = 64;
const LARGHEZZA: f32 = 276.0;
const ALTEZZA: f32 = 76.0;
/// Il picco più alto arriva a 6 dal bordo di sopra.
const ALTEZZA_CURVA: f32 = 70.0;

/// I tracciati di rosso, verde, blu e luminanza (l'ultima chiusa sul fondo, da riempire).
pub fn percorsi(h: &Istogramma) -> [String; 4] {
    let curve = h.curve::<COLONNE>();
    let traccia = |k: usize, chiusa: bool| {
        let punti: Vec<String> = curve[k]
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let x = i as f32 * LARGHEZZA / (COLONNE - 1) as f32;
                format!("{x:.1},{:.1}", ALTEZZA - v * ALTEZZA_CURVA)
            })
            .collect();
        let chiusura = if chiusa { " L276,76 L0,76 Z" } else { "" };
        format!("M{}{chiusura}", punti.join(" L"))
    };
    [R, G, B, LUMINANZA].map(|k| traccia(k, k == LUMINANZA))
}

/// Mette l'istogramma della foto appena sviluppata nel pannello delle regolazioni.
pub fn mostra(ui: &Finestra, h: &Istogramma) {
    let [r, g, b, l] = percorsi(h);
    ui.set_curva_r(r.into());
    ui.set_curva_g(g.into());
    ui.set_curva_b(b.into());
    ui.set_curva_l(l.into());
}

#[cfg(test)]
mod prove {
    use super::*;

    #[test]
    fn i_tracciati_hanno_una_colonna_per_punto_e_il_picco_in_alto() {
        let h = Istogramma::da_pixel(&[0.1845; 3 * 100]);
        let [r, _, _, l] = percorsi(&h);
        assert_eq!(r.matches('L').count(), COLONNE - 1);
        assert!(!r.contains('Z') && l.ends_with(" L276,76 L0,76 Z"));
        // tutti i pixel in un solo codice: una colonna sola arriva a 6, il resto resta sul fondo
        assert_eq!(l.matches(",6.0").count(), 1);
        assert_eq!(l.matches(",76.0").count(), COLONNE - 1);
    }

    #[test]
    fn la_finestra_riceve_i_quattro_tracciati() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = Finestra::new().unwrap();
        mostra(&ui, &Istogramma::da_pixel(&[0.1845; 3 * 100]));
        let [r, g, b, l] = percorsi(&Istogramma::da_pixel(&[0.1845; 3 * 100]));
        assert_eq!(
            [
                ui.get_curva_r(),
                ui.get_curva_g(),
                ui.get_curva_b(),
                ui.get_curva_l()
            ],
            [r, g, b, l]
        );
    }
}
