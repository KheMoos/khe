#[cfg(feature = "viewer")]
pub mod backend;
pub mod device;
pub mod error;
#[cfg(feature = "viewer")]
pub mod moo_adapter;
#[cfg(feature = "viewer")]
mod options;
pub mod renderer;
#[cfg(feature = "viewer")]
mod screenshot;
#[cfg(feature = "viewer")]
mod surface;
#[cfg(feature = "viewer")]
pub mod window;

#[cfg(all(target_arch = "wasm32", feature = "viewer"))]
use wasm_bindgen::prelude::*;

#[cfg(all(target_arch = "wasm32", feature = "viewer"))]
#[wasm_bindgen(start)]
pub fn start() {
    std::panic::set_hook(Box::new(console_error_panic_hook::hook));
    console_log::init_with_level(log::Level::Info).expect("Could not initialize logger");
    if let Err(e) = window::run() {
        wasm_bindgen::throw_str(&e.to_string());
    }
}

pub use device::{AdapterChoice, request_device};
pub use error::Error;
pub use renderer::{InstanceInput, Renderer};
pub use wgpu;
#[cfg(feature = "viewer")]
pub use window::run;
