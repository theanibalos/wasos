//! Lente de cristal sobre una aurora procedural.
//! Demuestra en un solo archivo: pasada `@compute` WGSL + `Storage`, 2 pasadas gráficas
//! (offscreen + lente), `Event::Resize`, teclado, ratón, `storage` persistente y fallback CPU.
#![no_std]

use wasos_sdk::gpu::{
    self, BindEntryKind as Kind, BindGroupEntry as Entry, BufferUsage, CommandBuffer,
};
use wasos_sdk::{App, Canvas, export_app, input, rgba, storage};

// El triángulo cubre la pantalla. UV (0,0) corresponde a la esquina superior izquierda.
const TRIANGLE: [f32; 15] = [
    -1., -1., 0., 0., 1., 3., -1., 0., 2., 1., -1., 3., 0., 0., -1.,
];

macro_rules! shader {
    ($fragment:literal) => {
        concat!(
            r#"
struct Vertex { @builtin(position) pos: vec4f, @location(0) uv: vec2f }
@vertex fn vs_main(@location(0) p: vec3f, @location(1) uv: vec2f) -> Vertex {
    return Vertex(vec4f(p, 1.), uv);
}
@group(0) @binding(0) var<uniform> scene: vec4f;
"#,
            $fragment
        )
    };
}

const SKY: &str = shader!(
    r#"
@fragment fn fs_main(v: Vertex) -> @location(0) vec4f {
    let t = scene.z;
    let x = v.uv.x * 6.;
    let y = v.uv.y + .16*sin(x+t) + .075*cos(2.4*x-t);
    let wave = exp(-12.*abs(y-.5));
    let silk = .5 + .5*cos(84.*y + 3.*sin(x-t));
    let hue = mix(vec3f(.04,.92,.79), vec3f(.74,.12,.98), v.uv.x);
    return vec4f(vec3f(.012,.018,.065) + hue*wave*(.65+.35*silk), 1.);
}
"#
);

const PULSE: &str = r#"
@group(0) @binding(0) var<uniform> scene: vec4f;
@group(0) @binding(1) var<storage, read_write> pulse: array<vec4f>;
@compute @workgroup_size(1) fn cs_main() {
    let wave = 0.5 + 0.5 * sin(scene.z * 2.0);
    pulse[0] = vec4f(0.205 + 0.025 * wave, 0.90 + 0.25 * wave, 0.0, 1.0);
}
"#;

const LENS: &str = shader!(
    r#"
@group(0) @binding(1) var sky: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var<storage, read> pulse: array<vec4f>;
@fragment fn fs_main(v: Vertex) -> @location(0) vec4f {
    let radius = pulse[0].x;
    let delta = v.uv - scene.xy;
    let d = length(delta * vec2f(scene.w,1.));
    let inside = 1.-smoothstep(radius - .003, radius + .003, d);
    let uv = v.uv - delta * inside * (.48 - 7.*d*d);
    let light = textureSample(sky,linear_sampler,clamp(uv,vec2f(0.),vec2f(1.))).rgb;
    let rim = exp(-190.*abs(d - radius)) * (.56 - delta.y*1.9) * pulse[0].y;
    return vec4f(light + vec3f(.62,.85,1.)*(rim+.045*inside),1.);
}
"#
);

// Un único propietario permite deshacer también una inicialización parcial.
#[derive(Default)]
struct Glass {
    vertices: i32,
    uniform: i32,
    pulse: i32,
    target: i32,
    compute_group: i32,
    compute_shader: i32,
    compute_pipeline: i32,
    groups: [i32; 2],
    shaders: [i32; 2],
    pipelines: [i32; 2],
}

impl Drop for Glass {
    fn drop(&mut self) {
        for h in self
            .pipelines
            .into_iter()
            .chain(self.groups)
            .chain(self.shaders)
            .chain([
                self.compute_pipeline,
                self.compute_group,
                self.compute_shader,
                self.target,
                self.pulse,
                self.uniform,
                self.vertices,
            ])
        {
            if h > 0 {
                gpu::destroy(h);
            }
        }
    }
}

