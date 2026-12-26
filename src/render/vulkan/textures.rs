//! Pictures on the GPU: memory shared by many, upload, and smaller copies for showing them scaled down.

use super::*;

/// The first of these holds 4 MB, each further one twice as much, up to this.
const HEAP: u64 = 32 << 20;

struct Heap {
    memory: vk::DeviceMemory,
    ty: u32,
    free: Free,
}

pub struct Tex {
    image: vk::Image,
    view: vk::ImageView,
    set: vk::DescriptorSet,
    heap: usize,
    place: (u64, u64),
}

struct Upload {
    id: TextureId,
    block: Block,
    size: (u32, u32),
    levels: u32,
}

pub struct Textures {
    all: FxHashMap<TextureId, Tex>,
    waiting: Vec<Upload>,
    heaps: Vec<Heap>,
    sets: Vec<vk::DescriptorSet>,
    pools: Vec<vk::DescriptorPool>,
    max: u32,
}

impl Textures {
    pub fn new(max: u32) -> Self {
        Textures { all: Default::default(), waiting: vec![], heaps: vec![], sets: vec![], pools: vec![], max }
    }

    pub fn set(&self, id: TextureId) -> Option<vk::DescriptorSet> {
        self.all.get(&id).map(|t| t.set)
    }

    pub fn bytes(&self) -> u64 {
        self.all.values().map(|t| t.place.1).sum()
    }

    pub fn check(&self, t: &Texture) -> R<()> {
        let per = if t.format == PixelFormat::A8 { 1 } else { 4 };
        if t.w == 0 || t.h == 0 || t.w.max(t.h) > self.max {
            return Err(format!("this GPU takes 1 to {} pixels each way", self.max));
        }
        if t.pixels.len() as u64 != t.w as u64 * t.h as u64 * per {
            return Err(format!("{} bytes are not the right amount", t.pixels.len()));
        }
        Ok(())
    }

