//! Motore di Dodgeburn: nessuna dipendenza dall'interfaccia (prova in `tests/forma.rs`).
//! Per ora solo lo scheletro: dispositivo wgpu e un quadro di prova disegnato da uno shader.

use std::fmt;

pub mod bianco;
pub mod colore;
pub mod composizione;
pub mod cronologia;
pub mod exif;
pub mod gpu;
pub mod immagine;
pub mod istogramma;
mod jpeg;
pub mod livelli;
pub mod maschere;
mod metadati;
pub mod raw;
pub mod regolazioni;
pub mod ritaglio;
pub mod sidecar;
pub mod toni;
pub mod vista;

#[derive(Debug)]
pub struct Errore(pub String);

impl fmt::Display for Errore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Errore {}

fn errore(e: impl fmt::Display) -> Errore {
    Errore(e.to_string())
}

/// Immagine RGBA a 8 bit, riga dopo riga, senza margini.
pub struct Quadro {
    pub larghezza: u32,
    pub altezza: u32,
    pub rgba: Vec<u8>,
}

pub struct Motore {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub adattatore: wgpu::AdapterInfo,
    /// La pipeline di `sviluppa`: compilarla costa, si fa una volta.
    sviluppo: std::sync::OnceLock<wgpu::ComputePipeline>,
    /// La pipeline di `compone` (composizione dei livelli).
    composizione: std::sync::OnceLock<wgpu::ComputePipeline>,
    /// La pipeline di `ritaglia`.
    ritaglio: std::sync::OnceLock<wgpu::ComputePipeline>,
    /// La pipeline del conteggio dell'istogramma (`istogramma.rs`).
    istogramma: std::sync::OnceLock<wgpu::ComputePipeline>,
}

const SHADER: &str = "
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let u = p.xy / 256.0;
    return vec4<f32>(u.x, u.y, 1.0 - u.x, 1.0);
}
";

/// Vero se DODGEBURN_SOFTWARE è impostata e non vuota: serve l'adattatore di riserva
/// (lavapipe su Linux, WARP su Windows), per le macchine di GitHub senza GPU.
pub fn software_da_ambiente() -> bool {
    std::env::var_os("DODGEBURN_SOFTWARE").is_some_and(|v| !v.is_empty())
}

impl Motore {
    /// `software`: chiede l'adattatore di riserva; su macOS non esiste e la richiesta fallisce.
    pub fn nuovo(software: bool) -> Result<Self, Errore> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: software,
            ..Default::default()
        }))
        .map_err(errore)?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(errore)?;
        Ok(Self {
            adattatore: adapter.get_info(),
            device,
            queue,
            sviluppo: Default::default(),
            composizione: Default::default(),
            ritaglio: Default::default(),
            istogramma: Default::default(),
        })
    }

    /// Disegna con uno shader un quadro 256×256 (sfumatura) e lo rilegge dalla GPU.
    pub fn quadro_di_prova(&self) -> Result<Quadro, Errore> {
        const L: u32 = 256;
        let formato = wgpu::TextureFormat::Rgba8Unorm;
        let modulo = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(SHADER.into()),
            });
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: None,
                vertex: wgpu::VertexState {
                    module: &modulo,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &modulo,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(formato.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: L,
                height: L,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: formato,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(L * L * 4), // 256 px × 4 byte = 1024: già multiplo dei 256 che wgpu chiede per riga
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let vista = texture.create_view(&Default::default());
            let mut passo = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &vista,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            passo.set_pipeline(&pipeline);
            passo.draw(0..3, 0..1);
        }
        enc.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(L * 4),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: L,
                height: L,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([enc.finish()]);

        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(errore)?;
        rx.recv().map_err(errore)?.map_err(errore)?;
        let rgba = buffer.get_mapped_range(..).map_err(errore)?.to_vec();
        Ok(Quadro {
            larghezza: L,
            altezza: L,
            rgba,
        })
    }
}
