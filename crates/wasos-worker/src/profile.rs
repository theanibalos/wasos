use crate::read_module;
use std::io::{self, ErrorKind::InvalidData, Read};
use wasmparser::{Parser, ValType, Validator, types::EntityType};

/// Perfil de ensayo de M01. Solo se conservan los bytes que se validaron.
#[derive(Debug)]
pub struct ValidatedModule(Vec<u8>);

impl ValidatedModule {
    pub fn read(source: impl Read) -> io::Result<Self> {
        let bytes = read_module(source)?;
        let invalid = || io::Error::new(InvalidData, "binario Wasm core inválido");
        if !Parser::is_core_wasm(&bytes) {
            return Err(invalid());
        }
        let types = Validator::new()
            .validate_all(&bytes)
            .map_err(|_| invalid())?;
        let types = types.as_ref();
        if let Some((module, name, _)) = types.core_imports().ok_or_else(invalid)?.next() {
            return Err(io::Error::new(
                InvalidData,
                format!("import prohibido: {}.{}", label(module), label(name)),
            ));
        }
        let run = types
            .core_exports()
            .ok_or_else(invalid)?
            .find(|(name, _)| *name == "run");
        if let Some((_, EntityType::Func(id))) = run {
            let signature = types[id].unwrap_func();
            if signature.params().is_empty() && signature.results() == [ValType::I32] {
                return Ok(Self(bytes));
            }
        }
        Err(io::Error::new(InvalidData, "se requiere run() -> i32"))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

fn label(name: &str) -> String {
    name.chars()
        .flat_map(char::escape_default)
        .take(48)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binary(text: &str) -> Vec<u8> {
        wat::parse_str(text).unwrap()
    }

    #[test]
    fn valid_profile() {
        let bytes = binary(
            r#"(module (func $init unreachable) (start $init)
            (func (export "run") (result i32) i32.const 42))"#,
        );
        let module = ValidatedModule::read(bytes.as_slice()).unwrap();
        assert_eq!(module.as_bytes(), bytes);
    }

    #[test]
    fn invalid_profile() {
        let mut instances = 0;
        let mut reject = |bytes: &[u8], reason: &str| {
            let err = ValidatedModule::read(bytes)
                .map(|_| instances += 1)
                .unwrap_err();
            assert_eq!(err.kind(), InvalidData);
            let message = err.to_string();
            assert!(message.starts_with(reason), "{message}");
            assert!(message.len() <= 120 && !message.contains('\n'));
        };
        let text = r#"(module (func (export "run") (result i32) i32.const 1))"#;
        let bytes = binary(text);
        reject(text.as_bytes(), "binario");
        reject(&bytes[..bytes.len() - 1], "binario");
        reject(b"\0asm\x0d\0\x01\0", "binario");
        reject(
            &binary(r#"(module (func (export "run") (result i32) i64.const 1))"#),
            "binario",
        );
        for item in [
            "",
            r#"(memory (export "run") 1)"#,
            r#"(func (export "run") (param i32) (result i32) local.get 0)"#,
            r#"(func (export "run") (result i64) i64.const 0)"#,
        ] {
            reject(&binary(&format!("(module {item})")), "se requiere");
        }
        for (module, name) in [("wasi_snapshot_preview1", "fd_write"), ("other", "read")] {
            let guest = format!(
                r#"(module (import "{module}" "{name}" (func))
                (func (export "run") (result i32) i32.const 1))"#
            );
            reject(
                &binary(&guest),
                &format!("import prohibido: {module}.{name}"),
            );
        }
        let guest = format!(
            r#"(module (import "x\0a{}" "mem" (memory 1))
            (func (export "run") (result i32) i32.const 1))"#,
            "a".repeat(4096)
        );
        reject(&binary(&guest), r"import prohibido: x\n");
        assert_eq!(instances, 0);
    }
}
