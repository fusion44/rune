#[allow(unused_imports)]
use without_patch::AcquireTimeout as _;

mod without_patch {
    #[allow(dead_code)]
    pub(super) trait AcquireTimeout {
        fn set_next_acquire_timeout(&self, _timeout: Option<std::time::Duration>) -> bool {
            false
        }
    }

    impl AcquireTimeout for rune_gpu::hal::vulkan::Surface {}
}

pub(super) fn set(surface: &rune_gpu::Surface<'_>, timeout: Option<std::time::Duration>) -> bool {
    // SAFETY: borrows the Vulkan HAL surface handle only to stage a one-shot acquire timeout cap.
    unsafe { surface.as_hal::<rune_gpu::hal::api::Vulkan>() }.is_some_and(|hal| {
        let hal: &rune_gpu::hal::vulkan::Surface = &hal;
        hal.set_next_acquire_timeout(timeout)
    })
}
