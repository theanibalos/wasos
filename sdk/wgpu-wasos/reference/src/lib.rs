//! Control de laboratorio para medir la traducción del mismo dibujo y shader.
#![no_std]
use wasos_sdk::{App, gpu};
include!("../../triangle/geometry.rs");
struct Reference(i32, i32);
wasos_sdk::export_app!(Reference, Reference(0, 0));
impl App for Reference {
    fn init(&mut self, _: u32, _: u32) {
        let shader = gpu::create_shader(SOURCE);
        self.0 = gpu::create_bind_group_pipeline(shader, 1, 0, &[]);
        gpu::destroy(shader);
        self.1 = gpu::create_buffer(gpu::BufferUsage::Vertex, 72);
        assert_eq!(gpu::write_f32(self.1, 0, &POINTS), 0);
    }
    fn frame(&mut self, _: u32) {
        let mut bytes = [0u8; 52];
        let mut b = gpu::CommandBuffer::new(&mut bytes);
        assert!(
            b.clear(0., 0., 0., 1.) && b.set_pipeline(self.0) && b.set_vertex_buffer(0, self.1)
        );
        if wasos_sdk::input::poll().is_some() {
            assert!(b.draw(3, 0, 0..1) && b.draw(3, 0, 1..2));
        } else {
            assert!(b.draw(3, 0, 0..2));
        }
        assert_eq!(gpu::submit(b.as_bytes()), 0);
    }
}
