//! Validación estructural y de firmas de módulos Wasm `wasos_v1`.

use wasmparser::{Parser, ValType, Validator, types::EntityType};
use wasos_abi::ABI_V1_MODULE;
use wasos_protocol::{AbiError, AbiLimits, WASI_LITE_MODULE};

/// Versión de ABI detectada en un módulo Wasm validado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbiVersion {
    V1,
}

/// Módulo Wasm core validado conforme al contrato `wasos_v1`.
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
            if module != ABI_V1_MODULE {
                return Err(AbiError::ForbiddenImport);
            }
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
            if !super::v1::validate_v1_import(name, sig.params(), sig.results(), threads_enabled) {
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
            version: AbiVersion::V1,
        })
    }

    pub fn abi_version(&self) -> AbiVersion {
        self.version
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Devuelve un diagnóstico detallado en español cuando un módulo `.wasm` no cumple
    /// el contrato `wasos_v1`, o `Ok(())` si es válido bajo `limits`.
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
            if module != ABI_V1_MODULE {
                return Err(format!(
                    "módulo de import prohibido `{module}.{name}` (solo se admite `{ABI_V1_MODULE}`)"
                ));
            }
            if name == "memory" {
                if !threads_enabled {
                    return Err(format!(
                        "import `{ABI_V1_MODULE}.memory` solo se permite con wasm-threads activo"
                    ));
                }
                let EntityType::Memory(mem_ty) = entity else {
                    return Err(format!("import `{ABI_V1_MODULE}.memory` no es una memoria"));
                };
                if !mem_ty.shared || mem_ty.memory64 {
                    return Err(format!(
                        "import `{ABI_V1_MODULE}.memory` debe ser memoria compartida de 32 bits"
                    ));
                }
                let Some(max_pages) = mem_ty.maximum else {
                    return Err(format!(
                        "import `{ABI_V1_MODULE}.memory` debe declarar tamaño máximo"
                    ));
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
            if !super::v1::validate_v1_import(name, sig.params(), sig.results(), threads_enabled) {
                return Err(format!(
                    "import desconocido o firma incorrecta en `{ABI_V1_MODULE}.{name}`: recibida {}",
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
