use super::*;

pub(super) struct ChildFsBridge<'a, R: Read, W: Write>(pub(super) &'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> FsBridge for ChildFsBridge<'_, R, W> {
    fn pick_file(
        &mut self,
        session: SessionId,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        match self.start_pick_file(session, rights)? {
            FilePickPoll::Ready(h) => Ok(h),
            FilePickPoll::Pending => Err(FileError::Pending),
            FilePickPoll::Cancelled => Err(FileError::NotFound),
        }
    }

    fn start_pick_file(
        &mut self,
        _session: SessionId,
        rights: FileRights,
    ) -> Result<FilePickPoll, FileError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_PICK_START, vec![rights.as_u32() as u8])
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(FilePickPoll::Pending),
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [3] => Ok(FilePickPoll::Cancelled),
            AbiBridgeOutcome::Ok(data) if data.len() == 17 && data[0] == 1 => {
                let id = u64::from_le_bytes(data[1..9].try_into().map_err(|_| FileError::IoError)?);
                let generation =
                    u64::from_le_bytes(data[9..17].try_into().map_err(|_| FileError::IoError)?);
                Ok(FilePickPoll::Ready(FileHandle { id, generation }))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn poll_pick_file(&mut self, _session: SessionId) -> Result<FilePickPoll, FileError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_PICK_POLL, vec![])
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(FilePickPoll::Pending),
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [3] => Ok(FilePickPoll::Cancelled),
            AbiBridgeOutcome::Ok(data) if data.len() == 17 && data[0] == 1 => {
                let id = u64::from_le_bytes(data[1..9].try_into().map_err(|_| FileError::IoError)?);
                let generation =
                    u64::from_le_bytes(data[9..17].try_into().map_err(|_| FileError::IoError)?);
                Ok(FilePickPoll::Ready(FileHandle { id, generation }))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            _ => Err(FileError::IoError),
        }
    }

    fn cancel_pick_file(&mut self, _session: SessionId) -> Result<bool, FileError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_PICK_CANCEL, vec![])
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(FileError::IoError),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            _ => Err(FileError::IoError),
        }
    }

    fn read_file(&self, session: SessionId, handle: FileHandle) -> Result<Vec<u8>, FileError> {
        self.read_file_range(session, handle, 0, 1024 * 1024)
    }

    fn read_file_range(
        &self,
        _session: SessionId,
        handle: FileHandle,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, FileError> {
        let cap = u32::try_from(len).unwrap_or(u32::MAX);
        let mut payload = Vec::with_capacity(28);
        payload.extend_from_slice(&handle.id.to_le_bytes());
        payload.extend_from_slice(&handle.generation.to_le_bytes());
        payload.extend_from_slice(&offset.to_le_bytes());
        payload.extend_from_slice(&cap.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_READ_RANGE, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                Ok(data[1..].to_vec())
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn write_file(
        &mut self,
        _session: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        let mut payload = Vec::with_capacity(16 + data.len());
        payload.extend_from_slice(&handle.id.to_le_bytes());
        payload.extend_from_slice(&handle.generation.to_le_bytes());
        payload.extend_from_slice(data);
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_WRITE, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_file_error(d[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn export_file(
        &mut self,
        _session: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        let mut payload = Vec::with_capacity(16 + data.len());
        payload.extend_from_slice(&handle.id.to_le_bytes());
        payload.extend_from_slice(&handle.generation.to_le_bytes());
        payload.extend_from_slice(data);
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_EXPORT, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_file_error(d[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn revoke_file(&mut self, _session: SessionId, handle: FileHandle) -> Result<(), FileError> {
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&handle.id.to_le_bytes());
        payload.extend_from_slice(&handle.generation.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_REVOKE, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_file_error(d[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            _ => Err(FileError::IoError),
        }
    }

    fn start_pick_dir(
        &mut self,
        _session: SessionId,
        rights: FileRights,
    ) -> Result<wasos_protocol::DirPickPoll, FileError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_DIR_PICK_START, vec![rights.as_u32() as u8])
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => {
                Ok(wasos_protocol::DirPickPoll::Pending)
            }
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [3] => {
                Ok(wasos_protocol::DirPickPoll::Cancelled)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 17 && data[0] == 1 => {
                let id = u64::from_le_bytes(data[1..9].try_into().map_err(|_| FileError::IoError)?);
                let generation =
                    u64::from_le_bytes(data[9..17].try_into().map_err(|_| FileError::IoError)?);
                Ok(wasos_protocol::DirPickPoll::Ready(
                    wasos_protocol::DirHandle { id, generation },
                ))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn poll_pick_dir(
        &mut self,
        _session: SessionId,
    ) -> Result<wasos_protocol::DirPickPoll, FileError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_DIR_PICK_POLL, vec![])
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => {
                Ok(wasos_protocol::DirPickPoll::Pending)
            }
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [3] => {
                Ok(wasos_protocol::DirPickPoll::Cancelled)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 17 && data[0] == 1 => {
                let id = u64::from_le_bytes(data[1..9].try_into().map_err(|_| FileError::IoError)?);
                let generation =
                    u64::from_le_bytes(data[9..17].try_into().map_err(|_| FileError::IoError)?);
                Ok(wasos_protocol::DirPickPoll::Ready(
                    wasos_protocol::DirHandle { id, generation },
                ))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            _ => Err(FileError::IoError),
        }
    }

    fn cancel_pick_dir(&mut self, _session: SessionId) -> Result<bool, FileError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_DIR_PICK_CANCEL, vec![])
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(FileError::IoError),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            _ => Err(FileError::IoError),
        }
    }

    fn list_dir(
        &self,
        _session: SessionId,
        dir: wasos_protocol::DirHandle,
        subpath: &str,
    ) -> Result<Vec<wasos_protocol::DirEntry>, FileError> {
        let mut payload = Vec::with_capacity(16 + subpath.len());
        payload.extend_from_slice(&dir.id.to_le_bytes());
        payload.extend_from_slice(&dir.generation.to_le_bytes());
        payload.extend_from_slice(subpath.as_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_DIR_LIST, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                wasos_protocol::decode_dir_entries(&data[1..])
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn open_dir_file(
        &mut self,
        _session: SessionId,
        dir: wasos_protocol::DirHandle,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        let mut payload = Vec::with_capacity(17 + rel_path.len());
        payload.extend_from_slice(&dir.id.to_le_bytes());
        payload.extend_from_slice(&dir.generation.to_le_bytes());
        payload.push(rights.as_u32() as u8);
        payload.extend_from_slice(rel_path.as_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_DIR_OPEN_FILE, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 17 && data[0] == 1 => {
                let id = u64::from_le_bytes(data[1..9].try_into().map_err(|_| FileError::IoError)?);
                let generation =
                    u64::from_le_bytes(data[9..17].try_into().map_err(|_| FileError::IoError)?);
                Ok(FileHandle { id, generation })
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn revoke_dir(
        &mut self,
        _session: SessionId,
        dir: wasos_protocol::DirHandle,
    ) -> Result<(), FileError> {
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&dir.id.to_le_bytes());
        payload.extend_from_slice(&dir.generation.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_DIR_REVOKE, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_file_error(d[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            _ => Err(FileError::IoError),
        }
    }
}
