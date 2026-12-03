//! Finestra di Dodgeburn: per ora mostra il quadro di prova del motore.
//! `dodgeburn-app --cattura <file.png>` salva la finestra dopo un secondo ed esce (prove automatiche).

use dodgeburn_motore::{Motore, software_da_ambiente};

slint::include_modules!();

fn main() {
    let ui = Finestra::new().unwrap();
    match Motore::nuovo(software_da_ambiente()).and_then(|m| Ok((m.quadro_di_prova()?, m))) {
        Ok((q, m)) => {
            let px = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                &q.rgba,
                q.larghezza,
                q.altezza,
            );
            ui.set_quadro(slint::Image::from_rgba8(px));
            ui.set_adattatore(
                format!("Motore: {} ({:?})", m.adattatore.name, m.adattatore.backend).into(),
            );
        }
        Err(e) => ui.set_adattatore(format!("Motore non disponibile: {e}").into()),
    }
    let args: Vec<String> = std::env::args().collect();
    if let [_, flag, file] = args.as_slice()
        && flag == "--cattura"
    {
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
