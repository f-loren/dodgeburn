//! Ritaglio e raddrizzatura (SPEC §3.2, S2): un rettangolo, forse inclinato, in coordinate della foto non
//! ritagliata, più una rotazione di 90°. Il ritaglio è uno solo e appartiene al documento; maschere e ritocchi
//! restano in coordinate della foto intera, quindi ritagliare o raddrizzare non li sposta (prova L1).
//!
//! Convenzioni: pixel della foto con l'origine in alto a sinistra e y verso il basso; `angolo` in gradi, positivo
//! = il contenuto gira in senso orario (come il cursore «Angolo» del mockup); `quarti` = rotazioni orarie di 90°
//! dell'uscita. Il rapporto riguarda il rettangolo prima dei quarti: dopo un quarto una forma 3:2 esce 2:3.
//!
//! `applica` è il riferimento su CPU, `Motore::ritaglia` lo stesso calcolo su GPU (compute, bilineare con
//! `textureLoad`, a bande di righe d'uscita); `tests/ritaglio.rs` li confronta.
//! shortcut: la foto passa da una texture f32 a quattro canali, al più 8192 pixel per lato (come i livelli); da
//! cambiare con le piastrelle. Il campionamento è bilineare, senza filtro per le riduzioni forti.

use serde::{Deserialize, Serialize};
use wgpu::util::DeviceExt;

use crate::immagine::Immagine;
use crate::{Errore, Motore, errore};

