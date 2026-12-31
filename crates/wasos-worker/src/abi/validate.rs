//! Validación estructural y de firmas de módulos Wasm `wasos_v0`.

use wasmparser::{Parser, ValType, Validator, types::EntityType};
use wasos_protocol::{ABI_MODULE, AbiError, AbiLimits, WASI_LITE_MODULE};

/// Versión de ABI detectada en un módulo Wasm validado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbiVersion {
    V0,
    V1,
}

/// Módulo Wasm core validado conforme al contrato `wasos_v0` o `wasos_v1`.
#[derive(Debug, Clone)]
pub struct ValidatedAbiModule {
    bytes: Vec<u8>,
    pub(crate) on_demand: bool,
    pub(crate) version: AbiVersion,
}

impl ValidatedAbiModule {
    pub fn parse(bytes: &[u8]) -> Result<Self, AbiError> {
        Self::parse_with_max_bytes(bytes, wasos_protocol::ABI_DEFAULT_MODULE_BYTES)
    }

    pub fn parse_with_max_bytes(bytes: &[u8], max_bytes: usize) -> Result<Self, AbiError> {
        let limits = AbiLimits::default()
            .with_max_module_bytes(max_bytes)
            .map_err(|_| AbiError::InvalidModule)?;
        Self::parse_with_limits(bytes, &limits)
    }

