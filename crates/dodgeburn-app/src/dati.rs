//! Dati d'esempio della schermata 01, finché non c'è un documento vero (cartella, sviluppo, livelli).
//! Intervalli e passi dei cursori sono provvisori: vanno sostituiti con le tabelle di Photomator (`parametri.md`).

use crate::formato::formatta;
use crate::{Fotogramma, Livello, Parametro};
use slint::{Color, Image, Rgba8Pixel, SharedPixelBuffer};
use std::path::{Path, PathBuf};

pub fn demo(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("demo")
        .join(file)
}

fn immagine(file: &str) -> Image {
    Image::load_from_path(&demo(file)).unwrap_or_else(|e| panic!("{file}: {e:?}"))
}

fn c(rgb: u32) -> Color {
    Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// Come si scrive il valore di un cursore.
#[derive(Clone, Copy)]
pub struct Formato {
    pub decimali: usize,
    pub segno: bool,
    pub suffisso: &'static str,
}

impl Parametro {
    pub fn testo(&self, f: &Formato) -> slint::SharedString {
        formatta(self.valore, f.decimali, f.segno, f.suffisso).into()
    }
}

/// Traccia in tre tinte; per due si ripete la prima.
fn traccia(a: u32, m: u32, b: u32) -> [Color; 4] {
    [c(a), c(m), c(m), c(b)]
}

#[allow(clippy::too_many_arguments)]
fn cursore(
    etichetta: &str,
    valore: f32,
    minimo: f32,
    massimo: f32,
    passo: f32,
    predefinito: f32,
    f: Formato,
    t: [Color; 4],
    taglio: f32,
) -> Parametro {
    let mut p = Parametro {
        etichetta: etichetta.into(),
        valore,
        minimo,
        massimo,
        passo,
        predefinito,
        testo: Default::default(),
        a: t[0],
        b: t[1],
        c: t[2],
        d: t[3],
        taglio,
    };
    p.testo = p.testo(&f);
    p
}

const INT: Formato = Formato {
    decimali: 0,
    segno: true,
    suffisso: "",
};

/// I tre blocchi e il formato di ogni cursore, nello stesso ordine.
pub fn blocchi() -> [Vec<(Parametro, Formato)>; 3] {
    let k = Formato {
        decimali: 0,
        segno: false,
        suffisso: " K",
    };
    let ev = Formato {
        decimali: 2,
        segno: true,
        suffisso: "",
    };
    let r = |p, f| (p, f);
    [
        vec![
            r(
                cursore(
                    "Temperatura",
                    5350.0,
                    2000.0,
                    10000.0,
                    50.0,
                    5350.0,
                    k,
                    traccia(0x3f7fd6, 0xb9b9b9, 0xe0a23a),
                    0.5,
                ),
                k,
            ),
            r(
                cursore(
                    "Tinta",
                    6.0,
                    -100.0,
                    100.0,
                    1.0,
                    0.0,
                    INT,
                    traccia(0x4fae5a, 0xb9b9b9, 0xc256b8),
                    0.5,
                ),
                INT,
            ),
        ],
        vec![
            r(
                cursore(
                    "Esposizione",
                    0.35,
                    -5.0,
                    5.0,
                    0.05,
                    0.0,
                    ev,
                    traccia(0x161616, 0x888888, 0xf2f2f2),
                    0.5,
                ),
                ev,
            ),
            r(
                cursore(
                    "Contrasto",
                    12.0,
                    -100.0,
                    100.0,
                    1.0,
                    0.0,
                    INT,
                    [c(0x6c6c6c), c(0x8a8a8a), c(0x111111), c(0xf4f4f4)],
                    0.5,
                ),
                INT,
            ),
            r(
                cursore(
                    "Alte luci",
                    -38.0,
                    -100.0,
                    100.0,
                    1.0,
                    0.0,
                    INT,
                    traccia(0x8d8d8d, 0xc4c4c4, 0xfafafa),
                    0.5,
                ),
                INT,
            ),
            r(
                cursore(
                    "Ombre",
                    24.0,
                    -100.0,
                    100.0,
                    1.0,
                    0.0,
                    INT,
                    traccia(0x0c0c0c, 0x3d3d3d, 0x6e6e6e),
                    0.5,
                ),
                INT,
            ),
            r(
                cursore(
                    "Luminosità",
                    0.0,
                    -100.0,
                    100.0,
                    1.0,
                    0.0,
                    INT,
                    traccia(0x3c3c3c, 0x848484, 0xcfcfcf),
                    0.5,
                ),
                INT,
            ),
            r(
                cursore(
                    "Punto nero",
                    4.0,
                    -100.0,
                    100.0,
                    1.0,
                    0.0,
                    INT,
                    traccia(0x000000, 0x1d1d1d, 0x3a3a3a),
                    0.5,
                ),
                INT,
            ),
        ],
        vec![
            r(
                cursore(
                    "Saturazione",
                    0.0,
                    -100.0,
                    100.0,
                    1.0,
                    0.0,
                    INT,
                    traccia(0x8f8f8f, 0xb4695f, 0xd94b3f),
                    0.5,
                ),
                INT,
            ),
            r(
                cursore(
                    "Vividezza",
                    18.0,
                    -100.0,
                    100.0,
                    1.0,
                    0.0,
                    INT,
                    traccia(0x8f8f8f, 0x6498a9, 0x3aa6c9),
                    0.5,
                ),
                INT,
            ),
        ],
    ]
}

pub fn opacita() -> Parametro {
    let g = c(0x888888);
    let mut p = cursore(
        "Opacità",
        100.0,
        0.0,
        100.0,
        1.0,
        100.0,
        Formato {
            decimali: 0,
            segno: false,
            suffisso: "%",
        },
        [g; 4],
        0.5,
    );
    p.testo = "100%".into();
    p
}

fn maschera_sfumata() -> Image {
    let mut b = SharedPixelBuffer::<Rgba8Pixel>::new(28, 28);
    for (y, riga) in b.make_mut_slice().chunks_mut(28).enumerate() {
        // bianco in alto, nero dal 62% in giù (come il mockup)
        let t = ((y as f32 / 27.0 - 0.1) / 0.52).clamp(0.0, 1.0);
        let v = (255.0 * (1.0 - t)) as u8;
        riga.fill(Rgba8Pixel {
            r: v,
            g: v,
            b: v,
            a: 255,
        });
    }
    Image::from_rgba8(b)
}

pub fn livelli() -> Vec<Livello> {
    let l = |nome: &str, sotto: &str, tipo, sel, mini: Option<&str>, mask: Option<Image>| Livello {
        nome: nome.into(),
        sotto: sotto.into(),
        tipo,
        selezionato: sel,
        miniatura: mini.map(immagine).unwrap_or_default(),
        ha_maschera: mask.is_some(),
        maschera: mask.unwrap_or_default(),
    };
    vec![
        l(
            "Firma.png",
            "Moltiplica, 80%",
            0,
            false,
            Some("s465.jpg"),
            None,
        ),
        l(
            "Cielo più scuro",
            "Sfumatura lineare",
            1,
            false,
            None,
            Some(maschera_sfumata()),
        ),
        l(
            "Soggetto più chiaro",
            "Soggetto meno pennello",
            1,
            false,
            None,
            Some(immagine("mini-soggetto.png")),
        ),
        l("Sviluppo", "DSC_4127.NEF", 2, true, Some("s1011.jpg"), None),
    ]
}

pub fn striscia() -> Vec<Fotogramma> {
    [
        "1011", "469", "434", "473", "177", "1015", "1036", "1039", "1018", "484", "416",
    ]
    .iter()
    .enumerate()
    .map(|(k, id)| Fotogramma {
        nome: format!("DSC_{}.NEF", 4127 + k * 3 + k / 3).into(),
        miniatura: immagine(&format!("s{id}.jpg")),
        modificata: matches!(k, 0 | 2 | 5),
        selezionata: k == 0,
    })
    .collect()
}

pub fn foto() -> Image {
    immagine("hero.jpg")
}
