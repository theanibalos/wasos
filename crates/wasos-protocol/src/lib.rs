//! Contratos compartidos del microkernel WasOS organizados por dominio.

pub mod abi;
pub mod audio;
pub mod blocks;
pub mod cache;
pub mod data;
pub mod display;
pub mod fs;
pub mod gpu;
pub mod https;
pub mod input;
pub mod kernel;
pub mod manifest;
pub mod nav;
pub mod net;
pub mod shell;
pub mod surface;
pub mod worker;

pub use abi::*;
pub use audio::*;
pub use blocks::*;
pub use cache::*;
pub use data::*;
pub use display::*;
pub use fs::*;
pub use gpu::*;
pub use https::*;
pub use input::*;
pub use kernel::*;
pub use manifest::*;
pub use nav::*;
pub use net::*;
pub use shell::*;
pub use surface::*;
pub use worker::*;
