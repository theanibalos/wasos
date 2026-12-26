use super::Host;
use wasos_protocol::{DisplayError, DuplicateProvider, Provider};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayStats {
    pub active: bool,
}

#[allow(dead_code)]
pub(crate) trait DisplayBackend {
    fn active(&self) -> bool;
    fn clear_all(&mut self);
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_display_backend(
        &self,
        backend: Box<dyn DisplayBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.display.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.display.replace(Some((id, backend)));
        Ok(())
    }

    pub fn display_stats(&self) -> Result<DisplayStats, DisplayError> {
        let display = self.display.borrow();
        let (_, backend) = display.as_ref().ok_or(DisplayError::Unavailable)?;
        Ok(DisplayStats {
            active: backend.active(),
        })
    }

    pub fn remove_display(&self) -> bool {
        let Some((id, mut backend)) = self.display.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
