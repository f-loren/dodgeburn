//! Prova con la GPU. Nelle azioni di GitHub DODGEBURN_SOFTWARE=1 dove esiste l'adattatore di riserva.

use dodgeburn_motore::{Motore, software_da_ambiente};

#[test]
fn il_quadro_di_prova_esce_dalla_gpu() {
    let m = Motore::nuovo(software_da_ambiente()).expect("nessun adattatore wgpu");
    let q = m.quadro_di_prova().unwrap();
    let px = |x: usize, y: usize| &q.rgba[(y * q.larghezza as usize + x) * 4..][..4];
    // sfumatura dello shader: rosso cresce con x, verde con y, blu cala con x (±2 per gli arrotondamenti)
    for (x, y) in [(0, 0), (255, 0), (0, 255), (128, 128)] {
        let atteso = [x as i32, y as i32, 255 - x as i32];
        for (c, a) in atteso.iter().enumerate() {
            assert!(
                (i32::from(px(x, y)[c]) - a).abs() <= 2,
                "pixel ({x},{y}) canale {c}: {:?}",
                px(x, y)
            );
        }
    }
}
