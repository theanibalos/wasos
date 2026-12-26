//! Exportación de textura compartida en VRAM vía DMA-BUF en Linux (`VK_EXT_external_memory_dma_buf`).

use ash::vk;
use std::os::unix::io::{FromRawFd, OwnedFd};
use wasos_protocol::{
    DRM_FORMAT_ABGR8888, DRM_FORMAT_MOD_INVALID, DRM_FORMAT_MOD_LINEAR, GpuError,
    GpuSharedSurfaceDesc,
};

pub(crate) struct DmabufExportTarget {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) texture: wgpu::Texture,
    pub(crate) desc: GpuSharedSurfaceDesc,
    pub(crate) generation: u64,
}

fn find_memory_type(
    props: &vk::PhysicalDeviceMemoryProperties,
    type_bits: u32,
    preferred: vk::MemoryPropertyFlags,
) -> Option<u32> {
    for i in 0..props.memory_type_count {
        if (type_bits & (1 << i)) != 0
            && props.memory_types[i as usize]
                .property_flags
                .contains(preferred)
        {
            return Some(i);
        }
    }
    for i in 0..props.memory_type_count {
        if (type_bits & (1 << i)) != 0 {
            return Some(i);
        }
    }
    None
}

pub(crate) fn create_dmabuf_export(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    generation: u64,
) -> Result<(DmabufExportTarget, OwnedFd), GpuError> {
    let (vk_image, vk_memory, desc, fd, raw_dev_clone) = unsafe {
        let hal_guard = device
            .as_hal::<wgpu::hal::api::Vulkan>()
            .ok_or(GpuError::DeviceUnavailable)?;
        let exts = hal_guard.enabled_device_extensions();
        if !exts.contains(&ash::khr::external_memory_fd::NAME)
            || !exts.contains(&ash::ext::external_memory_dma_buf::NAME)
        {
            return Err(GpuError::DeviceUnavailable);
        }

        let raw_dev = hal_guard.raw_device();
        let raw_phys = hal_guard.raw_physical_device();
        let raw_inst = hal_guard.shared_instance().raw_instance();
        let phys_props = raw_inst.get_physical_device_properties(raw_phys);
        if phys_props.vendor_id == 0 || phys_props.device_id == 0 {
            return Err(GpuError::DeviceUnavailable);
        }

        let has_drm_mod = exts.contains(&ash::ext::image_drm_format_modifier::NAME);
        let drm_mods = [DRM_FORMAT_MOD_LINEAR];
        let mut mod_list =
            vk::ImageDrmFormatModifierListCreateInfoEXT::default().drm_format_modifiers(&drm_mods);
        let mut ext_img_info = vk::ExternalMemoryImageCreateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let mut img_info = vk::ImageCreateInfo::default()
            .push_next(&mut ext_img_info)
            .image_type(vk::ImageType::TYPE_2D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(if has_drm_mod {
                vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT
            } else {
                vk::ImageTiling::LINEAR
            })
            .usage(vk::ImageUsageFlags::TRANSFER_DST)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        if has_drm_mod {
            img_info = img_info.push_next(&mut mod_list);
        }

        let vk_image = raw_dev
            .create_image(&img_info, None)
            .map_err(|_| GpuError::DeviceUnavailable)?;

        let reqs = raw_dev.get_image_memory_requirements(vk_image);
        let mem_props = raw_inst.get_physical_device_memory_properties(raw_phys);
        let Some(mem_type) = find_memory_type(
            &mem_props,
            reqs.memory_type_bits,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        ) else {
            raw_dev.destroy_image(vk_image, None);
            return Err(GpuError::DeviceUnavailable);
        };

        let mut export_info = vk::ExportMemoryAllocateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(vk_image);
        let alloc_info = vk::MemoryAllocateInfo::default()
            .push_next(&mut export_info)
            .push_next(&mut dedicated)
            .allocation_size(reqs.size)
            .memory_type_index(mem_type);

        let vk_memory = match raw_dev.allocate_memory(&alloc_info, None) {
            Ok(mem) => mem,
            Err(_) => {
                raw_dev.destroy_image(vk_image, None);
                return Err(GpuError::DeviceUnavailable);
            }
        };

        if raw_dev.bind_image_memory(vk_image, vk_memory, 0).is_err() {
            raw_dev.free_memory(vk_memory, None);
            raw_dev.destroy_image(vk_image, None);
            return Err(GpuError::DeviceUnavailable);
        }

        let sub_layout = raw_dev.get_image_subresource_layout(
            vk_image,
            vk::ImageSubresource {
                aspect_mask: if has_drm_mod {
                    vk::ImageAspectFlags::MEMORY_PLANE_0_EXT
                } else {
                    vk::ImageAspectFlags::COLOR
                },
                mip_level: 0,
                array_layer: 0,
            },
        );
        let stride = u32::try_from(sub_layout.row_pitch).map_err(|_| {
            raw_dev.free_memory(vk_memory, None);
            raw_dev.destroy_image(vk_image, None);
            GpuError::DeviceUnavailable
        })?;
        let offset = u32::try_from(sub_layout.offset).map_err(|_| {
            raw_dev.free_memory(vk_memory, None);
            raw_dev.destroy_image(vk_image, None);
            GpuError::DeviceUnavailable
        })?;

        let ext_fd_fn = ash::khr::external_memory_fd::Device::new(raw_inst, raw_dev);
        let fd_info = vk::MemoryGetFdInfoKHR::default()
            .memory(vk_memory)
            .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let raw_fd = match ext_fd_fn.get_memory_fd(&fd_info) {
            Ok(fd) if fd >= 0 => fd,
            _ => {
                raw_dev.free_memory(vk_memory, None);
                raw_dev.destroy_image(vk_image, None);
                return Err(GpuError::DeviceUnavailable);
            }
        };

        let modifier = if has_drm_mod {
            DRM_FORMAT_MOD_LINEAR
        } else {
            DRM_FORMAT_MOD_INVALID
        };
        let desc = GpuSharedSurfaceDesc {
            width,
            height,
            stride,
            offset,
            drm_fourcc: DRM_FORMAT_ABGR8888,
            modifier,
            drm_vendor_id: phys_props.vendor_id,
            drm_device_id: phys_props.device_id,
        };
        let owned_fd = OwnedFd::from_raw_fd(raw_fd);
        (vk_image, vk_memory, desc, owned_fd, raw_dev.clone())
    };

    let hal_desc = wgpu::hal::TextureDescriptor {
        label: Some("wasos-dmabuf-export"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUses::COPY_DST,
        memory_flags: wgpu::hal::MemoryFlags::empty(),
        view_formats: vec![],
        texture_binding_view_dimension: None,
    };

    let drop_cb: wgpu::hal::DropCallback = Box::new(move || unsafe {
        raw_dev_clone.destroy_image(vk_image, None);
        raw_dev_clone.free_memory(vk_memory, None);
    });

    let texture = unsafe {
        let hal_tex = {
            let hal_guard = device
                .as_hal::<wgpu::hal::api::Vulkan>()
                .ok_or(GpuError::DeviceUnavailable)?;
            hal_guard.texture_from_raw(
                vk_image,
                &hal_desc,
                Some(drop_cb),
                wgpu::hal::vulkan::TextureMemory::External,
            )
        };
        let wgpu_desc = wgpu::TextureDescriptor {
            label: Some("wasos-dmabuf-export"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        device.create_texture_from_hal::<wgpu::hal::api::Vulkan>(
            hal_tex,
            &wgpu_desc,
            wgpu::TextureUses::empty(),
            false,
        )
    };

    Ok((
        DmabufExportTarget {
            width,
            height,
            texture,
            desc,
            generation,
        },
        fd,
    ))
}
