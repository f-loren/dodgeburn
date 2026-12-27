//! La foto dell'esportazione (`Motore::sviluppa_foto`): regolazioni e ritaglio sulla GPU danno ciò che dà il
//! riferimento su CPU, e il segnale di annullamento ferma tutto prima di cominciare.
//! Foto sintetica, nessuna foto vera. Nelle azioni di GitHub DODGEBURN_SOFTWARE=1.

use dodgeburn_motore::immagine::Immagine;
use dodgeburn_motore::regolazioni::Regolazioni;
use dodgeburn_motore::ritaglio::Ritaglio;
use dodgeburn_motore::vista::Vista;
use dodgeburn_motore::{Motore, software_da_ambiente};
use std::sync::atomic::AtomicBool;

fn foto(vista: Vista) -> Immagine {
    let (l, a) = (120u32, 80u32);
    let mut rgb = Vec::new();
    for y in 0..a {
        for x in 0..l {
            let (u, v) = (x as f32 / l as f32, y as f32 / a as f32);
            rgb.extend([0.02 + 0.8 * u, 0.02 + 0.5 * v, 0.02 + 0.3 * (1.0 - u) * v]);
        }
    }
    Immagine {
        larghezza: l,
        altezza: a,
        rgb,
        avviso: None,
        vista,
        bianco: None,
    }
}

#[test]
fn la_gpu_da_la_foto_del_riferimento_su_cpu_e_la_vista_resta_da_applicare() {
    let motore = Motore::nuovo(software_da_ambiente()).expect("il motore");
    let r = Regolazioni {
        esposizione: 0.5,
        saturazione: 25.0,
        ..Default::default()
    };
    let t = Ritaglio {
        cx: 60.0,
        cy: 40.0,
        larghezza: 70.0,
        altezza: 40.0,
        angolo: 6.0,
        ..Ritaglio::intero(120, 80)
    };
    for vista in [Vista::Passthrough, Vista::Sigmoide] {
        let originale = foto(vista);
        let mut attesa = originale.clone();
        attesa.regola(&r);
        let attesa = t.applica(&attesa);
        let fuori = motore
            .sviluppa_foto(originale, &r, Some(&t), &AtomicBool::new(false))
            .unwrap();
        assert_eq!((fuori.larghezza, fuori.altezza), (70, 40));
        assert_eq!(fuori.vista, vista, "la vista la applica l'esportazione");
        let massimo = fuori
            .rgb
            .iter()
            .zip(&attesa.rgb)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(massimo < 2e-3, "{vista:?}: scarto {massimo}");
    }
}

#[test]
fn senza_ritaglio_la_foto_resta_intera_e_un_annullamento_ferma_prima_di_cominciare() {
    let motore = Motore::nuovo(software_da_ambiente()).expect("il motore");
    let r = Regolazioni::default();
    let intera = motore
        .sviluppa_foto(foto(Vista::Passthrough), &r, None, &AtomicBool::new(false))
        .unwrap();
    assert_eq!((intera.larghezza, intera.altezza), (120, 80));
    let fermo = motore.sviluppa_foto(foto(Vista::Passthrough), &r, None, &AtomicBool::new(true));
    assert_eq!(fermo.unwrap_err().0, "annullata");
}
