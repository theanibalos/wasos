//! Montaje atómico de manifiestos con dependencias mínimas, sin `&Host` global.

use crate::host::blocks::ManifestResourceReader;
use wasos_protocol::{
    BlockError, ManifestResource, NavGeneration, ResourceId, ResourceManifest, SessionId,
    VerifiedOrigin,
};

/// Dependencias mínimas para validar navegación, registrar y revertir recursos de un manifiesto.
pub trait ManifestMountDeps {
    fn verify_nav_binding(
        &self,
        session: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
    ) -> Result<(), BlockError>;

    fn register_resource(
        &self,
        session: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        resource: &ManifestResource,
        index_bytes: &[u8],
        reader: &mut dyn ManifestResourceReader,
    ) -> Result<ResourceId, BlockError>;

    fn revoke_resource(&self, session: SessionId, id: ResourceId);
}

/// Monta de forma atómica cada recurso declarado en `manifest`.
/// Verifica el vínculo de navegación antes y después de leer cada índice; si cualquier
/// paso falla, revoca todos los recursos montados previamente en esta misma llamada.
pub fn mount_manifest_op(
    session: SessionId,
    manifest: &ResourceManifest,
    reader: &mut dyn ManifestResourceReader,
    deps: &dyn ManifestMountDeps,
) -> Result<Vec<ResourceId>, BlockError> {
    let mut mounted = Vec::with_capacity(manifest.resources().len());
    for res in manifest.resources() {
        let result = (|| {
            deps.verify_nav_binding(session, manifest.origin(), manifest.generation())?;
            let index_bytes = reader.read_index(res.index_url.path_and_query())?;
            deps.verify_nav_binding(session, manifest.origin(), manifest.generation())?;
            deps.register_resource(
                session,
                manifest.origin(),
                manifest.generation(),
                res,
                &index_bytes,
                reader,
            )
        })();
        match result {
            Ok(id) => mounted.push(id),
            Err(err) => {
                for id in mounted {
                    deps.revoke_resource(session, id);
                }
                return Err(err);
            }
        }
    }
    Ok(mounted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::blocks::BoundBlockReader;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::Arc;

    struct FakeMountDeps {
        nav_ok: Rc<Cell<bool>>,
        fail_on_register: Option<usize>,
        registered: RefCell<usize>,
        revoked: RefCell<Vec<ResourceId>>,
    }

    impl ManifestMountDeps for FakeMountDeps {
        fn verify_nav_binding(
            &self,
            _session: SessionId,
            _origin: &VerifiedOrigin,
            _generation: NavGeneration,
        ) -> Result<(), BlockError> {
            if self.nav_ok.get() {
                Ok(())
            } else {
                Err(BlockError::StaleGeneration)
            }
        }

        fn register_resource(
            &self,
            _session: SessionId,
            _origin: &VerifiedOrigin,
            _generation: NavGeneration,
            _resource: &ManifestResource,
            _index_bytes: &[u8],
            _reader: &mut dyn ManifestResourceReader,
        ) -> Result<ResourceId, BlockError> {
            let idx = *self.registered.borrow();
            if self.fail_on_register == Some(idx) {
                return Err(BlockError::HashMismatch);
            }
            *self.registered.borrow_mut() += 1;
            Ok(ResourceId((idx + 1) as u64))
        }

        fn revoke_resource(&self, _session: SessionId, id: ResourceId) {
            self.revoked.borrow_mut().push(id);
        }
    }

    struct FakeReader {
        revoke_nav_on_call: Option<usize>,
        calls: usize,
        nav_ok: Option<Rc<Cell<bool>>>,
    }

    impl ManifestResourceReader for FakeReader {
        fn read_index(&mut self, _index_path: &str) -> Result<Vec<u8>, BlockError> {
            let idx = self.calls;
            self.calls += 1;
            if self.revoke_nav_on_call == Some(idx)
                && let Some(flag) = &self.nav_ok
            {
                flag.set(false);
            }
            Ok(vec![1, 2, 3])
        }

        fn open_bound_reader(
            &mut self,
            _resource_path: &str,
            _pack_size: u64,
        ) -> Result<BoundBlockReader, BlockError> {
            Ok(Arc::new(|_range, _cancel| Ok(Vec::new())))
        }
    }

    fn two_resource_manifest() -> ResourceManifest {
        let origin = VerifiedOrigin::https("example.invalid", None).unwrap();
        let root_a = "11".repeat(32);
        let root_b = "22".repeat(32);
        let raw = format!(
            "WASMAN01\t2\tDemo\na\t/a.pak\t{root_a}\t10\t/a.idx\nb\t/b.pak\t{root_b}\t20\t/b.idx\n"
        );
        ResourceManifest::parse(raw.as_bytes(), origin, NavGeneration(3)).unwrap()
    }

    #[test]
    fn manifest_op_rolls_back_on_error() {
        let manifest = two_resource_manifest();
        let deps = FakeMountDeps {
            nav_ok: Rc::new(Cell::new(true)),
            fail_on_register: Some(1),
            registered: RefCell::new(0),
            revoked: RefCell::new(Vec::new()),
        };
        let mut reader = FakeReader {
            revoke_nav_on_call: None,
            calls: 0,
            nav_ok: None,
        };
        let err = mount_manifest_op(SessionId(9), &manifest, &mut reader, &deps).unwrap_err();
        assert_eq!(err, BlockError::HashMismatch);
        assert_eq!(*deps.revoked.borrow(), vec![ResourceId(1)]);
    }

    #[test]
    fn manifest_op_rejects_stale_nav_after_read_index() {
        let manifest = two_resource_manifest();
        let nav_ok = Rc::new(Cell::new(true));
        let deps = FakeMountDeps {
            nav_ok: Rc::clone(&nav_ok),
            fail_on_register: None,
            registered: RefCell::new(0),
            revoked: RefCell::new(Vec::new()),
        };
        let mut reader = FakeReader {
            revoke_nav_on_call: Some(1),
            calls: 0,
            nav_ok: Some(nav_ok),
        };
        let err = mount_manifest_op(SessionId(9), &manifest, &mut reader, &deps).unwrap_err();
        assert_eq!(err, BlockError::StaleGeneration);
        assert_eq!(*deps.revoked.borrow(), vec![ResourceId(1)]);
    }
}
