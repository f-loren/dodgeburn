//! Il motore senza finestra. Uso: `dodgeburn info`, `dodgeburn raw info|sviluppa`, `dodgeburn prova <file.png>`; con DODGEBURN_SOFTWARE=1 usa la GPU software.

use dodgeburn_motore::immagine::{self, Formato, Spazio, Uscita};
use dodgeburn_motore::regolazioni::Regolazioni;
use dodgeburn_motore::sidecar;
use dodgeburn_motore::{Errore, Motore, software_da_ambiente};
use std::path::Path;
use std::sync::atomic::AtomicBool;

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
        ["esporta", sorgente, dest, opzioni @ ..] => esporta(sorgente, dest, opzioni),
        // per le prove di colore sui RAW (SPEC §5, C1, C2, C8)
        ["raw", "info", file] => {
            let i = dodgeburn_motore::raw::info(Path::new(file))?;
            println!("{} {} {}x{} bianco {:?}", i.marca, i.modello, i.larghezza, i.altezza, i.bianco);
            Ok(())
        }
        // la luce che la fotocamera ha scelto come neutra (kelvin e Duv), per controllare il bianco dei RAW
        ["raw", "luce", file] => {
            let img = immagine::apri(Path::new(file))?;
            match img.bianco.and_then(|b| b.di_partenza) {
                Some((k, duv)) => println!("{k:.0} K, Duv {duv:+.4}"),
                None => println!("nessuna luce: i coefficienti non tornano con la matrice"),
            }
            Ok(())
        }
        ["raw", "sviluppa", file, dest, ev @ ..] => {
            let mut img = immagine::apri(Path::new(file))?;
            if let [ev] = ev {
                let esposizione = ev.parse().map_err(|_| Errore("l'esposizione è in stop, per esempio -0.55".into()))?;
                img.regola(&Regolazioni { esposizione, ..Default::default() });
            }
            immagine::scrivi_per_le_prove(&img, Path::new(dest))
        }
        ["ricetta", "mostra", foto] => {
            println!("{:?}", sidecar::apri(Path::new(foto))?);
            Ok(())
        }
        // per le prove di F3: salva in ciclo finché non lo si ferma o finiscono le volte
        ["ricetta", "scrivi", foto, volte] => {
            let volte: u32 = volte.parse().map_err(|_| Errore("volte non valido".into()))?;
            for i in 0..volte {
                let mut r = sidecar::Ricetta::default();
                r.regolazioni.esposizione = i as f32 / 1000.0;
                sidecar::salva(Path::new(foto), &r)?;
            }
            Ok(())
        }
        _ => Err(Errore("uso: dodgeburn info | prova <file.png> | esporta <sorgente> <destinazione> [--p3] [--16] [--lato N] [--qualita N] [--sovrascrivi] [--senza-metadati] [--esposizione N --contrasto N --alte-luci N --ombre N --punto-nero N --luminosita N --temperatura N --tinta N --saturazione N --vividezza N]  (DODGEBURN_SOFTWARE=1 per la GPU software)".into())),
    }
}

/// Il formato lo dice l'estensione della destinazione (.jpg, .png, .tif).
fn esporta(sorgente: &str, dest: &str, opzioni: &[&str]) -> Result<(), Errore> {
    let (mut spazio, mut sedici, mut lato, mut qualita, mut sovrascrivi, mut metadati) =
        (Spazio::Srgb, false, None, 92, false, true);
    let mut regolazioni = Regolazioni::default();
    let mut it = opzioni.iter();
    while let Some(&o) = it.next() {
        let mut valore = || {
            it.next()
                .and_then(|n| n.parse::<f32>().ok())
                .ok_or_else(|| Errore(format!("{o} vuole un numero")))
        };
        match o {
            "--p3" => spazio = Spazio::DisplayP3,
            "--16" => sedici = true,
            "--sovrascrivi" => sovrascrivi = true,
            "--senza-metadati" => metadati = false,
            "--lato" => lato = Some(valore()? as u32),
            "--qualita" => qualita = valore()?.clamp(1.0, 100.0) as u8,
            "--temperatura" => regolazioni.temperatura = valore()?,
            "--tinta" => regolazioni.tinta = valore()?,
            "--esposizione" => regolazioni.esposizione = valore()?,
            "--saturazione" => regolazioni.saturazione = valore()?,
            "--vividezza" => regolazioni.vividezza = valore()?,
            "--contrasto" => regolazioni.contrasto = valore()?,
            "--alte-luci" => regolazioni.alte_luci = valore()?,
            "--ombre" => regolazioni.ombre = valore()?,
            "--punto-nero" => regolazioni.punto_nero = valore()?,
            "--luminosita" => regolazioni.luminosita = valore()?,
            _ => return Err(Errore(format!("opzione sconosciuta: {o}"))),
        }
    }
    let estensione = Path::new(dest)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase());
    let formato = match estensione.as_deref() {
        Some("jpg" | "jpeg") => Formato::Jpeg(qualita),
        Some("png") => Formato::Png { sedici_bit: sedici },
        Some("tif" | "tiff") => Formato::Tiff { sedici_bit: sedici },
        _ => {
            return Err(Errore(
                "la destinazione deve finire in .jpg, .png o .tif".into(),
            ));
        }
    };
    let mut img = immagine::apri(Path::new(sorgente))?;
    img.regola(&regolazioni);
    if let Some(a) = &img.avviso {
        eprintln!("avviso: {a}");
    }
    let uscita = Uscita {
        formato,
        spazio,
        lato_lungo: lato,
        protetti: &[Path::new(sorgente)],
        sovrascrivi,
        metadati: metadati.then_some(Path::new(sorgente)),
    };
    immagine::esporta(&img, Path::new(dest), &uscita, &AtomicBool::new(false))
}
