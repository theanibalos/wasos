#![no_std]
extern crate alloc;
use wasos_sdk::{App, surface_present, threads};
wasos_sdk::use_default_allocator!();

struct Demo {
    width: u32,
    height: u32,
    pixels: alloc::vec::Vec<u32>,
}
wasos_sdk::export_app!(
    Demo,
    Demo {
        width: 0,
        height: 0,
        pixels: alloc::vec::Vec::new()
    }
);

fn calculate(x: u32) -> u32 {
    let data = alloc::vec![x; 1024];
    core::hint::black_box(data)
        .into_iter()
        .fold(0, u32::wrapping_add)
}
fn worker(x: u32) -> u32 {
    #[cfg(feature = "probe")]
    {
        assert_eq!(
            threads::parallel(calculate, 1, || ()),
            Err(threads::Error::Busy)
        );
        if x == 33 {
            core::arch::wasm32::unreachable()
        }
    }
    calculate(x)
}
impl App for Demo {
    fn init(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.pixels.resize((width * height) as usize, 0);
    }
    fn frame(&mut self, dt: u32) {
        let result = threads::parallel(worker, dt, || calculate(dt.wrapping_add(1)));
        #[cfg(feature = "probe")]
        if dt == 33 {
            assert_eq!(result, Err(threads::Error::Join(-2)));
            assert_eq!(
                threads::parallel(worker, 1, || ()),
                Err(threads::Error::Busy)
            );
            self.pixels.fill(0xff00ff00);
            surface_present(&self.pixels, self.width, self.height);
            return;
        }
        let Ok((a, b)) = result else { return };
        let mid = self.pixels.len() / 2;
        let (left, right) = self.pixels.split_at_mut(mid);
        left.fill(a | 0xff000000);
        right.fill(b | 0xff000000);
        surface_present(&self.pixels, self.width, self.height);
    }
}
