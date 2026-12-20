use std::cell::Cell;
use std::path::PathBuf;

// Unused when the vendored wgpu-hal's inherent `with_direct_drivers` takes the call.
#[allow(unused_imports)]
use without_patch::WithDirectDrivers as _;

mod without_patch {
    use super::*;

    thread_local! {
        pub(super) static UNPATCHED: Cell<bool> = const { Cell::new(false) };
    }

    #[allow(dead_code)]
    pub(super) trait WithDirectDrivers {
        fn with_direct_drivers<R>(_paths: Vec<PathBuf>, f: impl FnOnce() -> R) -> R {
            UNPATCHED.with(|unpatched| unpatched.set(true));
            f()
        }
    }

    impl WithDirectDrivers for rune_gpu::hal::vulkan::Instance {}
}

pub(super) fn with_direct_drivers<R>(paths: Vec<PathBuf>, f: impl FnOnce() -> R) -> (R, bool) {
    without_patch::UNPATCHED.with(|unpatched| unpatched.set(false));
    let out = rune_gpu::hal::vulkan::Instance::with_direct_drivers(paths, f);
    let patched = !without_patch::UNPATCHED.with(|unpatched| unpatched.replace(false));
    (out, patched)
}

pub(super) fn hook_available() -> bool {
    with_direct_drivers(Vec::new(), || ()).1
}

pub(super) fn has_vulkan_hal(instance: &rune_gpu::Instance) -> bool {
    // SAFETY: borrows the Vulkan HAL instance handle for the duration of this check only.
    unsafe { instance.as_hal::<rune_gpu::hal::api::Vulkan>() }.is_some()
}

pub(super) fn is_direct_driver_instance(instance: &rune_gpu::Instance) -> bool {
    // SAFETY: borrows the Vulkan HAL instance handle to inspect its enabled extension list.
    unsafe { instance.as_hal::<rune_gpu::hal::api::Vulkan>() }.is_some_and(|hal| {
        hal.shared_instance()
            .extensions()
            .contains(&c"VK_LUNARG_direct_driver_loading")
    })
}
