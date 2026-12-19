use crate::Host;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_display(&self) -> Result<(), DuplicateProvider> {
        self.install_display_backend(
            Box::new(DisplayAdapter { active: true }),
            wasos_display::DisplayProvider,
        )
    }
}

struct DisplayAdapter {
    active: bool,
}

impl crate::DisplayBackend for DisplayAdapter {
    fn active(&self) -> bool {
        self.active
    }

    fn clear_all(&mut self) {
        self.active = false;
    }
}
