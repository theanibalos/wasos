use crate::Host;
use std::cell::Cell;
use std::rc::Rc;
use wasos_protocol::{DuplicateProvider, Provider};

impl Host {
    pub fn install_display(&self) -> Result<(), DuplicateProvider> {
        let active = Rc::new(Cell::new(true));
        let provider = DisplayProviderHandle {
            id: wasos_display::DisplayProvider.id(),
            active: active.clone(),
        };
        self.install_display_backend(Box::new(DisplayAdapter { active }), provider)
    }
}

struct DisplayProviderHandle {
    id: u64,
    active: Rc<Cell<bool>>,
}

impl Provider for DisplayProviderHandle {
    fn id(&self) -> u64 {
        self.id
    }

    fn stop(&mut self) {
        self.active.set(false);
    }
}

struct DisplayAdapter {
    active: Rc<Cell<bool>>,
}

impl crate::DisplayBackend for DisplayAdapter {
    fn active(&self) -> bool {
        self.active.get()
    }

    fn clear_all(&mut self) {
        self.active.set(false);
    }
}