/// L'angolo si limita a ±45°: oltre, conviene un quarto di giro.
pub const ANGOLO_MAX: f32 = 45.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Rapporto {
    Libero,
    /// larghezza / altezza del rettangolo, maggiore di zero (3:2 = 1,5)
    Fisso(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ritaglio {
    /// centro del rettangolo, in pixel della foto non ritagliata
    pub cx: f32,
    pub cy: f32,
    /// lati del rettangolo (prima dei quarti), in pixel della foto non ritagliata
    pub larghezza: f32,
    pub altezza: f32,
    pub angolo: f32,
    /// rotazioni orarie di 90° dell'uscita, da 0 a 3
    pub quarti: u8,
    pub rapporto: Rapporto,
}

impl Ritaglio {
    /// La foto intera, dritta, senza rotazione.
    pub fn intero(l: u32, a: u32) -> Self {
        Self {
            cx: l as f32 / 2.0,
            cy: a as f32 / 2.0,
            larghezza: l as f32,
            altezza: a as f32,
            angolo: 0.0,
            quarti: 0,
            rapporto: Rapporto::Libero,
        }
    }

    /// Vero se non cambia nulla della foto (il ritaglio di partenza).
    pub fn e_intero(&self, l: u32, a: u32) -> bool {
        *self == Self::intero(l, a)
    }

    /// Dimensioni dell'immagine ritagliata, con i quarti applicati.
    pub fn dimensioni(&self) -> (u32, u32) {
        let (w, h) = (
            self.larghezza.round().max(1.0),
            self.altezza.round().max(1.0),
        );
        let (w, h) = if self.quarti % 2 == 1 { (h, w) } else { (w, h) };
        (w as u32, h as u32)
    }

    /// Lo stesso ritaglio per una copia della foto in scala `f` (l'anteprima ridotta): i pixel si moltiplicano.
    pub fn in_scala(&self, f: f32) -> Self {
        Self {
            cx: self.cx * f,
            cy: self.cy * f,
            larghezza: self.larghezza * f,
            altezza: self.altezza * f,
            ..*self
        }
    }

    /// Semi-estensione in x e y del riquadro che racchiude il rettangolo inclinato.
    fn semiestensione(&self) -> (f32, f32) {
        let (s, c) = self.angolo.to_radians().sin_cos();
        let (s, c) = (s.abs(), c.abs());
        (
            (self.larghezza * c + self.altezza * s) / 2.0,
            (self.larghezza * s + self.altezza * c) / 2.0,
        )
    }

    /// Porta il rettangolo dentro la foto `l`×`a`: lo rimpicciolisce, con lo stesso rapporto fra i lati, se
    /// l'inclinazione o la misura lo fanno uscire, poi sposta il centro. Chiamarla dopo ogni modifica.
    pub fn riporta_dentro(&mut self, l: u32, a: u32) {
        let (l, a) = (l as f32, a as f32);
        let (ex, ey) = self.semiestensione();
        let f = (l / 2.0 / ex).min(a / 2.0 / ey).min(1.0);
        self.larghezza *= f;
        self.altezza *= f;
        let (ex, ey) = self.semiestensione();
        self.cx = self.cx.clamp(ex, (l - ex).max(ex));
        self.cy = self.cy.clamp(ey, (a - ey).max(ey));
    }

    /// Vero se i quattro angoli stanno dentro la foto (con una tolleranza di mezzo pixel).
    /// Un ritaglio che il motore può applicare a una foto `l`×`a`: numeri finiti, lati di almeno un pixel, angolo
    /// nei limiti, quarti da 0 a 3, rapporto positivo e tutto dentro la foto. Serve per quello che si legge da un file.
    pub fn valido(&self, l: u32, a: u32) -> bool {
        let numeri = [self.cx, self.cy, self.larghezza, self.altezza, self.angolo];
        numeri.iter().all(|v| v.is_finite())
            && self.larghezza >= 1.0
            && self.altezza >= 1.0
            && self.angolo.abs() <= ANGOLO_MAX
            && self.quarti < 4
            && !matches!(self.rapporto, Rapporto::Fisso(x) if !(x.is_finite() && x > 0.0))
            && self.dentro(l, a)
    }

    pub fn dentro(&self, l: u32, a: u32) -> bool {
        let (ex, ey) = self.semiestensione();
        ex <= self.cx + 0.5
            && ex <= l as f32 - self.cx + 0.5
            && ey <= self.cy + 0.5
            && ey <= a as f32 - self.cy + 0.5
    }

    /// Il rettangolo più grande, centrato nella foto, per un angolo e un rapporto (il «ritaglio automatico»
    /// dopo aver raddrizzato). `Libero` tiene il rapporto della foto.
    pub fn massimo(l: u32, a: u32, angolo: f32, rapporto: Rapporto) -> Self {
        let angolo = angolo.clamp(-ANGOLO_MAX, ANGOLO_MAX);
        let (s, c) = angolo.to_radians().sin_cos();
        let (s, c) = (s.abs(), c.abs());
        let r = match rapporto {
            Rapporto::Fisso(r) => r,
            Rapporto::Libero => l as f32 / a as f32,
        };
        // il riquadro del rettangolo w × w/r deve stare in l × a
        let w = (l as f32 / (c + s / r)).min(a as f32 / (s + c / r));
        Self {
            cx: l as f32 / 2.0,
            cy: a as f32 / 2.0,
            larghezza: w,
            altezza: w / r,
            angolo,
            quarti: 0,
            rapporto,
        }
    }

    /// Cambia il rapporto: con `Fisso` il rettangolo si stringe, restando centrato, alla forma più grande che
    /// ci sta dentro; con `Libero` resta com'è.
    pub fn imposta_rapporto(&mut self, rapporto: Rapporto) {
        self.rapporto = rapporto;
        if let Rapporto::Fisso(r) = rapporto {
            let w = self.larghezza.min(self.altezza * r);
            self.larghezza = w;
            self.altezza = w / r;
        }
    }

    /// Imposta la larghezza; con rapporto fisso l'altezza la segue. Il chiamante poi `riporta_dentro`.
    pub fn imposta_larghezza(&mut self, w: f32) {
        self.larghezza = w.max(1.0);
        if let Rapporto::Fisso(r) = self.rapporto {
            self.altezza = self.larghezza / r;
        }
    }

    /// Come `imposta_larghezza`, per l'altezza.
    pub fn imposta_altezza(&mut self, h: f32) {
        self.altezza = h.max(1.0);
        if let Rapporto::Fisso(r) = self.rapporto {
            self.larghezza = self.altezza * r;
        }
    }

    /// Raddrizza di `gradi` (limitati a ±45°); il rettangolo si riporta dentro la foto.
    pub fn imposta_angolo(&mut self, gradi: f32, l: u32, a: u32) {
        self.angolo = if gradi.is_nan() {
            0.0
        } else {
            gradi.clamp(-ANGOLO_MAX, ANGOLO_MAX)
        };
        self.riporta_dentro(l, a);
    }

    /// Ruota l'uscita di `n` quarti di giro orari (negativi: antiorari).
    pub fn ruota(&mut self, n: i32) {
        self.quarti = (i32::from(self.quarti) + n).rem_euclid(4) as u8;
    }

    /// Da un punto dell'uscita (centrato, in pixel d'uscita) al punto della foto, rispetto al centro del
    /// ritaglio: due passi, i quarti in modo esatto e poi l'angolo. Matrice 2×2 per riga: [m00 m01 m10 m11].
    /// Con angolo zero i quarti restano permutazioni esatte, senza `sin` e `cos` di π/2.
    pub fn matrice(&self) -> [f32; 4] {
        // inverso di `quarti` giri orari di 90°: (x, y) → (y, −x) a ogni giro
        let mut q = [1.0f32, 0.0, 0.0, 1.0];
        for _ in 0..self.quarti {
            q = [q[2], q[3], -q[0], -q[1]];
        }
        // inverso dell'angolo orario θ: rotazione di −θ, [c s; −s c]
        let (s, c) = self.angolo.to_radians().sin_cos();
        let r = [c, s, -s, c];
        [
            r[0] * q[0] + r[1] * q[2],
            r[0] * q[1] + r[1] * q[3],
            r[2] * q[0] + r[3] * q[2],
            r[2] * q[1] + r[3] * q[3],
        ]
    }

    /// Riferimento su CPU: la foto ritagliata e raddrizzata, bilineare (bordi tenuti al pixel estremo).
    pub fn applica(&self, img: &Immagine) -> Immagine {
        let (ow, oh) = self.dimensioni();
        let m = self.matrice();
        let (l, a) = (img.larghezza as usize, img.altezza as usize);
        let mut rgb = Vec::with_capacity((ow * oh * 3) as usize);
        for v in 0..oh {
            for u in 0..ow {
                let dx = u as f32 + 0.5 - ow as f32 / 2.0;
                let dy = v as f32 + 0.5 - oh as f32 / 2.0;
                // coordinate del pixel nella foto, con il centro dei pixel sugli interi
                let x = self.cx + m[0] * dx + m[1] * dy - 0.5;
                let y = self.cy + m[2] * dx + m[3] * dy - 0.5;
                let (x0, y0) = (x.floor(), y.floor());
                let (fx, fy) = (x - x0, y - y0);
                let ix = |i: f32| (i.max(0.0) as usize).min(l - 1);
                let iy = |i: f32| (i.max(0.0) as usize).min(a - 1);
                let px = |xi: usize, yi: usize, k: usize| img.rgb[(yi * l + xi) * 3 + k];
                for k in 0..3 {
                    let alto =
                        px(ix(x0), iy(y0), k) * (1.0 - fx) + px(ix(x0 + 1.0), iy(y0), k) * fx;
                    let basso = px(ix(x0), iy(y0 + 1.0), k) * (1.0 - fx)
                        + px(ix(x0 + 1.0), iy(y0 + 1.0), k) * fx;
                    rgb.push(alto * (1.0 - fy) + basso * fy);
                }
            }
        }
        Immagine {
            larghezza: ow,
            altezza: oh,
            rgb,
            avviso: img.avviso.clone(),
            vista: img.vista,
            bianco: img.bianco.clone(),
        }
    }
}

const SHADER: &str = include_str!("shaders/ritaglio.wgsl");

impl Motore {
    /// Come `Ritaglio::applica`, sulla GPU.
    pub fn ritaglia(&self, img: &Immagine, r: &Ritaglio) -> Result<Immagine, Errore> {
        let tetto = self.device.limits().max_storage_buffer_binding_size / 2;
        self.ritaglia_a_bande(img, r, tetto)
    }

    /// Come `ritaglia`, con bande d'uscita di al più `tetto` byte (le prove lo abbassano per provare le bande).
    pub fn ritaglia_a_bande(
        &self,
        img: &Immagine,
        r: &Ritaglio,
        tetto: u64,
    ) -> Result<Immagine, Errore> {
        let limite = self.device.limits().max_texture_dimension_2d;
        if img.larghezza.max(img.altezza) > limite {
            return Err(Errore(format!(
                "immagine di {}×{} pixel: la GPU non regge più di {limite} per lato",
                img.larghezza, img.altezza
            )));
        }
        let (ow, oh) = r.dimensioni();
        let m = r.matrice();
        let rgba: Vec<u8> = img
            .rgb
            .chunks_exact(3)
            .flat_map(|c| [c[0], c[1], c[2], 1.0])
            .flat_map(f32::to_ne_bytes)
            .collect();
        let texture = self.device.create_texture_with_data(
            &self.queue,
            &wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: img.larghezza,
                    height: img.altezza,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &rgba,
        );
        let vista = texture.create_view(&Default::default());
        let pipeline = self.ritaglio.get_or_init(|| {
            let modulo = self
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: None,
                    source: wgpu::ShaderSource::Wgsl(SHADER.into()),
                });
            self.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: None,
                    layout: None,
                    module: &modulo,
                    entry_point: Some("ritaglia"),
                    compilation_options: Default::default(),
                    cache: None,
                })
        });
        let buffer = |dimensione: u64, uso| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: dimensione,
                usage: uso,
                mapped_at_creation: false,
            })
        };
        let b_param = buffer(
            12 * 4,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        let righe_per_banda = ((tetto / (u64::from(ow) * 12)) as u32).clamp(1, oh);
        let mut rgb = Vec::with_capacity((ow * oh * 3) as usize);
        for y0 in (0..oh).step_by(righe_per_banda as usize) {
            let righe = righe_per_banda.min(oh - y0);
            let n = u64::from(ow * righe) * 12;
            let b_out = buffer(
                n,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            );
            let b_lettura = buffer(
                n,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            );
            let parole = [
                ow,
                oh,
                y0,
                righe,
                r.cx.to_bits(),
                r.cy.to_bits(),
                m[0].to_bits(),
                m[1].to_bits(),
                m[2].to_bits(),
                m[3].to_bits(),
                0,
                0,
            ];
            let dati: Vec<u8> = parole.iter().flat_map(|v| v.to_ne_bytes()).collect();
            self.queue.write_buffer(&b_param, 0, &dati);
            let gruppo = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: b_param.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&vista),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: b_out.as_entire_binding(),
                    },
                ],
            });
            let mut enc = self.device.create_command_encoder(&Default::default());
            {
                let mut passo = enc.begin_compute_pass(&Default::default());
                passo.set_pipeline(pipeline);
                passo.set_bind_group(0, &gruppo, &[]);
                passo.dispatch_workgroups(ow.div_ceil(8), righe.div_ceil(8), 1);
            }
            enc.copy_buffer_to_buffer(&b_out, 0, &b_lettura, 0, n);
            self.queue.submit([enc.finish()]);

            let (tx, rx) = std::sync::mpsc::channel();
            b_lettura.map_async(wgpu::MapMode::Read, .., move |r| {
                let _ = tx.send(r);
            });
            self.device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(errore)?;
            rx.recv().map_err(errore)?.map_err(errore)?;
            let letto = b_lettura.get_mapped_range(..).map_err(errore)?;
            rgb.extend(
                letto
                    .chunks_exact(4)
                    .map(|c| f32::from_ne_bytes([c[0], c[1], c[2], c[3]])),
            );
        }
        Ok(Immagine {
            larghezza: ow,
            altezza: oh,
            rgb,
            avviso: img.avviso.clone(),
            vista: img.vista,
            bianco: img.bianco.clone(),
        })
    }
}
