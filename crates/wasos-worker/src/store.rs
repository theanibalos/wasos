use wasmtime::{Engine, Store, StoreLimits, StoreLimitsBuilder};

/// Un almacén nuevo por ejecución. Los límites de tamaño se aplican por recurso.
pub fn limited_store(engine: &Engine) -> Store<StoreLimits> {
    let limits = StoreLimitsBuilder::new()
        .instances(1)
        .memories(1)
        .memory_size(16 * 65536)
        .tables(1)
        .table_elements(256)
        .trap_on_grow_failure(true)
        .build();
    let mut store = Store::new(engine, limits);
    store.limiter(|limits| limits);
    store
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmtime::{Memory, MemoryType, Ref, RefType, Table, TableType};

    fn table_type(min: u32) -> TableType {
        TableType::new(RefType::FUNCREF, min, None).unwrap()
    }

    #[test]
    fn store_budget() {
        let engine = Engine::default();
        for (pages, entries) in [(16, 256), (15, 255)] {
            let mut store = limited_store(&engine);
            let memory = Memory::new(&mut store, MemoryType::new(pages, None).unwrap()).unwrap();
            let table = Table::new(&mut store, table_type(entries), Ref::Func(None)).unwrap();
            if pages == 15 {
                assert_eq!(memory.grow(&mut store, 1).unwrap(), 15);
                assert_eq!(table.grow(&mut store, 1, Ref::Func(None)).unwrap(), 255);
            }
            assert_eq!(memory.data_size(&store), 1 << 20);
            assert_eq!(table.size(&store), 256);
        }
    }

    #[test]
    fn store_overflow() {
        let engine = Engine::default();
        assert!(
            Memory::new(
                &mut limited_store(&engine),
                MemoryType::new(17, None).unwrap()
            )
            .is_err()
        );
        assert!(
            Table::new(
                &mut limited_store(&engine),
                table_type(257),
                Ref::Func(None)
            )
            .is_err()
        );

        let mut store = limited_store(&engine);
        let memory = Memory::new(&mut store, MemoryType::new(16, None).unwrap()).unwrap();
        let table = Table::new(&mut store, table_type(256), Ref::Func(None)).unwrap();
        assert!(memory.grow(&mut store, 1).is_err());
        assert!(table.grow(&mut store, 1, Ref::Func(None)).is_err());
        assert!(Memory::new(&mut store, MemoryType::new(0, None).unwrap()).is_err());
        assert!(Table::new(&mut store, table_type(0), Ref::Func(None)).is_err());
        assert_eq!(memory.size(&store), 16);
        assert_eq!(table.size(&store), 256);
    }
}
