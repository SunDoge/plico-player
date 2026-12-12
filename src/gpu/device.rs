use ash::vk;
use wgpu::hal::api::Vulkan;

pub(super) type Handles = (wgpu::Adapter, wgpu::Device, wgpu::Queue);

const EXTENSIONS: [&std::ffi::CStr; 3] = [
    ash::khr::video_queue::NAME,
    ash::khr::video_decode_queue::NAME,
    ash::khr::video_decode_h264::NAME,
];

pub(crate) fn window_device(
    instance: &wgpu::Instance,
    surface: &wgpu::Surface<'_>,
) -> plico_wgpu::Result<Option<Handles>> {
    let preference = match std::env::var("PLICO_POWER_PREFERENCE").as_deref() {
        Ok("high" | "high-performance") => wgpu::PowerPreference::HighPerformance,
        _ => wgpu::PowerPreference::LowPower,
    };
    let adapter = match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: preference,
        compatible_surface: Some(surface),
        ..Default::default()
    })) {
        Ok(adapter) if adapter.get_info().backend == wgpu::Backend::Vulkan => adapter,
        _ => return Ok(None),
    };
    match open(&adapter) {
        Ok((device, queue)) if device.is_surface_supported(surface) => {
            eprintln!(
                "Plico Player: Vulkan Video device {}",
                adapter.get_info().name
            );
            Ok(Some((adapter, device, queue)))
        }
        Ok(_) => {
            eprintln!("Plico Player: Vulkan Video device cannot present on this window");
            Ok(None)
        }
        Err(reason) => {
            eprintln!("Plico Player: using software decode ({reason})");
            Ok(None)
        }
    }
}

pub(super) fn open(
    adapter: &wgpu::Adapter,
) -> Result<(wgpu::Device, wgpu::Queue), Box<dyn std::error::Error>> {
    let desc = wgpu::DeviceDescriptor {
        label: Some("Plico Player shared Vulkan Video device"),
        required_limits: wgpu::Limits::default().or_worse_values_from(&adapter.limits()),
        ..Default::default()
    };
    // SAFETY: Open a device from the surface-selected adapter with wgpu's feature
    // chain intact. Extra features and the H.264 queue are checked before creation.
    let device = unsafe {
        let hal = adapter
            .as_hal::<Vulkan>()
            .ok_or("expected a Vulkan adapter")?;
        let instance = hal.shared_instance().raw_instance();
        let physical = hal.raw_physical_device();
        if hal.shared_instance().instance_api_version() < vk::API_VERSION_1_3
            || instance
                .get_physical_device_properties(physical)
                .api_version
                < vk::API_VERSION_1_3
        {
            return Err("Vulkan Video requires Vulkan 1.3".into());
        }
        let available = instance.enumerate_device_extension_properties(physical)?;
        if EXTENSIONS.iter().any(|name| {
            !available
                .iter()
                .any(|ext| ext.extension_name_as_c_str() == Ok(*name))
        }) {
            return Err("adapter does not expose H.264 Vulkan Video".into());
        }
        let decode = decode_family(instance, physical).ok_or("no H.264 decode family")?;
        let mut sync = vk::PhysicalDeviceSynchronization2Features::default();
        let mut host_query = vk::PhysicalDeviceHostQueryResetFeatures::default();
        let mut timeline = vk::PhysicalDeviceTimelineSemaphoreFeatures::default();
        instance.get_physical_device_features2(
            physical,
            &mut vk::PhysicalDeviceFeatures2::default()
                .push_next(&mut sync)
                .push_next(&mut host_query)
                .push_next(&mut timeline),
        );
        if [
            sync.synchronization2,
            host_query.host_query_reset,
            timeline.timeline_semaphore,
        ]
        .contains(&vk::FALSE)
        {
            return Err("required Vulkan synchronization features are missing".into());
        }
        // The two feature structs are alive throughout open_with_callback.
        // Rebuild their links after the feature query.
        host_query.p_next =
            (&mut sync as *mut vk::PhysicalDeviceSynchronization2Features<'_>).cast();
        sync.p_next = std::ptr::null_mut();
        let mut host_query_next = (&mut host_query
            as *mut vk::PhysicalDeviceHostQueryResetFeatures<'_>)
            .cast::<std::ffi::c_void>();
        hal.open_with_callback(
            desc.required_features,
            &desc.required_limits,
            &desc.memory_hints,
            Some(Box::new(|args| {
                for name in EXTENSIONS {
                    if !args.extensions.contains(&name) {
                        args.extensions.push(name);
                    }
                }
                if decode != args.queue_create_infos[0].queue_family_index {
                    args.queue_create_infos.push(
                        vk::DeviceQueueCreateInfo::default()
                            .queue_family_index(decode)
                            .queue_priorities(&[1.]),
                    );
                }
                // Preserve any pNext entries installed before this callback.
                sync.p_next = args.create_info.p_next.cast_mut();
                args.create_info.p_next =
                    std::mem::replace(&mut host_query_next, std::ptr::null_mut()).cast_const();
            })),
        )?
    };
    // SAFETY: The HAL device belongs to this exact adapter and descriptor.
    Ok(unsafe { adapter.create_device_from_hal::<Vulkan>(device, &desc)? })
}

pub(super) fn decode_family(instance: &ash::Instance, physical: vk::PhysicalDevice) -> Option<u32> {
    // SAFETY: The caller borrows the instance and physical device from the same HAL adapter.
    unsafe {
        let count = instance.get_physical_device_queue_family_properties2_len(physical);
        let mut video = vec![vk::QueueFamilyVideoPropertiesKHR::default(); count];
        let mut families: Vec<_> = video
            .iter_mut()
            .map(|p| vk::QueueFamilyProperties2::default().push_next(p))
            .collect();
        instance.get_physical_device_queue_family_properties2(physical, &mut families);
        let families: Vec<_> = families
            .into_iter()
            .map(|f| f.queue_family_properties)
            .collect();
        families
            .iter()
            .zip(&video)
            .position(|(family, video)| {
                family.queue_count > 0
                    && family
                        .queue_flags
                        .contains(vk::QueueFlags::VIDEO_DECODE_KHR)
                    && video
                        .video_codec_operations
                        .contains(vk::VideoCodecOperationFlagsKHR::DECODE_H264)
            })
            .map(|index| index as u32)
    }
}

pub(super) fn context_supported(device: &wgpu::Device) -> bool {
    // SAFETY: Only immutable device metadata is inspected.
    unsafe { device.as_hal::<Vulkan>() }.is_some_and(|hal| {
        EXTENSIONS
            .iter()
            .all(|name| hal.enabled_device_extensions().contains(name))
    })
}
