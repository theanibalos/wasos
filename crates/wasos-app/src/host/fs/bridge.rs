use super::FsBackend;
use super::picker::{AsyncPickStatus, FsPickerState, PendingPickEntry};
use std::cell::RefCell;
use std::collections::VecDeque;
use wasos_protocol::{
    AbiInstanceId, BlockError, DirEntry, DirHandle, DirPickPoll, FileError, FileHandle,
    FilePickKind, FilePickPoll, FileRights, FsBridge, NavGeneration, SessionId, VerifiedOrigin,
};

pub(in crate::host) struct HostFsBridge<'a> {
    pub(in crate::host) binding: Result<(VerifiedOrigin, NavGeneration), BlockError>,
    pub(in crate::host) instance: Option<AbiInstanceId>,
    pub(in crate::host) fs: &'a mut dyn FsBackend,
    pub(in crate::host) picker: &'a RefCell<FsPickerState>,
    pub(in crate::host) activation: &'a RefCell<super::super::TurnActivation>,
}

impl HostFsBridge<'_> {
    fn check_binding_for_grant(
        &self,
        session: SessionId,
        handle: FileHandle,
    ) -> Result<(), FileError> {
        let picker = self.picker.borrow();
        let Some(entries) = picker.guest_grants.get(&session.0) else {
            return Err(FileError::Revoked);
        };
        let Some(&(stored_gen, _)) = entries.iter().find(|(_, h)| *h == handle) else {
            return Err(FileError::Revoked);
        };
        if let Some(expected_gen) = stored_gen {
            let Ok((_, cur_gen)) = self.binding.as_ref() else {
                return Err(FileError::Revoked);
            };
            if *cur_gen != expected_gen {
                return Err(FileError::Revoked);
            }
        }
        Ok(())
    }

    fn check_binding_for_dir_grant(
        &self,
        session: SessionId,
        handle: DirHandle,
    ) -> Result<Option<NavGeneration>, FileError> {
        let picker = self.picker.borrow();
        let Some(entries) = picker.guest_dir_grants.get(&session.0) else {
            return Err(FileError::Revoked);
        };
        let Some(&(stored_gen, _)) = entries.iter().find(|(_, h)| *h == handle) else {
            return Err(FileError::Revoked);
        };
        if let Some(expected_gen) = stored_gen {
            let Ok((_, cur_gen)) = self.binding.as_ref() else {
                return Err(FileError::Revoked);
            };
            if *cur_gen != expected_gen {
                return Err(FileError::Revoked);
            }
        }
        Ok(stored_gen)
    }
}