    pub fn parse_with_limits(bytes: &[u8], limits: &AbiLimits) -> Result<Self, AbiError> {
        let limits = limits.validate()?;
        let max_bytes = limits.max_module_bytes;
        if max_bytes < 8
            || max_bytes > wasos_protocol::ABI_MAX_MODULE_BYTES
            || bytes.len() > max_bytes
            || !Parser::is_core_wasm(bytes)
        {
            return Err(AbiError::InvalidModule);
        }
        let threads_enabled = limits.wasm_threads_enabled();
        let wasi_lite_enabled = limits.wasi_lite_enabled();
        let types = Validator::new()
            .validate_all(bytes)
            .map_err(|_| AbiError::InvalidModule)?;
        let types = types.as_ref();

        let mut event_only = true;
        let mut has_memory = false;
        let mut detected_version: Option<AbiVersion> = None;
        for (module, name, entity) in types.core_imports().ok_or(AbiError::InvalidModule)? {
            if module == WASI_LITE_MODULE {
                if !wasi_lite_enabled {
                    return Err(AbiError::ForbiddenImport);
                }
                let EntityType::Func(func_id) = entity else {
                    return Err(AbiError::ForbiddenImport);
                };
                let sig = types[func_id].unwrap_func();
                if !super::wasi_lite::is_allowed_wasi_lite_import(name, sig.params(), sig.results())
                {
                    return Err(AbiError::ForbiddenImport);
                }
                event_only = false;
                continue;
            }
            if module == wasos_abi::ABI_V1_MODULE {
                if detected_version == Some(AbiVersion::V0) {
                    return Err(AbiError::ForbiddenImport);
                }
                detected_version = Some(AbiVersion::V1);
                if name == "memory" {
                    if !threads_enabled {
                        return Err(AbiError::ForbiddenImport);
                    }
                    let EntityType::Memory(mem_ty) = entity else {
                        return Err(AbiError::ForbiddenImport);
                    };
                    if !mem_ty.shared || mem_ty.memory64 {
                        return Err(AbiError::InvalidModule);
                    }
                    let Some(max_pages) = mem_ty.maximum else {
                        return Err(AbiError::InvalidModule);
                    };
                    let max_bytes_req = max_pages
                        .checked_mul(65_536)
                        .ok_or(AbiError::MemoryOutOfBounds)?;
                    let init_bytes_req = mem_ty
                        .initial
                        .checked_mul(65_536)
                        .ok_or(AbiError::MemoryOutOfBounds)?;
                    if max_bytes_req > limits.max_memory_bytes as u64
                        || init_bytes_req > limits.max_memory_bytes as u64
                    {
                        return Err(AbiError::MemoryOutOfBounds);
                    }
                    has_memory = true;
                    event_only = false;
                    continue;
                }
                let EntityType::Func(func_id) = entity else {
                    return Err(AbiError::ForbiddenImport);
                };
                let sig = types[func_id].unwrap_func();
                event_only &= super::v1::is_event_only_v1_import(name);
                if !super::v1::validate_v1_import(
                    name,
                    sig.params(),
                    sig.results(),
                    threads_enabled,
                ) {
                    return Err(AbiError::ForbiddenImport);
                }
                continue;
            }
            if module != ABI_MODULE {
                return Err(AbiError::ForbiddenImport);
            }
            if detected_version == Some(AbiVersion::V1) {
                return Err(AbiError::ForbiddenImport);
            }
            detected_version = Some(AbiVersion::V0);
            if name == "memory" {
                if !threads_enabled {
                    return Err(AbiError::ForbiddenImport);
                }
                let EntityType::Memory(mem_ty) = entity else {
                    return Err(AbiError::ForbiddenImport);
                };
                if !mem_ty.shared || mem_ty.memory64 {
                    return Err(AbiError::InvalidModule);
                }
                let Some(max_pages) = mem_ty.maximum else {
                    return Err(AbiError::InvalidModule);
                };
                let max_bytes_req = max_pages
                    .checked_mul(65_536)
                    .ok_or(AbiError::MemoryOutOfBounds)?;
                let init_bytes_req = mem_ty
                    .initial
                    .checked_mul(65_536)
                    .ok_or(AbiError::MemoryOutOfBounds)?;
                if max_bytes_req > limits.max_memory_bytes as u64
                    || init_bytes_req > limits.max_memory_bytes as u64
                {
                    return Err(AbiError::MemoryOutOfBounds);
                }
                has_memory = true;
                event_only = false;
                continue;
            }
            let EntityType::Func(func_id) = entity else {
                return Err(AbiError::ForbiddenImport);
            };
            let sig = types[func_id].unwrap_func();
            event_only &= matches!(
                name,
                "surface_present" | "input_poll" | "input_capture" | "nav_request"
            );
            let valid_sig = match name {
                "thread_spawn" => {
                    threads_enabled
                        && sig.params() == [ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "thread_join" => {
                    threads_enabled
                        && sig.params() == [ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "surface_present" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "input_poll" => sig.params() == [ValType::I32] && sig.results() == [ValType::I32],
                "input_capture" => {
                    sig.params() == [ValType::I32] && sig.results() == [ValType::I32]
                }
                "gamepad_state" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "time_now_ms" => sig.params().is_empty() && sig.results() == [ValType::I64],
                "random_get" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "log" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "nav_request" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_create_buffer" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "gpu_write_buffer" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_read_buffer" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_upload_from_file" => {
                    sig.params()
                        == [
                            ValType::I64,
                            ValType::I64,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "gpu_create_texture" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_write_texture" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_write_texture_region" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "gpu_copy_buffer" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "gpu_copy_texture" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "gpu_create_texture_pipeline" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "gpu_create_render_target" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_create_bind_group" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "gpu_create_bind_group_pipeline" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "gpu_create_compute_pipeline" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "gpu_create_shader" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "gpu_create_pipeline" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_submit" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "gpu_caps" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "gpu_submit_tracked" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I64]
                }
                "gpu_poll_ticket" => {
                    sig.params() == [ValType::I64] && sig.results() == [ValType::I32]
                }
                "gpu_read_start" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I64]
                }
                "gpu_read_texture_start" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I64]
                }
                "gpu_read_poll" => {
                    sig.params() == [ValType::I64] && sig.results() == [ValType::I32]
                }
                "gpu_read_take" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_read_cancel" => {
                    sig.params() == [ValType::I64] && sig.results() == [ValType::I32]
                }
                "gpu_destroy" => sig.params() == [ValType::I32] && sig.results() == [ValType::I32],
                "resource_info" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "resource_read_start" => {
                    sig.params() == [ValType::I64, ValType::I64, ValType::I32]
                        && sig.results() == [ValType::I64]
                }
                "resource_read_poll" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "resource_read_cancel" => {
                    sig.params() == [ValType::I64] && sig.results() == [ValType::I32]
                }
                "audio_open" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "audio_write_pcm" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "audio_clock_ms" => {
                    sig.params() == [ValType::I32] && sig.results() == [ValType::I64]
                }
                "audio_close" => sig.params() == [ValType::I32] && sig.results() == [ValType::I32],
                "fetch_start" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I64]
                }
                "fetch_poll" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "fetch_cancel" => sig.params() == [ValType::I64] && sig.results() == [ValType::I32],
                "ws_open" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I64]
                }
                "ws_send" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "ws_recv" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "ws_close" => sig.params() == [ValType::I64] && sig.results() == [ValType::I32],
                "fs_pick_open" => sig.params() == [ValType::I32] && sig.results() == [ValType::I64],
                "fs_pick_poll" => sig.params().is_empty() && sig.results() == [ValType::I64],
                "fs_pick_cancel" => sig.params().is_empty() && sig.results() == [ValType::I32],
                "fs_read" => {
                    sig.params() == [ValType::I64, ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "fs_write" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "fs_close" => sig.params() == [ValType::I64] && sig.results() == [ValType::I32],
                "fs_dir_pick_open" => {
                    sig.params() == [ValType::I32] && sig.results() == [ValType::I64]
                }
                "fs_dir_pick_poll" => sig.params().is_empty() && sig.results() == [ValType::I64],
                "fs_dir_pick_cancel" => sig.params().is_empty() && sig.results() == [ValType::I32],
                "fs_dir_list" => {
                    sig.params()
                        == [
                            ValType::I64,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "fs_dir_open_file" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I64]
                }
                "fs_dir_close" => sig.params() == [ValType::I64] && sig.results() == [ValType::I32],
                "clipboard_read" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "clipboard_write" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "media_open" => sig.params() == [ValType::I64] && sig.results() == [ValType::I64],
                "media_open_url" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I64]
                }
                "media_decode_image" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "media_info" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "media_set_paused" => {
                    sig.params() == [ValType::I64, ValType::I32] && sig.results() == [ValType::I32]
                }
                "media_set_volume" => {
                    sig.params() == [ValType::I64, ValType::I32] && sig.results() == [ValType::I32]
                }
                "media_video_planes" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "media_seek" => {
                    sig.params() == [ValType::I64, ValType::I64] && sig.results() == [ValType::I32]
                }
                "media_poll_frame" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "media_release_frame" => {
                    sig.params() == [ValType::I64, ValType::I64, ValType::I64]
                        && sig.results() == [ValType::I32]
                }
                "media_close" => sig.params() == [ValType::I64] && sig.results() == [ValType::I32],
                "storage_get" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "storage_set" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "storage_delete" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "local_listen" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I64]
                }
                "local_accept" => sig.params() == [ValType::I64] && sig.results() == [ValType::I64],
                "local_recv" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "local_send" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "local_close_conn" => {
                    sig.params() == [ValType::I64] && sig.results() == [ValType::I32]
                }
                "local_close_listener" => {
                    sig.params() == [ValType::I64] && sig.results() == [ValType::I32]
                }
                _ => false,
            };
            if !valid_sig {
                return Err(AbiError::ForbiddenImport);
            }
        }

        let mut on_demand = false;
        let mut has_init = false;
        let mut has_frame = false;
        for (name, entity) in types.core_exports().ok_or(AbiError::InvalidModule)? {
            match (name, entity) {
                (wasos_protocol::ABI_ON_DEMAND, EntityType::Func(func_id)) => {
                    let sig = types[func_id].unwrap_func();
                    on_demand = event_only && sig.params().is_empty() && sig.results().is_empty();
                }
                ("memory", EntityType::Memory(mem_ty)) => {
                    if mem_ty.shared && !threads_enabled {
                        return Err(AbiError::InvalidModule);
                    }
                    has_memory = true;
                }
                ("wasos_init", EntityType::Func(func_id)) => {
                    let sig = types[func_id].unwrap_func();
                    if sig.params() == [ValType::I32, ValType::I32] && sig.results().is_empty() {
                        has_init = true;
                    }
                }
                ("wasos_frame", EntityType::Func(func_id)) => {
                    let sig = types[func_id].unwrap_func();
                    if sig.params() == [ValType::I32] && sig.results().is_empty() {
                        has_frame = true;
                    }
                }
                _ => {}
            }
        }

        if !has_memory || !has_init || !has_frame {
            return Err(AbiError::MissingExport);
        }

        Ok(Self {
            bytes: bytes.to_vec(),
            on_demand,
            version: detected_version.unwrap_or(AbiVersion::V0),
        })
    }

    pub fn abi_version(&self) -> AbiVersion {
        self.version
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Devuelve un diagnóstico detallado en español cuando un módulo `.wasm` no cumple
    /// el contrato `wasos_v0`, o `Ok(())` si es válido bajo `limits`.
    pub fn diagnose_with_limits(bytes: &[u8], limits: &AbiLimits) -> Result<(), String> {
        let limits = limits
            .validate()
            .map_err(|_| "límites ABI inválidos".to_owned())?;
        let max_bytes = limits.max_module_bytes;
        if bytes.len() > max_bytes {
            return Err(format!(
                "el módulo ocupa {} bytes y supera el límite de {} MiB ({max_bytes} bytes)",
                bytes.len(),
                max_bytes / (1024 * 1024)
            ));
        }
        if bytes.len() < 8 || !Parser::is_core_wasm(bytes) {
            return Err("el archivo no es un módulo WebAssembly core válido".to_owned());
        }
        let threads_enabled = limits.wasm_threads_enabled();
        let wasi_lite_enabled = limits.wasi_lite_enabled();
        let types = Validator::new()
            .validate_all(bytes)
            .map_err(|err| format!("validación WebAssembly fallida: {err}"))?;
        let types = types.as_ref();

        let format_sig = |params: &[ValType], results: &[ValType]| -> String {
            let fmt_list = |xs: &[ValType]| -> String {
                xs.iter()
                    .map(|t| format!("{t:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            format!("({}) -> ({})", fmt_list(params), fmt_list(results))
        };

        let mut has_memory = false;
        for (module, name, entity) in types
            .core_imports()
            .ok_or_else(|| "no se pudieron leer los imports del módulo".to_owned())?
        {
            if module == WASI_LITE_MODULE {
                if !wasi_lite_enabled {
                    return Err(format!(
                        "import prohibido `{module}.{name}` (perfil wasi-lite desactivado; pulsa Ctrl+Shift+U)"
                    ));
                }
                let EntityType::Func(func_id) = entity else {
                    return Err(format!("import `{module}.{name}` no es una función"));
                };
                let sig = types[func_id].unwrap_func();
                if !super::wasi_lite::is_allowed_wasi_lite_import(name, sig.params(), sig.results())
                {
                    return Err(format!(
                        "import `{module}.{name}` no permitido en wasi-lite o firma inválida {}",
                        format_sig(sig.params(), sig.results())
                    ));
                }
                continue;
            }
            if module != ABI_MODULE {
                return Err(format!(
                    "módulo de import prohibido `{module}.{name}` (solo se admite `{ABI_MODULE}`)"
                ));
            }
            if name == "memory" {
                if !threads_enabled {
                    return Err(
                        "import `wasos_v0.memory` solo se permite con wasm-threads activo"
                            .to_owned(),
                    );
                }
                let EntityType::Memory(mem_ty) = entity else {
                    return Err("import `wasos_v0.memory` no es una memoria".to_owned());
                };
                if !mem_ty.shared || mem_ty.memory64 {
                    return Err(
                        "import `wasos_v0.memory` debe ser memoria compartida de 32 bits"
                            .to_owned(),
                    );
                }
                let Some(max_pages) = mem_ty.maximum else {
                    return Err("import `wasos_v0.memory` debe declarar tamaño máximo".to_owned());
                };
                let max_bytes_req = max_pages
                    .checked_mul(65_536)
                    .ok_or_else(|| "tamaño máximo de memoria desborda u64".to_owned())?;
                let init_bytes_req = mem_ty
                    .initial
                    .checked_mul(65_536)
                    .ok_or_else(|| "tamaño inicial de memoria desborda u64".to_owned())?;
                if max_bytes_req > limits.max_memory_bytes as u64
                    || init_bytes_req > limits.max_memory_bytes as u64
                {
                    return Err(format!(
                        "memoria lineal solicitada supera el límite de {} MiB",
                        limits.max_memory_bytes / (1024 * 1024)
                    ));
                }
                has_memory = true;
                continue;
            }
            let EntityType::Func(func_id) = entity else {
                return Err(format!("import `{module}.{name}` no es una función"));
            };
            let sig = types[func_id].unwrap_func();
            if Self::parse_with_limits(bytes, &limits).is_ok() {
                return Ok(());
            }
            // Re-validar individualmente si el fallo fue en este import.
            let check = match name {
                "thread_spawn" | "thread_join" => {
                    threads_enabled
                        && sig.params() == [ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "surface_present" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "input_poll" | "input_capture" | "gpu_destroy" | "audio_close" => {
                    sig.params() == [ValType::I32] && sig.results() == [ValType::I32]
                }
                "gamepad_state"
                | "random_get"
                | "log"
                | "gpu_create_buffer"
                | "gpu_create_bind_group"
                | "gpu_create_shader"
                | "gpu_submit"
                | "gpu_caps"
                | "resource_info"
                | "clipboard_read"
                | "clipboard_write"
                | "storage_delete" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "time_now_ms" => sig.params().is_empty() && sig.results() == [ValType::I64],
                "nav_request"
                | "gpu_create_texture"
                | "gpu_create_render_target"
                | "gpu_create_pipeline" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_write_buffer" | "gpu_read_buffer" | "gpu_write_texture" | "audio_open"
                | "storage_get" | "storage_set" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_upload_from_file" => {
                    sig.params()
                        == [
                            ValType::I64,
                            ValType::I64,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "gpu_create_texture_pipeline"
                | "gpu_create_bind_group_pipeline"
                | "gpu_create_compute_pipeline" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "gpu_submit_tracked" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I64]
                }
                "gpu_read_start" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I64]
                }
                "gpu_read_texture_start" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I64]
                }
                "gpu_copy_buffer" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "gpu_write_texture_region" | "gpu_copy_texture" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "resource_read_start" => {
                    sig.params() == [ValType::I64, ValType::I64, ValType::I32]
                        && sig.results() == [ValType::I64]
                }
                "resource_read_poll" | "gpu_read_take" | "fetch_poll" | "ws_recv"
                | "media_info" | "media_video_planes" | "media_poll_frame" | "local_recv" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "resource_read_cancel"
                | "gpu_poll_ticket"
                | "gpu_read_poll"
                | "gpu_read_cancel"
                | "fetch_cancel"
                | "ws_close"
                | "fs_close"
                | "fs_dir_close"
                | "media_close"
                | "local_close_conn"
                | "local_close_listener" => {
                    sig.params() == [ValType::I64] && sig.results() == [ValType::I32]
                }
                "audio_write_pcm" | "fs_write" | "local_send" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "audio_clock_ms" => {
                    sig.params() == [ValType::I32] && sig.results() == [ValType::I64]
                }
                "fetch_start" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I64]
                }
                "ws_open" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I64]
                }
                "ws_send" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "fs_pick_open" | "fs_dir_pick_open" => {
                    sig.params() == [ValType::I32] && sig.results() == [ValType::I64]
                }
                "fs_pick_poll" | "fs_dir_pick_poll" => {
                    sig.params().is_empty() && sig.results() == [ValType::I64]
                }
                "fs_pick_cancel" | "fs_dir_pick_cancel" => {
                    sig.params().is_empty() && sig.results() == [ValType::I32]
                }
                "fs_read" => {
                    sig.params() == [ValType::I64, ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "fs_dir_list" => {
                    sig.params()
                        == [
                            ValType::I64,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "fs_dir_open_file" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I64]
                }
                "media_open" | "local_accept" => {
                    sig.params() == [ValType::I64] && sig.results() == [ValType::I64]
                }
                "media_open_url" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I64]
                }
                "media_decode_image" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "media_set_paused" | "media_set_volume" => {
                    sig.params() == [ValType::I64, ValType::I32] && sig.results() == [ValType::I32]
                }
                "media_seek" => {
                    sig.params() == [ValType::I64, ValType::I64] && sig.results() == [ValType::I32]
                }
                "media_release_frame" => {
                    sig.params() == [ValType::I64, ValType::I64, ValType::I64]
                        && sig.results() == [ValType::I32]
                }
                "local_listen" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I64]
                }
                _ => {
                    return Err(format!(
                        "import desconocido `{ABI_MODULE}.{name}` con firma {}",
                        format_sig(sig.params(), sig.results())
                    ));
                }
            };
            if !check {
                return Err(format!(
                    "firma incorrecta en import `{ABI_MODULE}.{name}`: recibida {}",
                    format_sig(sig.params(), sig.results())
                ));
            }
        }

        let mut init_note: Option<String> = None;
        let mut frame_note: Option<String> = None;
        let mut has_init = false;
        let mut has_frame = false;
        for (name, entity) in types
            .core_exports()
            .ok_or_else(|| "no se pudieron leer los exports del módulo".to_owned())?
        {
            match (name, entity) {
                ("memory", EntityType::Memory(mem_ty)) => {
                    if mem_ty.shared && !threads_enabled {
                        return Err(
                            "export `memory` compartido requiere perfil pesado con wasm-threads"
                                .to_owned(),
                        );
                    }
                    has_memory = true;
                }
                ("wasos_init", EntityType::Func(func_id)) => {
                    let sig = types[func_id].unwrap_func();
                    if sig.params() == [ValType::I32, ValType::I32] && sig.results().is_empty() {
                        has_init = true;
                    } else {
                        init_note = Some(format!(
                            "export `wasos_init` tiene firma {} pero debe ser (I32, I32) -> ()",
                            format_sig(sig.params(), sig.results())
                        ));
                    }
                }
                ("wasos_frame", EntityType::Func(func_id)) => {
                    let sig = types[func_id].unwrap_func();
                    if sig.params() == [ValType::I32] && sig.results().is_empty() {
                        has_frame = true;
                    } else {
                        frame_note = Some(format!(
                            "export `wasos_frame` tiene firma {} pero debe ser (I32) -> ()",
                            format_sig(sig.params(), sig.results())
                        ));
                    }
                }
                _ => {}
            }
        }

        if !has_memory {
            return Err("falta el export obligatorio `memory`".to_owned());
        }
        if !has_init {
            return Err(init_note.unwrap_or_else(|| {
                "falta el export obligatorio `wasos_init(width: i32, height: i32)`".to_owned()
            }));
        }
        if !has_frame {
            return Err(frame_note.unwrap_or_else(|| {
                "falta el export obligatorio `wasos_frame(dt_ms: i32)`".to_owned()
            }));
        }
        Ok(())
    }
}

/// Diagnóstico detallado en español de un módulo `.wasm` bajo `limits`.
pub fn diagnose_abi_module(bytes: &[u8], limits: &AbiLimits) -> Result<(), String> {
    ValidatedAbiModule::diagnose_with_limits(bytes, limits)
}