    /// `block` holds the pixels until the next frame copies them.
    pub unsafe fn add(&mut self, d: &ash::Device, types: &[vk::MemoryType], layout: vk::DescriptorSetLayout, sampler: vk::Sampler, id: TextureId, t: &Texture, block: Block) -> R<()> {
        let format = if t.format == PixelFormat::A8 { vk::Format::R8_UNORM } else { vk::Format::R8G8B8A8_UNORM };
        let levels = if t.mips { 32 - t.w.max(t.h).leading_zeros() } else { 1 };
        use vk::ImageUsageFlags as U;
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D { width: t.w, height: t.h, depth: 1 })
            .mip_levels(levels)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .usage(U::SAMPLED | U::TRANSFER_DST | if levels > 1 { U::TRANSFER_SRC } else { U::empty() });
        unsafe {
            if self.sets.is_empty() {
                self.more_sets(d, layout)?;
            }
            let image = d.create_image(&info, None).map_err(e("image"))?;
            let made = self.memory(d, types, d.get_image_memory_requirements(image)).and_then(|(heap, place)| {
                d.bind_image_memory(image, self.heaps[heap].memory, place.0).map_err(e("image memory"))?;
                let range = vk::ImageSubresourceRange { level_count: levels, ..COLOR };
                let info = vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(range);
                Ok((heap, place, d.create_image_view(&info, None).map_err(e("image view"))?))
            });
            let (heap, place, view) = match made {
                Ok(m) => m,
                Err(r) => {
                    d.destroy_image(image, None);
                    return Err(r);
                }
            };
            let set = self.sets.pop().unwrap();
            let info = [vk::DescriptorImageInfo { sampler, image_view: view, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }];
            let w = vk::WriteDescriptorSet::default().dst_set(set).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).image_info(&info);
            d.update_descriptor_sets(&[w], &[]);
            self.all.insert(id, Tex { image, view, set, heap, place });
            self.waiting.push(Upload { id, block, size: (t.w, t.h), levels });
        }
        Ok(())
    }

    unsafe fn memory(&mut self, d: &ash::Device, types: &[vk::MemoryType], req: vk::MemoryRequirements) -> R<(usize, (u64, u64))> {
        let size = req.size.next_multiple_of(req.alignment);
        for (i, h) in self.heaps.iter_mut().enumerate().filter(|(_, h)| h.free.size > 0 && req.memory_type_bits >> h.ty & 1 == 1) {
            if let Some(start) = h.free.take(size, req.alignment) {
                return Ok((i, (start, size)));
            }
        }
        let ty = types.iter().enumerate()
            .position(|(i, t)| req.memory_type_bits >> i & 1 == 1 && t.property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL))
            .ok_or("no memory for images")? as u32;
        let heap = (4 << 20 << self.heaps.len().min(3)).max(size * 2);
        let bytes = if size > HEAP / 4 { size } else { heap };
        let info = vk::MemoryAllocateInfo::default().allocation_size(bytes).memory_type_index(ty);
        let memory = unsafe { d.allocate_memory(&info, None).map_err(e("image memory"))? };
        let mut new = Heap { memory, ty, free: Free::new(bytes) };
        new.free.take(size, 1);
        let i = self.heaps.iter().position(|h| h.free.size == 0).unwrap_or(self.heaps.len());
        if i == self.heaps.len() { self.heaps.push(new) } else { self.heaps[i] = new }
        Ok((i, (0, size)))
    }

    /// Takes a texture out. The second part is its pixels, if they were never copied.
    pub fn remove(&mut self, id: TextureId) -> (Option<Tex>, Option<Block>) {
        let waiting = self.waiting.iter().position(|w| w.id == id).map(|i| self.waiting.remove(i).block);
        (self.all.remove(&id), waiting)
    }

    pub unsafe fn free(&mut self, d: &ash::Device, t: Tex) {
        unsafe {
            d.destroy_image_view(t.view, None);
            d.destroy_image(t.image, None);
        }
        self.sets.push(t.set);
        let h = &mut self.heaps[t.heap];
        h.free.give(t.place.0, t.place.1);
        if h.free.is_whole() {
            unsafe { d.free_memory(h.memory, None) };
            h.free = Free::default();
        }
    }

    unsafe fn more_sets(&mut self, d: &ash::Device, layout: vk::DescriptorSetLayout) -> R<()> {
        const N: u32 = 64;
        let sizes = [vk::DescriptorPoolSize { ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER, descriptor_count: N }];
        let (pool, layouts) = (vk::DescriptorPoolCreateInfo::default().max_sets(N).pool_sizes(&sizes), [layout; N as usize]);
        unsafe {
            self.pools.push(d.create_descriptor_pool(&pool, None).map_err(e("descriptor pool"))?);
            let info = vk::DescriptorSetAllocateInfo::default().descriptor_pool(*self.pools.last().unwrap()).set_layouts(&layouts);
            self.sets = d.allocate_descriptor_sets(&info).map_err(e("descriptor sets"))?;
        }
        Ok(())
    }

    /// When nothing is drawn any more.
    pub unsafe fn end(&mut self, d: &ash::Device) {
        unsafe {
            for (_, t) in self.all.drain() {
                d.destroy_image_view(t.view, None);
                d.destroy_image(t.image, None);
            }
            self.heaps.drain(..).filter(|h| h.free.size > 0).for_each(|h| d.free_memory(h.memory, None));
            self.pools.drain(..).for_each(|p| d.destroy_descriptor_pool(p, None));
        }
    }

    /// Copies what came in since the last frame. Returns memory to free once the frame is done.
    pub unsafe fn record(&mut self, d: &ash::Device, cmd: vk::CommandBuffer, chunks: &[Chunk]) -> Vec<Block> {
        use vk::ImageLayout as L;
        let mut done = vec![];
        for u in std::mem::take(&mut self.waiting) {
            let image = self.all[&u.id].image;
            let (n, range) = (u.levels, |base, count| vk::ImageSubresourceRange { base_mip_level: base, level_count: count, ..COLOR });
            let layer = |mip_level| vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level, base_array_layer: 0, layer_count: 1 };
            let end = |l: u32| [vk::Offset3D::default(), vk::Offset3D { x: (u.size.0 >> l).max(1) as i32, y: (u.size.1 >> l).max(1) as i32, z: 1 }];
            unsafe {
                barrier_part(d, cmd, image, L::UNDEFINED, L::TRANSFER_DST_OPTIMAL, range(0, n));
                let copy = [vk::BufferImageCopy {
                    buffer_offset: u.block.offset,
                    image_subresource: layer(0),
                    image_extent: vk::Extent3D { width: u.size.0, height: u.size.1, depth: 1 },
                    ..Default::default()
                }];
                d.cmd_copy_buffer_to_image(cmd, chunks[u.block.chunk as usize].buffer, image, L::TRANSFER_DST_OPTIMAL, &copy);
                for l in 1..n {
                    barrier_part(d, cmd, image, L::TRANSFER_DST_OPTIMAL, L::TRANSFER_SRC_OPTIMAL, range(l - 1, 1));
                    let blit = [vk::ImageBlit { src_subresource: layer(l - 1), src_offsets: end(l - 1), dst_subresource: layer(l), dst_offsets: end(l) }];
                    d.cmd_blit_image(cmd, image, L::TRANSFER_SRC_OPTIMAL, image, L::TRANSFER_DST_OPTIMAL, &blit, vk::Filter::LINEAR);
                }
            }
            if n > 1 {
                barrier_part(d, cmd, image, L::TRANSFER_SRC_OPTIMAL, L::SHADER_READ_ONLY_OPTIMAL, range(0, n - 1));
            }
            barrier_part(d, cmd, image, L::TRANSFER_DST_OPTIMAL, L::SHADER_READ_ONLY_OPTIMAL, range(n - 1, 1));
            done.push(u.block);
        }
        done
    }
}
