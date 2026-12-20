//! Opt-in Linux wgpu 30 backend (feature `gles`): Vulkan + GLES.
//!
//! Default Linux builds stay on Rune's direct static Vulkan backend with no `wgpu` dependency.
//! With `--features gles` this module becomes the crate's Linux API surface: wgpu 30 handles and
//! descriptors are re-exported directly, `wgpu::hal` / `ash` are re-exported for zero-copy Vulkan
//! interop, and Rune's cache-key helper is provided as [`AdapterExt`].

#![allow(unsafe_code)]

/// Complete wgpu 30 API surface (handles, descriptors, flags, formats, errors, macros, modules).
pub use ::wgpu::*;
/// Vulkan/GLES HAL access (`hal::api::Vulkan`, `hal::api::Gles`, `hal::vulkan::Device`, ...).
pub use ::wgpu::hal;
/// wgpu-core global API re-export (for diagnostics and low-level interop).
pub use ::wgpu::wgc;
/// Naga re-export for shader reflection/interop.
pub use ::wgpu::naga;
/// `ash` Vulkan bindings matching `wgpu::hal::vulkan` raw handles and structs.
pub use ::ash;

/// Rune custom methods on [`wgpu::Adapter`].
pub trait AdapterExt {
    /// `(vendor_id, device_id, pipeline_cache_uuid)` used to key Vulkan pipeline caches.
    fn pipeline_cache_props(&self) -> (u32, u32, [u8; 16]);
}

impl AdapterExt for wgpu::Adapter {
    fn pipeline_cache_props(&self) -> (u32, u32, [u8; 16]) {
        // SAFETY: read-only borrow of the live Vulkan HAL adapter.
        if let Some(hal) = unsafe { self.as_hal::<hal::api::Vulkan>() } {
            let props = hal.physical_device_capabilities().properties();
            return (props.vendor_id, props.device_id, props.pipeline_cache_uuid);
        }
        let info = self.get_info();
        (info.vendor, info.device, [0; 16])
    }
}
