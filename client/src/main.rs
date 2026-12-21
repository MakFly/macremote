//! macremote client — native Windows viewer for the Mac agent.
//! Usage: macremote-client [--snapshot image.png] [ssh-host | --direct host[:port]]
//! Default: SSH tunnel to the `mac-mini` host of ~/.ssh/config.

// Release builds are GUI apps: no console window when launched from a shortcut.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod keymap;
mod net;
mod tunnel;

use std::sync::atomic::Ordering::Relaxed;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use net::{Shared, UserEvent};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::Fullscreen;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Icon, Window, WindowId};

const DEFAULT_SSH_HOST: &str = "mac-mini";
const AGENT_PORT: u16 = 7878;

const SHADER: &str = r#"
struct Params { scale: vec2<f32>, _pad: vec2<f32> };
@group(0) @binding(0) var tex_y: texture_2d<f32>;
@group(0) @binding(1) var tex_u: texture_2d<f32>;
@group(0) @binding(2) var tex_v: texture_2d<f32>;
@group(0) @binding(3) var smp: sampler;
@group(0) @binding(4) var<uniform> params: Params;

struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex fn vs(@builtin(vertex_index) i: u32) -> VsOut {
    var quad = array<vec2<f32>, 6>(
        vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0),
        vec2(-1.0, 1.0), vec2(1.0, -1.0), vec2(1.0, 1.0));
    let p = quad[i];
    var o: VsOut;
    o.pos = vec4(p * params.scale, 0.0, 1.0);
    o.uv = vec2((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);
    return o;
}

// BT.709, limited range (what ScreenCaptureKit + VideoToolbox produce).
@fragment fn fs(in: VsOut) -> @location(0) vec4<f32> {
    let y  = (textureSample(tex_y, smp, in.uv).r - 16.0 / 255.0) * (255.0 / 219.0);
    let cb = (textureSample(tex_u, smp, in.uv).r - 128.0 / 255.0) * (255.0 / 224.0);
    let cr = (textureSample(tex_v, smp, in.uv).r - 128.0 / 255.0) * (255.0 / 224.0);
    let rgb = vec3(y + 1.5748 * cr, y - 0.1873 * cb - 0.4681 * cr, y + 1.8556 * cb);
    return vec4(clamp(rgb, vec3(0.0), vec3(1.0)), 1.0);
}
"#;

struct Planes {
    y: wgpu::Texture,
    u: wgpu::Texture,
    v: wgpu::Texture,
    bind: wgpu::BindGroup,
    width: u32,
    height: u32,
}

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    planes: Option<Planes>,
}

