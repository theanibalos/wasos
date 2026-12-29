use wasos_sdk::App;
use wgpu_wasos::{Error, Gateway, RENDER, wgpu::*};
struct Probe;
wasos_sdk::export_app!(Probe, Probe, std);
impl App for Probe {
    fn init(&mut self, _: u32, _: u32) {}
    fn frame(&mut self, _: u32) {
        let g = Gateway::open(RENDER, 0, 4).unwrap();
        let _invalid = g.device.create_buffer(&BufferDescriptor {
            label: None,
            size: 4,
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        assert_eq!(g.status(), Err(Error::Unsupported));
    }
}
