pub struct Stub;

impl wasos_protocol::Provider for Stub {
    fn id(&self) -> u64 {
        1
    }
}