impl Gfx {
    async fn new(window: Arc<Window>) -> Gfx {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = instance.create_surface(window.clone()).expect("create surface");
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .expect("no GPU adapter");
        eprintln!("GPU: {:?}", adapter.get_info().name);
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await
            .expect("request device");

        let size = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .expect("surface not supported");
        // Shader output is already gamma-encoded: use a non-sRGB target.
        config.format = caps.formats.iter().copied().find(|f| f.remove_srgb_suffix() == *f).unwrap_or(config.format);
        config.view_formats = vec![];
        // Lowest latency first: Mailbox (no tearing, no blocking), then Immediate, then Fifo.
        config.present_mode = [wgpu::PresentMode::Mailbox, wgpu::PresentMode::Immediate]
            .into_iter()
            .find(|m| caps.present_modes.contains(m))
            .unwrap_or(wgpu::PresentMode::Fifo);
        config.desired_maximum_frame_latency = 1;
        surface.configure(&device, &config);
        eprintln!("surface: {:?}, {:?}", config.format, config.present_mode);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("yuv"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("yuv"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("yuv"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("yuv"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("params"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Gfx { window, surface, device, queue, config, pipeline, layout, sampler, params, planes: None }
    }

    fn resize(&mut self, w: u32, h: u32) {
        if w > 0 && h > 0 {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.device, &self.config);
            self.update_params();
        }
    }

    /// Letterbox: fraction of the window (x, y) covered by the video, keeping the Mac's aspect ratio.
    fn letterbox(&self) -> Option<(f32, f32)> {
        let p = self.planes.as_ref()?;
        let win = self.config.width as f32 / self.config.height as f32;
        let vid = p.width as f32 / p.height as f32;
        Some(if win > vid { (vid / win, 1.0) } else { (1.0, win / vid) })
    }

    fn update_params(&self) {
        let Some((sx, sy)) = self.letterbox() else { return };
        self.queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&[sx, sy, 0.0f32, 0.0]));
    }

    /// Window pixel position -> normalized position on the Mac's screen (0..1).
    fn to_video(&self, x: f64, y: f64) -> Option<(f32, f32)> {
        let (sx, sy) = self.letterbox()?;
        let (ww, wh) = (self.config.width as f32, self.config.height as f32);
        let (vw, vh) = (ww * sx, wh * sy);
        let (ox, oy) = ((ww - vw) / 2.0, (wh - vh) / 2.0);
        Some((((x as f32 - ox) / vw).clamp(0.0, 1.0), ((y as f32 - oy) / vh).clamp(0.0, 1.0)))
    }

    fn ensure_planes(&mut self, width: u32, height: u32) {
        if self.planes.as_ref().is_some_and(|p| p.width == width && p.height == height) {
            return;
        }
        let make = |w, h, label| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
        let (y, u, v) = (make(width, height, "y"), make(cw, ch, "u"), make(cw, ch, "v"));
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let (vy, vu, vv) = (view(&y), view(&u), view(&v));
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("yuv"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&vy) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&vu) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&vv) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 4, resource: self.params.as_entire_binding() },
            ],
        });
        self.planes = Some(Planes { y, u, v, bind, width, height });
        self.update_params();
    }

    fn upload(&mut self, shared: &Shared) {
        let mut slot = shared.slot.lock().unwrap();
        if !slot.fresh {
            return;
        }
        slot.fresh = false;
        let f = &slot.frame;
        self.ensure_planes(f.width, f.height);
        let p = self.planes.as_ref().unwrap();
        let (cw, ch) = (f.width.div_ceil(2), f.height.div_ceil(2));
        for (tex, data, w, h) in [(&p.y, &f.y, f.width, f.height), (&p.u, &f.u, cw, ch), (&p.v, &f.v, cw, ch)] {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w), rows_per_image: Some(h) },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
        }
    }

    fn render(&mut self) {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) => t,
            wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
                drop(t);
                self.surface.configure(&self.device, &self.config);
                return self.window.request_redraw();
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return self.window.request_redraw();
            }
            _ => return,
        };
        let view = frame.texture.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let Some(p) = &self.planes {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &p.bind, &[]);
                pass.draw(0..6, 0..1);
            }
        }
        self.queue.submit([enc.finish()]);
        self.window.pre_present_notify();
        self.queue.present(frame);
    }
}

struct App {
    shared: Arc<Shared>,
    gfx: Option<Gfx>,
    status: String,
    next_title: Instant,
    last_stats: (u64, u64, u64),
    mods: ModifiersState,
    held_keys: HashSet<u16>,
    held_buttons: HashSet<u8>,
}

/// Releases on the Mac everything we pressed (focus lost: we won't see the key-ups).
fn release_all(shared: &Shared, keys: &mut HashSet<u16>, buttons: &mut HashSet<u8>) {
    for k in keys.drain() {
        shared.send(net::KEY, &[k.to_le_bytes().as_slice(), &[0]].concat());
    }
    for b in buttons.drain() {
        shared.send(net::MOUSE_BUTTON, &[b, 0]);
    }
}