impl FsBridge for HostFsBridge<'_> {
    fn pick_file(
        &mut self,
        session: SessionId,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        if !self.activation.borrow_mut().consume(session) {
            return Err(FileError::PermissionDenied);
        }
        let nav_gen = match self.binding.as_ref() {
            Ok((_, current_gen)) => Some(*current_gen),
            Err(BlockError::Unavailable) => None,
            Err(_) => return Err(FileError::Revoked),
        };
        let choice = self
            .picker
            .borrow_mut()
            .pending_choices
            .get_mut(&session.0)
            .and_then(VecDeque::pop_front)
            .ok_or(FileError::NotFound)?;
        if choice.rights != rights {
            return Err(FileError::PermissionDenied);
        }
        let handle = self.fs.grant_chosen_verified(
            session,
            &choice.root,
            &choice.rel_path,
            choice.rights,
            choice.expected_identity,
        )?;
        self.picker
            .borrow_mut()
            .guest_grants
            .entry(session.0)
            .or_default()
            .push((nav_gen, handle));
        Ok(handle)
    }

    fn start_pick_file(
        &mut self,
        session: SessionId,
        rights: FileRights,
    ) -> Result<FilePickPoll, FileError> {
        if !self.activation.borrow_mut().consume(session) {
            return Err(FileError::PermissionDenied);
        }
        let nav_gen = match self.binding.as_ref() {
            Ok((_, current_gen)) => Some(*current_gen),
            Err(BlockError::Unavailable) => None,
            Err(_) => return Err(FileError::Revoked),
        };
        let queued = self
            .picker
            .borrow_mut()
            .pending_choices
            .get_mut(&session.0)
            .and_then(VecDeque::pop_front);
        if let Some(choice) = queued {
            if choice.rights != rights {
                return Err(FileError::PermissionDenied);
            }
            let handle =
                self.fs
                    .grant_chosen(session, &choice.root, &choice.rel_path, choice.rights)?;
            self.picker
                .borrow_mut()
                .guest_grants
                .entry(session.0)
                .or_default()
                .push((nav_gen, handle));
            return Ok(FilePickPoll::Ready(handle));
        }

        let mut picker = self.picker.borrow_mut();
        if !picker.async_enabled.contains(&session.0) {
            return Err(FileError::NotFound);
        }
        let instance = self.instance.ok_or(FileError::Unavailable)?;
        let key = (session.0, instance.0);
        if let Some(existing) = picker.pending_picks.get(&key)
            && !matches!(existing.status, AsyncPickStatus::Stale)
        {
            return Err(FileError::Pending);
        }
        let request_id = picker.alloc_request_id()?;
        picker.pending_picks.insert(
            key,
            PendingPickEntry {
                request_id,
                session,
                instance,
                nav_gen,
                rights,
                kind: FilePickKind::File,
                status: AsyncPickStatus::Waiting,
            },
        );
        Ok(FilePickPoll::Pending)
    }

    fn poll_pick_file(&mut self, session: SessionId) -> Result<FilePickPoll, FileError> {
        let instance = self.instance.ok_or(FileError::NotFound)?;
        let key = (session.0, instance.0);
        let action = {
            let mut picker = self.picker.borrow_mut();
            let Some(entry) = picker.pending_picks.get(&key) else {
                return Err(FileError::NotFound);
            };
            match &entry.status {
                AsyncPickStatus::Waiting if entry.kind == FilePickKind::File => {
                    if let Some(expected_gen) = entry.nav_gen {
                        let Ok((_, cur_gen)) = self.binding.as_ref() else {
                            picker.pending_picks.remove(&key);
                            return Err(FileError::Revoked);
                        };
                        if *cur_gen != expected_gen {
                            picker.pending_picks.remove(&key);
                            return Err(FileError::Revoked);
                        }
                    }
                    return Ok(FilePickPoll::Pending);
                }
                AsyncPickStatus::Stale => {
                    picker.pending_picks.remove(&key);
                    return Err(FileError::Revoked);
                }
                AsyncPickStatus::Chosen(_) => {
                    let entry = picker.pending_picks.remove(&key).expect("entrada presente");
                    if let Some(expected_gen) = entry.nav_gen {
                        let Ok((_, cur_gen)) = self.binding.as_ref() else {
                            return Err(FileError::Revoked);
                        };
                        if *cur_gen != expected_gen {
                            return Err(FileError::Revoked);
                        }
                    }
                    let AsyncPickStatus::Chosen(choice) = entry.status else {
                        unreachable!();
                    };
                    (entry.nav_gen, entry.rights, choice)
                }
                AsyncPickStatus::Waiting | AsyncPickStatus::ChosenDir(_) => {
                    return Err(FileError::NotFound);
                }
            }
        };
        let (nav_gen, expected_rights, choice) = action;
        if choice.rights != expected_rights {
            return Err(FileError::PermissionDenied);
        }
        let handle = self.fs.grant_chosen_verified(
            session,
            &choice.root,
            &choice.rel_path,
            choice.rights,
            choice.expected_identity,
        )?;
        self.picker
            .borrow_mut()
            .guest_grants
            .entry(session.0)
            .or_default()
            .push((nav_gen, handle));
        Ok(FilePickPoll::Ready(handle))
    }

    fn cancel_pick_file(&mut self, session: SessionId) -> Result<bool, FileError> {
        let Some(instance) = self.instance else {
            return Ok(false);
        };
        let mut picker = self.picker.borrow_mut();
        let key = (session.0, instance.0);
        if picker
            .pending_picks
            .get(&key)
            .is_some_and(|e| e.kind == FilePickKind::File)
        {
            Ok(picker.pending_picks.remove(&key).is_some())
        } else {
            Ok(false)
        }
    }

    fn start_pick_dir(
        &mut self,
        session: SessionId,
        rights: FileRights,
    ) -> Result<DirPickPoll, FileError> {
        if rights == FileRights::Export {
            return Err(FileError::PermissionDenied);
        }
        if !self.activation.borrow_mut().consume(session) {
            return Err(FileError::PermissionDenied);
        }
        let nav_gen = match self.binding.as_ref() {
            Ok((_, current_gen)) => Some(*current_gen),
            Err(BlockError::Unavailable) => None,
            Err(_) => return Err(FileError::Revoked),
        };
        let queued = self
            .picker
            .borrow_mut()
            .pending_dir_choices
            .get_mut(&session.0)
            .and_then(VecDeque::pop_front);
        if let Some(choice) = queued {
            if choice.rights != rights {
                return Err(FileError::PermissionDenied);
            }
            let handle = self.fs.grant_dir_verified(
                session,
                &choice.root,
                choice.rights,
                choice.expected_identity,
            )?;
            self.picker
                .borrow_mut()
                .guest_dir_grants
                .entry(session.0)
                .or_default()
                .push((nav_gen, handle));
            return Ok(DirPickPoll::Ready(handle));
        }

        let mut picker = self.picker.borrow_mut();
        if !picker.async_enabled.contains(&session.0) {
            return Err(FileError::NotFound);
        }
        let instance = self.instance.ok_or(FileError::Unavailable)?;
        let key = (session.0, instance.0);
        if let Some(existing) = picker.pending_picks.get(&key)
            && !matches!(existing.status, AsyncPickStatus::Stale)
        {
            return Err(FileError::Pending);
        }
        let request_id = picker.alloc_request_id()?;
        picker.pending_picks.insert(
            key,
            PendingPickEntry {
                request_id,
                session,
                instance,
                nav_gen,
                rights,
                kind: FilePickKind::Dir,
                status: AsyncPickStatus::Waiting,
            },
        );
        Ok(DirPickPoll::Pending)
    }

    fn poll_pick_dir(&mut self, session: SessionId) -> Result<DirPickPoll, FileError> {
        let instance = self.instance.ok_or(FileError::NotFound)?;
        let key = (session.0, instance.0);
        let action = {
            let mut picker = self.picker.borrow_mut();
            let Some(entry) = picker.pending_picks.get(&key) else {
                return Err(FileError::NotFound);
            };
            match &entry.status {
                AsyncPickStatus::Waiting if entry.kind == FilePickKind::Dir => {
                    if let Some(expected_gen) = entry.nav_gen {
                        let Ok((_, cur_gen)) = self.binding.as_ref() else {
                            picker.pending_picks.remove(&key);
                            return Err(FileError::Revoked);
                        };
                        if *cur_gen != expected_gen {
                            picker.pending_picks.remove(&key);
                            return Err(FileError::Revoked);
                        }
                    }
                    return Ok(DirPickPoll::Pending);
                }
                AsyncPickStatus::Stale => {
                    picker.pending_picks.remove(&key);
                    return Err(FileError::Revoked);
                }
                AsyncPickStatus::ChosenDir(_) => {
                    let entry = picker.pending_picks.remove(&key).expect("entrada presente");
                    if let Some(expected_gen) = entry.nav_gen {
                        let Ok((_, cur_gen)) = self.binding.as_ref() else {
                            return Err(FileError::Revoked);
                        };
                        if *cur_gen != expected_gen {
                            return Err(FileError::Revoked);
                        }
                    }
                    let AsyncPickStatus::ChosenDir(choice) = entry.status else {
                        unreachable!();
                    };
                    (entry.nav_gen, entry.rights, choice)
                }
                AsyncPickStatus::Waiting | AsyncPickStatus::Chosen(_) => {
                    return Err(FileError::NotFound);
                }
            }
        };
        let (nav_gen, expected_rights, choice) = action;
        if choice.rights != expected_rights {
            return Err(FileError::PermissionDenied);
        }
        let handle = self.fs.grant_dir_verified(
            session,
            &choice.root,
            choice.rights,
            choice.expected_identity,
        )?;
        self.picker
            .borrow_mut()
            .guest_dir_grants
            .entry(session.0)
            .or_default()
            .push((nav_gen, handle));
        Ok(DirPickPoll::Ready(handle))
    }

    fn cancel_pick_dir(&mut self, session: SessionId) -> Result<bool, FileError> {
        let Some(instance) = self.instance else {
            return Ok(false);
        };
        let mut picker = self.picker.borrow_mut();
        let key = (session.0, instance.0);
        if picker
            .pending_picks
            .get(&key)
            .is_some_and(|e| e.kind == FilePickKind::Dir)
        {
            Ok(picker.pending_picks.remove(&key).is_some())
        } else {
            Ok(false)
        }
    }

    fn list_dir(
        &self,
        session: SessionId,
        dir: DirHandle,
        subpath: &str,
    ) -> Result<Vec<DirEntry>, FileError> {
        self.check_binding_for_dir_grant(session, dir)?;
        self.fs.list_dir(session, dir, subpath)
    }

    fn open_dir_file(
        &mut self,
        session: SessionId,
        dir: DirHandle,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        let nav_gen = self.check_binding_for_dir_grant(session, dir)?;
        let handle = self.fs.open_file_in_dir(session, dir, rel_path, rights)?;
        self.picker
            .borrow_mut()
            .guest_grants
            .entry(session.0)
            .or_default()
            .push((nav_gen, handle));
        Ok(handle)
    }

    fn revoke_dir(&mut self, session: SessionId, dir: DirHandle) -> Result<(), FileError> {
        {
            let mut picker = self.picker.borrow_mut();
            let Some(entries) = picker.guest_dir_grants.get_mut(&session.0) else {
                return Err(FileError::Revoked);
            };
            let Some(pos) = entries.iter().position(|(_, h)| *h == dir) else {
                return Err(FileError::Revoked);
            };
            entries.remove(pos);
        }
        let revoked_files = self.fs.revoke_dir(dir)?;
        if !revoked_files.is_empty() {
            let mut picker = self.picker.borrow_mut();
            if let Some(entries) = picker.guest_grants.get_mut(&session.0) {
                entries.retain(|(_, h)| !revoked_files.contains(h));
            }
            picker.revoked_files.extend(revoked_files);
        }
        Ok(())
    }

    fn read_file(&self, session: SessionId, handle: FileHandle) -> Result<Vec<u8>, FileError> {
        self.check_binding_for_grant(session, handle)?;
        self.fs.read(session, handle)
    }

    fn read_file_range(
        &self,
        session: SessionId,
        handle: FileHandle,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, FileError> {
        self.check_binding_for_grant(session, handle)?;
        self.fs.read_range(session, handle, offset, len)
    }

    fn write_file(
        &mut self,
        session: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        self.check_binding_for_grant(session, handle)?;
        self.fs.write(session, handle, data)
    }

    fn export_file(
        &mut self,
        session: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        self.check_binding_for_grant(session, handle)?;
        self.fs.export(session, handle, data)
    }

    fn revoke_file(&mut self, session: SessionId, handle: FileHandle) -> Result<(), FileError> {
        let removed = {
            let mut picker = self.picker.borrow_mut();
            let Some(entries) = picker.guest_grants.get_mut(&session.0) else {
                return Err(FileError::Revoked);
            };
            let Some(pos) = entries.iter().position(|(_, h)| *h == handle) else {
                return Err(FileError::Revoked);
            };
            entries.remove(pos);
            true
        };
        if removed {
            self.picker.borrow_mut().revoked_files.push(handle);
            self.fs.revoke(handle)
        } else {
            Err(FileError::Revoked)
        }
    }
}
