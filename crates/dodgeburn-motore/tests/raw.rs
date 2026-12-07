//! Un RAW pubblico aperto con rawler e portato a schermo dalla sigmoide. Il file non sta nel repo: si indica con
//! `DODGEBURN_RAW_PROVA=<file>` (la CI scarica la Nikon D500 di raw.pixls.us); senza, la prova non fa niente.

use dodgeburn_motore::immagine;
use std::path::Path;

#[test]
fn un_raw_pubblico_si_apre_e_ha_una_luminosita_sensata() {
    let Ok(file) = std::env::var("DODGEBURN_RAW_PROVA") else {
        eprintln!("DODGEBURN_RAW_PROVA non impostata: prova saltata");
        return;
    };
    let img = immagine::apri(Path::new(&file)).unwrap();
    assert!(
        img.larghezza >= 1000 && img.altezza >= 1000,
        "{}x{}",
        img.larghezza,
        img.altezza
    );
    assert_eq!(img.rgb.len(), 3 * (img.larghezza * img.altezza) as usize);
    assert!(img.rgb.iter().all(|v| v.is_finite()), "valori non finiti");
    assert!(
        img.avviso.is_none(),
        "la D500 è fra le provate: {:?}",
        img.avviso
    );

    // luminanza mediana a schermo: né nera né bruciata (un bosco in luce normale)
    let a_schermo = img.in_8bit(dodgeburn_motore::immagine::Spazio::Srgb);
    let mut luma: Vec<u8> = a_schermo
        .chunks_exact(3)
        .step_by(97)
        .map(|p| {
            ((u32::from(p[0]) * 2126 + u32::from(p[1]) * 7152 + u32::from(p[2]) * 722) / 10000)
                as u8
        })
        .collect();
    luma.sort_unstable();
    let mediana = luma[luma.len() / 2];
    assert!((40..=200).contains(&mediana), "luminanza mediana {mediana}");

    // la miniatura dall'anteprima incorporata
    let (l, a, rgb) = immagine::miniatura(Path::new(&file), 270, 180).unwrap();
    assert!(l > 0 && l <= 270 && a > 0 && a <= 180 && rgb.len() == (3 * l * a) as usize);
}