impl App {
    fn update_title(&mut self) {
        let s = &self.shared.stats;
        let (f, b, d) = (s.frames.load(Relaxed), s.bytes.load(Relaxed), s.decode_us.load(Relaxed));
        let (df, db, dd) = (f - self.last_stats.0, b - self.last_stats.1, d - self.last_stats.2);
        self.last_stats = (f, b, d);
        let rtt = s.rtt_us.load(Relaxed) as f64 / 1000.0;
        let decode = if df > 0 { dd as f64 / df as f64 / 1000.0 } else { 0.0 };
        let title = format!(
            "Mac mini — {} · {df} img/s · {:.1} Mb/s · décodage {decode:.1} ms · RTT {rtt:.1} ms",
            self.status,
            db as f64 * 8.0 / 1e6
        );
        eprintln!("{title}");
        if let Some(g) = &self.gfx {
            g.window.set_title(&title);
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Mac mini")
            .with_window_icon(window_icon())
            .with_inner_size(LogicalSize::new(1600.0, 900.0));
        let window = Arc::new(el.create_window(attrs).expect("create window"));
        self.gfx = Some(pollster::block_on(Gfx::new(window)));
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, ev: UserEvent) {
        match ev {
            UserEvent::NewFrame => {
                if let Some(g) = &self.gfx {
                    g.window.request_redraw();
                }
            }
            UserEvent::Status(s) => {
                self.status = s;
                self.update_title();
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(g) = &mut self.gfx else { return };
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) => {
                g.resize(s.width, s.height);
                g.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                g.upload(&self.shared);
                g.render();
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some((x, y)) = g.to_video(position.x, position.y) {
                    self.shared.send(net::MOUSE_MOVE, &[x.to_le_bytes(), y.to_le_bytes()].concat());
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let b = match button {
                    MouseButton::Left => 0u8,
                    MouseButton::Right => 1,
                    MouseButton::Middle => 2,
                    _ => return,
                };
                let down = state == ElementState::Pressed;
                if down { self.held_buttons.insert(b); } else { self.held_buttons.remove(&b); }
                self.shared.send(net::MOUSE_BUTTON, &[b, down as u8]);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x * 40.0, y * 40.0),
                    MouseScrollDelta::PixelDelta(p) => (p.x as f32, p.y as f32),
                };
                self.shared.send(net::SCROLL, &[dx.to_le_bytes(), dy.to_le_bytes()].concat());
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else { return };
                let pressed = event.state == ElementState::Pressed;
                // Local shortcut, not sent to the Mac: Ctrl+Alt+Enter toggles full screen.
                if code == KeyCode::Enter && self.mods.control_key() && self.mods.alt_key() {
                    if pressed && !event.repeat {
                        let fs = g.window.fullscreen().is_none().then_some(Fullscreen::Borderless(None));
                        g.window.set_fullscreen(fs);
                    }
                    return;
                }
                let Some(k) = keymap::mac_keycode(code) else { return };
                let state = match (pressed, event.repeat) {
                    (false, _) => 0u8,
                    (true, false) => 1,
                    (true, true) => 2,
                };
                if pressed { self.held_keys.insert(k); } else if !self.held_keys.remove(&k) { return; }
                self.shared.send(net::KEY, &[k.to_le_bytes().as_slice(), &[state]].concat());
            }
            WindowEvent::Focused(false) => {
                release_all(&self.shared, &mut self.held_keys, &mut self.held_buttons);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if Instant::now() >= self.next_title {
            self.update_title();
            self.next_title = Instant::now() + Duration::from_secs(1);
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next_title));
    }
}

/// Title-bar / taskbar icon, decoded from the PNG embedded at compile time.
fn window_icon() -> Option<Icon> {
    let png = include_bytes!("../../assets/icons/png/icon-64.png");
    let decoder = png::Decoder::new(std::io::Cursor::new(&png[..]));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    Icon::from_rgba(buf, info.width, info.height).ok()
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let snapshot = match args.first().map(String::as_str) {
        Some("--snapshot") if args.len() >= 2 => {
            let path = args[1].clone();
            args.drain(..2);
            Some(path)
        }
        _ => None,
    };
    let target = match args.first().map(String::as_str) {
        Some("--direct") => {
            let Some(mut addr) = args.get(1).cloned() else {
                eprintln!("usage: macremote-client --direct host[:port]");
                std::process::exit(2);
            };
            if !addr.contains(':') {
                addr.push_str(&format!(":{AGENT_PORT}"));
            }
            net::Target::Direct(addr)
        }
        Some(host) => net::Target::Ssh { host: host.to_string(), port: AGENT_PORT },
        None => net::Target::Ssh { host: DEFAULT_SSH_HOST.into(), port: AGENT_PORT },
    };
    if let Some(path) = snapshot {
        if let Err(e) = net::snapshot(&target, &path) {
            eprintln!("snapshot failed: {e}");
            std::process::exit(1);
        }
        return;
    }
    let event_loop = EventLoop::<UserEvent>::with_user_event().build().expect("event loop");
    let shared = Arc::new(Shared::default());
    net::spawn(target, shared.clone(), event_loop.create_proxy());
    let mut app = App {
        shared,
        gfx: None,
        status: "démarrage".into(),
        next_title: Instant::now(),
        last_stats: (0, 0, 0),
        mods: ModifiersState::empty(),
        held_keys: HashSet::new(),
        held_buttons: HashSet::new(),
    };
    event_loop.run_app(&mut app).expect("event loop");
}
