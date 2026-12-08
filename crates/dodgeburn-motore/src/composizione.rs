//! Composizione dei livelli su GPU (compute wgpu): lo stesso calcolo di `Documento::compone`, a bande di righe
//! come `gpu.rs` (un buffer ha un tetto), un passo per livello. Le immagini dei livelli di pixel stanno in texture
//! (un buffer da 24 MP in f32 supera il tetto) e si leggono pixel per pixel, senza filtro di wgpu: l'interpolazione
//! è nello shader, uguale a quella della CPU.
//! shortcut: un livello di pixel è una texture a quattro canali f32 (16 byte a pixel); da cambiare con le piastrelle.

use crate::livelli::{Contenuto, Documento};
use crate::toni::Percentili;
use crate::{Errore, Motore, errore};
use wgpu::util::DeviceExt;

fn byte(valori: &[u32]) -> Vec<u8> {
    valori.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

const SHADER: [&str; 2] = [
    include_str!("shaders/regolazioni.wgsl"),
    include_str!("shaders/composizione.wgsl"),
];

impl Motore {
    /// Il documento composto sulla GPU: Rec. 2020 lineare, tre `f32` per pixel.
    pub fn compone(&self, doc: &Documento) -> Result<Vec<f32>, Errore> {
        // metà del tetto: lascia margine ai buffer vicini
        let tetto = self.device.limits().max_storage_buffer_binding_size / 2;
        self.compone_a_bande(doc, tetto)
    }

    /// Come `compone`, con bande di al più `tetto` byte (le prove lo abbassano per provare le bande).
    pub fn compone_a_bande(&self, doc: &Documento, tetto: u64) -> Result<Vec<f32>, Errore> {
        let (l, a) = (doc.fondo.larghezza as usize, doc.fondo.altezza as usize);
        let livelli: Vec<_> = doc.livelli.iter().filter(|x| x.conta()).collect();
        let analisi = doc.analisi();
        let (guida, (cl, ca)) = analisi.as_ref().map_or((&[0.0][..], (1, 1)), |x| x.celle());

        let pipeline = self.composizione.get_or_init(|| {
            let modulo = self
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: None,
                    source: wgpu::ShaderSource::Wgsl(SHADER.concat().into()),
                });
            self.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: None,
                    layout: None,
                    module: &modulo,
                    entry_point: Some("compone"),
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
        let dal_cpu = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let b_guida = buffer((guida.len() * 4) as u64, dal_cpu);
        self.queue.write_buffer(
            &b_guida,
            0,
            &byte(&guida.iter().map(|v| v.to_bits()).collect::<Vec<_>>()),
        );

        // per ogni livello: i suoi dati fissi (`Strato`) e la texture; i livelli di regolazione ne ricevono una finta
        let limite = self.device.limits().max_texture_dimension_2d;
        let texture = |larghezza: u32,
                       altezza: u32,
                       rgba: &[f32]|
         -> Result<wgpu::Texture, Errore> {
            if larghezza.max(altezza) > limite {
                return Err(Errore(format!(
                    "immagine di {larghezza}×{altezza} pixel: la GPU non regge più di {limite} per lato"
                )));
            }
            Ok(self.device.create_texture_with_data(
                &self.queue,
                &wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d {
                        width: larghezza,
                        height: altezza,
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
                &rgba
                    .iter()
                    .flat_map(|v| v.to_ne_bytes())
                    .collect::<Vec<u8>>(),
            ))
        };
        // le maschere si preparano una volta sola, qui: i piani delle parti geometriche vanno alla GPU a bande come la
        // foto, le parti di luminanza e di colore si valutano nello shader su ciò che sta sotto
        let compilate: Vec<(Vec<Vec<f32>>, Vec<u32>)> = livelli
            .iter()
            .map(|x| {
                x.maschera
                    .as_ref()
                    .map_or_else(Default::default, |m| m.per_gpu(l, a))
            })
            .collect();
        let mut strati = Vec::new();
        for liv in &livelli {
            let (tipo, vista, m, (lw, la)) = match &liv.contenuto {
                Contenuto::Regolazione(_) => (0, texture(1, 1, &[0.0; 4])?, [0.0; 6], (1, 1)),
                Contenuto::Pixel(p) => {
                    let img = &p.immagine;
                    let rgba: Vec<f32> = img
                        .rgb
                        .chunks_exact(3)
                        .flat_map(|c| [c[0], c[1], c[2], 1.0])
                        .collect();
                    (
                        1,
                        texture(img.larghezza, img.altezza, &rgba)?,
                        p.inversa(),
                        (img.larghezza, img.altezza),
                    )
                }
            };
            let (con_maschera, inverti, parti) = match &liv.maschera {
                Some(m) => (1, u32::from(m.inverti), &compilate[strati.len()].1[..]),
                None => (0, 0, &[][..]),
            };
            let parole: Vec<u32> = [tipo, liv.fusione.codice(), liv.opacita.to_bits(), lw, la]
                .into_iter()
                .chain(m.map(f32::to_bits))
                .chain([con_maschera, inverti, (parti.len() / 8) as u32])
                .chain(parti.iter().copied())
                .collect();
            // l'array finale dello shader vuole almeno un elemento anche quando le parti sono zero
            let b = buffer(parole.len().max(14 + 8) as u64 * 4, dal_cpu);
            self.queue.write_buffer(&b, 0, &byte(&parole));
            strati.push((b, vista.create_view(&Default::default())));
        }

        // un buffer di piani ha un tetto come gli altri: più piani, meno righe per banda
        let piani_al_piu = compilate.iter().map(|c| c.0.len()).fold(3, usize::max);
        let righe_per_banda = ((tetto / (l as u64 * 4 * piani_al_piu as u64)) as usize).clamp(1, a);
        let tutto = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_SRC
            | wgpu::BufferUsages::COPY_DST;
        let mut fuori = Vec::with_capacity(doc.fondo.rgb.len());
        for y0 in (0..a).step_by(righe_per_banda) {
            let righe = righe_per_banda.min(a - y0);
            let n = (l * righe * 3) as u64 * 4;
            let (mut sotto, mut sopra) = (buffer(n, tutto), buffer(n, tutto));
            let b_lettura = buffer(
                n,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            );
            let banda: Vec<u32> = doc.fondo.rgb[y0 * l * 3..(y0 + righe) * l * 3]
                .iter()
                .map(|v| v.to_bits())
                .collect();
            self.queue.write_buffer(&sotto, 0, &byte(&banda));

            let mut enc = self.device.create_command_encoder(&Default::default());
            for ((liv, (b_strato, vista)), (piani, _)) in
                livelli.iter().zip(&strati).zip(&compilate)
            {
                let neutra = Default::default();
                let r = match &liv.contenuto {
                    Contenuto::Regolazione(r) => r,
                    Contenuto::Pixel(_) => &neutra,
                };
                let p = analisi
                    .as_ref()
                    .map(|x| x.percentili(r.esposizione))
                    .unwrap_or(Percentili {
                        p005: 0.0,
                        p05: 0.0,
                        p50: 0.0,
                        p95: 0.0,
                        p995: 0.0,
                    });
                let intero = [
                    l as u32,
                    a as u32,
                    y0 as u32,
                    righe as u32,
                    cl as u32,
                    ca as u32,
                    u32::from(analisi.is_some() && r.serve_l_analisi()),
                    0,
                ];
                let reali = [
                    r.temperatura,
                    r.tinta,
                    r.esposizione,
                    r.saturazione,
                    r.vividezza,
                    r.contrasto,
                    r.alte_luci,
                    r.ombre,
                    r.punto_nero,
                    r.luminosita,
                    p.p05,
                    p.p50,
                    p.p95,
                    r.esposizione.clamp(-5.0, 5.0),
                ];
                // in coda i cinque parametri della curva di vista, a zero: la composizione resta in scena lineare
                let parole: Vec<u32> = intero
                    .into_iter()
                    .chain(reali.map(f32::to_bits))
                    .chain([0; 5])
                    .collect();
                let b_param = buffer(parole.len() as u64 * 4, dal_cpu);
                self.queue.write_buffer(&b_param, 0, &byte(&parole));

                let gruppo = |indice: u32, voci: Vec<wgpu::BindGroupEntry>| {
                    self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: None,
                        layout: &pipeline.get_bind_group_layout(indice),
                        entries: &voci,
                    })
                };
                let g0 = gruppo(
                    0,
                    [&b_param, &b_guida, &sotto, &sopra]
                        .iter()
                        .enumerate()
                        .map(|(i, b)| wgpu::BindGroupEntry {
                            binding: i as u32,
                            resource: b.as_entire_binding(),
                        })
                        .collect(),
                );
                // i piani della banda uno dopo l'altro, ciascuno di `l × righe` valori
                let b_maschera = buffer(((l * righe * piani.len()).max(1)) as u64 * 4, dal_cpu);
                for (k, piano) in piani.iter().enumerate() {
                    let banda: Vec<u32> = piano[y0 * l..(y0 + righe) * l]
                        .iter()
                        .map(|v| v.to_bits())
                        .collect();
                    self.queue
                        .write_buffer(&b_maschera, (k * l * righe) as u64 * 4, &byte(&banda));
                }
                let g1 = gruppo(
                    1,
                    vec![
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: b_strato.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(vista),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: b_maschera.as_entire_binding(),
                        },
                    ],
                );
                {
                    let mut passo = enc.begin_compute_pass(&Default::default());
                    passo.set_pipeline(pipeline);
                    passo.set_bind_group(0, &g0, &[]);
                    passo.set_bind_group(1, &g1, &[]);
                    passo.dispatch_workgroups(
                        (l as u32).div_ceil(8),
                        (righe as u32).div_ceil(8),
                        1,
                    );
                }
                std::mem::swap(&mut sotto, &mut sopra);
            }
            enc.copy_buffer_to_buffer(&sotto, 0, &b_lettura, 0, n);
            self.queue.submit([enc.finish()]);

            let (tx, rx) = std::sync::mpsc::channel();
            b_lettura.map_async(wgpu::MapMode::Read, .., move |r| {
                let _ = tx.send(r);
            });
            self.device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(errore)?;
            rx.recv().map_err(errore)?.map_err(errore)?;
            let dati = b_lettura.get_mapped_range(..).map_err(errore)?;
            fuori.extend(
                dati.chunks_exact(4)
                    .map(|c| f32::from_ne_bytes([c[0], c[1], c[2], c[3]])),
            );
        }
        Ok(fuori)
    }
}
