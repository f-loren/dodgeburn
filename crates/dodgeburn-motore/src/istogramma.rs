//! L'istogramma della foto come si vede in finestra: quanti pixel hanno ogni codice a 8 bit sRGB, per rosso,
//! verde, blu e luminanza. Lo conta la GPU insieme allo sviluppo (`Motore::sviluppa_con_istogramma`, shader
//! `istogramma.wgsl`); `da_pixel` è lo stesso conto su CPU, il riferimento delle prove.

use crate::colore::{REC2020_A_SRGB, per, srgb_codifica};
use crate::{Errore, Motore, errore};

const SHADER: &str = include_str!("shaders/istogramma.wgsl");

pub const CODICI: usize = 256;
/// Canali nell'ordine di `Istogramma::canali`.
pub const CANALI: usize = 4;
pub const R: usize = 0;
pub const G: usize = 1;
pub const B: usize = 2;
pub const LUMINANZA: usize = 3;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Istogramma {
    /// Per ogni canale (R, G, B, luminanza), i pixel di ogni codice da 0 a 255.
    pub canali: [[u32; CODICI]; CANALI],
}

impl Istogramma {
    /// Il riferimento su CPU: pixel in Rec. 2020 lineare, tre `f32` ciascuno, fuori gamut tagliato.
    pub fn da_pixel(rgb: &[f32]) -> Self {
        let mut h = Self {
            canali: [[0; CODICI]; CANALI],
        };
        for p in rgb.chunks_exact(3) {
            let c =
                per(&REC2020_A_SRGB, [p[0], p[1], p[2]]).map(|v| srgb_codifica(v.clamp(0.0, 1.0)));
            let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            for (k, v) in [c[0], c[1], c[2], l].into_iter().enumerate() {
                h.canali[k][((v * 255.0 + 0.5) as usize).min(CODICI - 1)] += 1;
            }
        }
        h
    }

    /// `N` colonne per canale, alte da 0 a 1, da disegnare come curve (`N` divide 256). Il tetto è il terzo
    /// valore più alto della luminanza (scelta del mockup): il picco dei neri o dei bianchi bruciati sta in
    /// cima senza schiacciare il resto.
    pub fn curve<const N: usize>(&self) -> [[f32; N]; CANALI] {
        let mut colonne = [[0.0_f32; N]; CANALI];
        for (col, canale) in colonne.iter_mut().zip(&self.canali) {
            for (i, &c) in canale.iter().enumerate() {
                col[i * N / CODICI] += c as f32;
            }
        }
        let mut l = colonne[LUMINANZA];
        l.sort_by(f32::total_cmp);
        let tetto = l[N.saturating_sub(3)].max(1.0);
        colonne.map(|col| col.map(|v| (v / tetto).min(1.0)))
    }
}

/// I contatori sulla GPU di una foto sviluppata a bande: ogni banda li aumenta, alla fine si leggono.
pub(crate) struct Conteggio {
    contatori: wgpu::Buffer,
}

impl Motore {
    pub(crate) fn conteggio(&self) -> Conteggio {
        Conteggio {
            contatori: self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (CANALI * CODICI * 4) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false, // wgpu lo azzera
            }),
        }
    }
}

impl Conteggio {
    /// Accoda al codificatore il conteggio dei pixel di `pixel` (Rec. 2020 lineare, tre `f32` ciascuno).
    pub(crate) fn aggiungi(
        &self,
        m: &Motore,
        enc: &mut wgpu::CommandEncoder,
        pixel: &wgpu::Buffer,
    ) {
        let pipeline = m.istogramma.get_or_init(|| {
            let modulo = m.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(SHADER.into()),
            });
            m.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: None,
                    layout: None,
                    module: &modulo,
                    entry_point: Some("istogramma"),
                    compilation_options: Default::default(),
                    cache: None,
                })
        });
        let gruppo = m.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: pixel.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.contatori.as_entire_binding(),
                },
            ],
        });
        let pixel_per_gruppo = 256 * 16; // FILI × PER_FILO dello shader
        let mut passo = enc.begin_compute_pass(&Default::default());
        passo.set_pipeline(pipeline);
        passo.set_bind_group(0, &gruppo, &[]);
        passo.dispatch_workgroups((pixel.size() / 12).div_ceil(pixel_per_gruppo) as u32, 1, 1);
    }

    pub(crate) fn leggi(self, m: &Motore) -> Result<Istogramma, Errore> {
        let n = self.contatori.size();
        let lettura = m.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: n,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = m.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(&self.contatori, 0, &lettura, 0, n);
        m.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        lettura.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        m.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(errore)?;
        rx.recv().map_err(errore)?.map_err(errore)?;
        let dati = lettura.get_mapped_range(..).map_err(errore)?;
        let mut h = Istogramma {
            canali: [[0; CODICI]; CANALI],
        };
        for (v, c) in h.canali.iter_mut().flatten().zip(dati.chunks_exact(4)) {
            *v = u32::from_ne_bytes([c[0], c[1], c[2], c[3]]);
        }
        Ok(h)
    }
}

#[cfg(test)]
mod prove {
    use super::*;

    #[test]
    fn il_riferimento_conta_ogni_pixel_in_ogni_canale() {
        // nero, grigio medio, bianco: un pixel per canale agli estremi, uno in mezzo
        let h = Istogramma::da_pixel(&[0.0, 0.0, 0.0, 0.1845, 0.1845, 0.1845, 1.0, 1.0, 1.0]);
        for c in h.canali {
            assert_eq!(c.iter().sum::<u32>(), 3);
            assert_eq!((c[0], c[255]), (1, 1));
            assert_eq!(c[1..255].iter().sum::<u32>(), 1);
        }
    }

    #[test]
    fn le_curve_si_fermano_a_uno_e_il_picco_dei_neri_non_schiaccia_il_resto() {
        let mut h = Istogramma {
            canali: [[0; CODICI]; CANALI],
        };
        h.canali[LUMINANZA][0] = 1_000_000;
        h.canali[LUMINANZA][128] = 40;
        h.canali[LUMINANZA][200] = 20; // le colonne 200 e 201 sommano 40, come la 128
        h.canali[LUMINANZA][201] = 20;
        let c = h.curve::<64>();
        assert_eq!(c[LUMINANZA][0], 1.0);
        assert_eq!((c[LUMINANZA][32], c[LUMINANZA][50]), (1.0, 1.0)); // il tetto è il terzo valore: 40
        assert_eq!(c[R], [0.0; 64]);
    }
}