impl Glass {
    fn new() -> Option<Self> {
        let mut g = Self::default();
        g.vertices = gpu::create_buffer(
            BufferUsage::Vertex,
            core::mem::size_of_val(&TRIANGLE) as i32,
        );
        if g.vertices <= 0 || gpu::write_f32(g.vertices, 0, &TRIANGLE) != 0 {
            return None;
        }
        g.uniform = gpu::create_buffer(BufferUsage::Uniform, 16);
        if g.uniform <= 0 {
            return None;
        }
        g.pulse = gpu::create_buffer(BufferUsage::Storage, 16);
        if g.pulse <= 0 {
            return None;
        }
        g.target = gpu::create_render_target(640, 360, gpu::TextureFormat::Rgba8Unorm);
        if g.target <= 0 {
            return None;
        }
        let compute_bindings = [
            Entry::new(0, Kind::UniformBuffer, g.uniform),
            Entry::new(1, Kind::StorageBufferReadWrite, g.pulse),
        ];
        g.compute_group = gpu::create_bind_group(&compute_bindings);
        if g.compute_group <= 0 {
            return None;
        }
        g.compute_shader = gpu::create_shader(PULSE);
        if g.compute_shader <= 0 {
            return None;
        }
        g.compute_pipeline =
            gpu::create_compute_pipeline(g.compute_shader, "cs_main", &[g.compute_group]);
        if g.compute_pipeline <= 0 {
            return None;
        }
        let bindings = [
            Entry::new(0, Kind::UniformBuffer, g.uniform),
            Entry::new(1, Kind::Texture2D, g.target),
            Entry::new(2, Kind::SamplerLinear, 0),
            Entry::new(3, Kind::StorageBufferReadOnly, g.pulse),
        ];
        for (i, src) in [SKY, LENS].into_iter().enumerate() {
            // Solo la segunda pasada puede leer la textura de la primera y el buffer de cómputo.
            let count = if i == 0 { 1 } else { 4 };
            g.groups[i] = gpu::create_bind_group(&bindings[..count]);
            if g.groups[i] <= 0 {
                return None;
            }
            g.shaders[i] = gpu::create_shader(src);
            if g.shaders[i] <= 0 {
                return None;
            }
            g.pipelines[i] = gpu::create_bind_group_pipeline(
                g.shaders[i],
                gpu::VertexLayout::Pos3Uv2 as i32,
                0,
                &[g.groups[i]],
            );
            if g.pipelines[i] <= 0 {
                return None;
            }
        }
        Some(g)
    }

    fn draw(&self, scene: &[f32; 4]) -> bool {
        let mut bytes = [0; 224];
        let mut c = CommandBuffer::new(&mut bytes);
        let pass = |c: &mut CommandBuffer<'_>, i: usize| {
            c.set_pipeline(self.pipelines[i])
                && c.set_bind_group(0, self.groups[i])
                && c.set_vertex_buffer(0, self.vertices)
                && c.draw(3, 0, 0..1)
        };
        gpu::write_f32(self.uniform, 0, scene) == 0
            && c.begin_compute_pass()
            && c.set_compute_pipeline(self.compute_pipeline)
            && c.set_bind_group(0, self.compute_group)
            && c.dispatch_workgroups(1, 1, 1)
            && c.end_compute_pass()
            && c.begin_render_pass_offscreen(self.target, 0, 0., 0., 0., 1.)
            && c.set_viewport(0., 0., 640., 360., 0., 1.)
            && pass(&mut c, 0)
            && c.end_render_pass()
            && c.clear(0., 0., 0., 1.)
            && pass(&mut c, 1)
            && gpu::submit(c.as_bytes()) == 0
    }
}

struct Aurora {
    glass: Option<Glass>,
    size: (u32, u32),
    center: [f32; 2],
    time: f32,
    paused: bool,
    pixels: [u32; 320 * 180],
}

impl App for Aurora {
    fn init(&mut self, w: u32, h: u32) {
        self.size = (w, h);
        self.center = [0.5, 0.5];
        let mut saved = [0u8; 1];
        if storage::get("paused", &mut saved) == 1 {
            self.paused = saved[0] != 0;
        }
        self.glass = Glass::new();
    }

    fn frame(&mut self, dt: u32) {
        while let Some(event) = input::poll() {
            match event {
                input::Event::Resize { width, height } => self.size = (width, height),
                input::Event::MouseMove { x, y } => {
                    self.center = [
                        x as f32 / self.size.0.max(1) as f32,
                        y as f32 / self.size.1.max(1) as f32,
                    ]
                }
                input::Event::MouseDown { .. } | input::Event::KeyDown(32) => {
                    self.paused = !self.paused;
                    let _ = storage::set("paused", &[self.paused as u8]);
                }
                _ => {}
            }
        }
        if !self.paused {
            self.time = (self.time + dt.min(100) as f32 * 0.001) % core::f32::consts::TAU;
        }
        let [x, y] = self.center;
        let aspect = self.size.0.max(1) as f32 / self.size.1.max(1) as f32;
        if self
            .glass
            .as_ref()
            .is_some_and(|g| g.draw(&[x, y, self.time, aspect]))
        {
            return;
        }
        self.glass = None;
        // Sin GPU mantenemos el puntero y la pausa, sin reintentar cada frame.
        if let Some(mut c) = Canvas::new(&mut self.pixels, 320, 180) {
            for j in 0..180 {
                for i in 0..320 {
                    let dx = (i as f32 / 320. - x) * aspect;
                    let dy = j as f32 / 180. - y;
                    let d = dx * dx + dy * dy;
                    let shift = if d < 0.046 { 14 } else { 0 };
                    let band =
                        (i + j * 2 + shift + (self.time * 160. / core::f32::consts::TAU) as u32)
                            % 80;
                    let glow = band.min(80 - band) as u8;
                    c.set_pixel(
                        i,
                        j,
                        if (0.044..0.048).contains(&d) {
                            rgba(205, 240, 255, 255)
                        } else {
                            rgba(15 + glow, 22 + glow * 4, 55 + glow * 4, 255)
                        },
                    );
                }
            }
            c.present();
        }
    }
}

export_app!(
    Aurora,
    Aurora {
        glass: None,
        size: (0, 0),
        center: [0., 0.],
        time: 0.,
        paused: false,
        pixels: [0; 320 * 180]
    }
);
