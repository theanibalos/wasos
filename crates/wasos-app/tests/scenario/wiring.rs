use std::rc::{Rc, Weak};
use wasos_kernel::Kernel;
use wasos_protocol::Provider;

struct Probe(Rc<u64>);

impl Provider for Probe {
    fn id(&self) -> u64 {
        *self.0
    }
}

// La referencia débil permite detectar si el núcleo retuvo la instancia.
pub fn attach(kernel: &mut Kernel, id: u64) -> Weak<u64> {
    let probe = Rc::new(id);
    let watch = Rc::downgrade(&probe);
    kernel.register(Probe(probe)).unwrap();
    watch
}
