//! Le regolazioni e i toni su GPU (compute wgpu): lo stesso calcolo di `Regolazioni::applica`, a bande di
//! righe perché un buffer di memoria della GPU ha un tetto (128 MiB di base, meno di una foto da 24 MP in f32).
//! Percentili e guida dei toni si misurano ancora sulla CPU (`toni::analizza`) e si caricano.
//! La vista (sigmoide dei RAW) si applica qui solo per lo schermo (`sviluppa_con_istogramma`), così anche l'istogramma
//! conta ciò che si vede; l'esportazione resta in scena lineare e la applica `Immagine::in_8bit`.
//! shortcut: analisi sulla CPU e foto che passa da un buffer, non da una texture; da cambiare quando la foto va a schermo.

use crate::immagine::Immagine;
use crate::istogramma::Istogramma;
use crate::regolazioni::Regolazioni;
use crate::ritaglio::Ritaglio;
use crate::toni::{Analisi, analizza};
use crate::vista::{Vista, per_la_gpu};
use crate::{Errore, Motore, errore};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

const SHADER: &str = include_str!("shaders/regolazioni.wgsl");

fn byte(valori: &[u32]) -> Vec<u8> {
    valori.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

impl Motore {
    /// Applica `r` a `img` sulla GPU e restituisce i pixel in Rec. 2020 lineare, tre `f32` per pixel.
    pub fn sviluppa(&self, img: &Immagine, r: &Regolazioni) -> Result<Vec<f32>, Errore> {
        let analisi = r
            .serve_l_analisi()
            .then(|| analizza(&img.rgb, img.larghezza as usize, img.altezza as usize));
        self.sviluppa_con(img, r, analisi.as_ref())
    }

    /// La foto com'è nell'esportazione: le regolazioni sulla GPU (con il bianco dei RAW, come fa lo schermo) e poi,
    /// se c'è, il ritaglio con il raddrizzamento, in pixel di `img`. Torna in scena lineare con la vista di `img`
    /// ancora da applicare: la applica `immagine::esporta`. Si ferma fra un passo e l'altro quando `annulla` è vera.
    /// shortcut: un passo già partito sulla GPU non si interrompe a metà; il segnale si guarda fra i passi (misura,
    /// bianco, regolazioni, ritaglio) e dentro la scrittura del file; da stringere se la prova sul Mac dice più di 100 ms.
    pub fn sviluppa_foto(
        &self,
        mut img: Immagine,
        r: &Regolazioni,
        ritaglio: Option<&Ritaglio>,
        annulla: &AtomicBool,
    ) -> Result<Immagine, Errore> {
        let ferma = || {
            if annulla.load(Relaxed) {
                Err(errore("annullata"))
            } else {
                Ok(())
            }
        };
        // la misura si prende sulla foto com'è, prima del bianco, come sull'anteprima
        let analisi = r
            .serve_l_analisi()
            .then(|| analizza(&img.rgb, img.larghezza as usize, img.altezza as usize));
        ferma()?;
        let r = match img.matrice_bianco(r) {
            Some(m) => {
                let r = img.senza_bianco(r);
                img.applica_matrice(&m);
                r
            }
            None => *r,
        };
        ferma()?;
        img.rgb = self.sviluppa_con(&img, &r, analisi.as_ref())?;
        ferma()?;
        match ritaglio {
            Some(t) => self.ritaglia(&img, t),
            None => Ok(img),
        }
    }

    /// Come `sviluppa` con l'analisi già misurata sulla stessa foto: l'interfaccia la misura una volta e poi
    /// muove i cursori. Senza analisi alte luci, ombre e contrasto restano fermi.
    pub fn sviluppa_con(
        &self,
        img: &Immagine,
        r: &Regolazioni,
        analisi: Option<&Analisi>,
    ) -> Result<Vec<f32>, Errore> {
        // metà del tetto: lascia margine ai buffer vicini
        let tetto = self.device.limits().max_storage_buffer_binding_size / 2;
        self.sviluppa_a_bande(img, r, analisi, tetto)
    }

    /// Come `sviluppa_con`, ma i pixel tornano come li mostra lo schermo: la vista della foto (`img.vista`, la
    /// sigmoide dei RAW) è già applicata e chi li disegna non deve rifarla. In più l'istogramma di quella foto,
    /// contato sulla GPU nello stesso giro.
    pub fn sviluppa_con_istogramma(
        &self,
        img: &Immagine,
        r: &Regolazioni,
        analisi: Option<&Analisi>,
    ) -> Result<(Vec<f32>, Istogramma), Errore> {
        let tetto = self.device.limits().max_storage_buffer_binding_size / 2;
        self.sviluppa_con_istogramma_a_bande(img, r, analisi, tetto)
    }

    /// Come `sviluppa_con_istogramma`, con bande di al più `tetto` byte.
    pub fn sviluppa_con_istogramma_a_bande(
        &self,
        img: &Immagine,
        r: &Regolazioni,
        analisi: Option<&Analisi>,
        tetto: u64,
    ) -> Result<(Vec<f32>, Istogramma), Errore> {
        let (pixel, h) = self.sviluppa_e_conta(img, r, analisi, tetto, true, img.vista)?;
        Ok((pixel, h.expect("contato")))
    }

    /// Come `sviluppa_con`, con bande di al più `tetto` byte (le prove lo abbassano per provare le bande).
    pub fn sviluppa_a_bande(
        &self,
        img: &Immagine,
        r: &Regolazioni,
        analisi: Option<&Analisi>,
        tetto: u64,
    ) -> Result<Vec<f32>, Errore> {
        Ok(self
            .sviluppa_e_conta(img, r, analisi, tetto, false, Vista::Passthrough)?
            .0)
    }

    fn sviluppa_e_conta(
        &self,
        img: &Immagine,
        r: &Regolazioni,
        analisi: Option<&Analisi>,
        tetto: u64,
        conta: bool,
        vista: Vista,
    ) -> Result<(Vec<f32>, Option<Istogramma>), Errore> {
        let (l, a) = (img.larghezza as usize, img.altezza as usize);
        let (guida, (cl, ca)) = analisi.map_or((&[0.0][..], (1, 1)), |x| x.celle());
        let p = analisi
            .map(|x| x.percentili(r.esposizione))
            .unwrap_or(crate::toni::Percentili {
                p005: 0.0,
                p05: 0.0,
                p50: 0.0,
                p95: 0.0,
                p995: 0.0,
            });

        let pipeline = self.sviluppo.get_or_init(|| {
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
                    entry_point: Some("sviluppa"),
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
        let (codice_vista, curva) = per_la_gpu(vista);
        let b_param = buffer(27 * 4, dal_cpu);

        let conteggio = conta.then(|| self.conteggio());
        let righe_per_banda = ((tetto / (l as u64 * 12)) as usize).clamp(1, a);
        let mut fuori = Vec::with_capacity(img.rgb.len());
        for y0 in (0..a).step_by(righe_per_banda) {
            let righe = righe_per_banda.min(a - y0);
            let n = (l * righe * 3) as u64 * 4;
            let b_in = buffer(n, dal_cpu);
            let b_out = buffer(
                n,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            );
            let b_lettura = buffer(
                n,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            );
            let banda: Vec<u32> = img.rgb[y0 * l * 3..(y0 + righe) * l * 3]
                .iter()
                .map(|v| v.to_bits())
                .collect();
            self.queue.write_buffer(&b_in, 0, &byte(&banda));
            let intero = [
                l as u32,
                a as u32,
                y0 as u32,
                righe as u32,
                cl as u32,
                ca as u32,
                u32::from(analisi.is_some()),
                codice_vista,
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
            ]
            .into_iter()
            .chain(curva);
            let tutti: Vec<u32> = intero.into_iter().chain(reali.map(f32::to_bits)).collect();
            self.queue.write_buffer(&b_param, 0, &byte(&tutti));

            let gruppo = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[&b_param, &b_guida, &b_in, &b_out]
                    .iter()
                    .enumerate()
                    .map(|(i, b)| wgpu::BindGroupEntry {
                        binding: i as u32,
                        resource: b.as_entire_binding(),
                    })
                    .collect::<Vec<_>>(),
            });
            let mut enc = self.device.create_command_encoder(&Default::default());
            {
                let mut passo = enc.begin_compute_pass(&Default::default());
                passo.set_pipeline(pipeline);
                passo.set_bind_group(0, &gruppo, &[]);
                passo.dispatch_workgroups((l as u32).div_ceil(8), (righe as u32).div_ceil(8), 1);
            }
            if let Some(c) = &conteggio {
                c.aggiungi(self, &mut enc, &b_out);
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
            let dati = b_lettura.get_mapped_range(..).map_err(errore)?;
            fuori.extend(
                dati.chunks_exact(4)
                    .map(|c| f32::from_ne_bytes([c[0], c[1], c[2], c[3]])),
            );
        }
        Ok((fuori, conteggio.map(|c| c.leggi(self)).transpose()?))
    }
}
