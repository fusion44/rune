// Unused when the vendored wgpu-hal's inherent methods take the call.
#[allow(unused_imports)]
use without_patch::PresentRects as _;

mod without_patch {
    #[allow(dead_code)]
    pub(super) trait PresentRects {
        fn presents_rects(&self) -> bool {
            false
        }
        fn set_present_rects(&self, _rects: &[[i32; 4]]) {}
    }

    impl PresentRects for rune_gpu::hal::vulkan::Surface {}
}

pub fn presents_rects(surface: &rune_gpu::Surface<'_>) -> bool {
    // SAFETY: borrows the Vulkan HAL surface handle only to query swapchain support.
    unsafe { surface.as_hal::<rune_gpu::hal::api::Vulkan>() }.is_some_and(|hal| {
        let hal: &rune_gpu::hal::vulkan::Surface = &hal;
        hal.presents_rects()
    })
}

pub fn set_present_rects(surface: &rune_gpu::Surface<'_>, rects: &[[i32; 4]]) {
    // SAFETY: borrows the Vulkan HAL surface handle only to stage dirty rects for the next present.
    if let Some(hal) = unsafe { surface.as_hal::<rune_gpu::hal::api::Vulkan>() } {
        let hal: &rune_gpu::hal::vulkan::Surface = &hal;
        hal.set_present_rects(rects);
    }
}
