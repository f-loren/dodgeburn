//! Il motore senza finestra. Uso: `dodgeburn info`, `dodgeburn prova <file.png>`; con DODGEBURN_SOFTWARE=1 usa la GPU software.

use dodgeburn_motore::{Errore, Motore, software_da_ambiente};

fn main() {
    if let Err(e) = esegui() {
        eprintln!("errore: {e}");
        std::process::exit(1);
    }
}

fn esegui() -> Result<(), Errore> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["info"] => {
            let m = Motore::nuovo(software_da_ambiente())?;
            println!("{} ({:?}, {:?})", m.adattatore.name, m.adattatore.backend, m.adattatore.device_type);
            Ok(())
        }
        ["prova", file] => {
            let q = Motore::nuovo(software_da_ambiente())?.quadro_di_prova()?;
            let f = std::fs::File::create(file).map_err(|e| Errore(e.to_string()))?;
            let mut enc = png::Encoder::new(std::io::BufWriter::new(f), q.larghezza, q.altezza);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .and_then(|mut w| w.write_image_data(&q.rgba))
                .map_err(|e| Errore(e.to_string()))
        }
        _ => Err(Errore("uso: dodgeburn info | dodgeburn prova <file.png>  (DODGEBURN_SOFTWARE=1 per la GPU software)".into())),
    }
}
