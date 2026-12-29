//! Implementación del contrato custom de wgpu 30. Las operaciones que no
//! tienen representación en WasOS dejan un error consultable en Gateway.
#![allow(unused_variables)]
use super::*;
use wgpu::{Blas, Tlas};

impl DeviceInterface for Context {
    fn features(&self) -> wgpu::Features {
        wgpu::Features::empty()
    }
    fn limits(&self) -> wgpu::Limits {
        self.limits_for_guest()
    }
    fn adapter_info(&self) -> wgpu::AdapterInfo {
        wgpu::AdapterInfo::new(wgpu::DeviceType::Other, wgpu::Backend::Noop)
    }
    fn create_shader_module(
        &self,
        desc: wgpu::ShaderModuleDescriptor<'_>,
        shader_bound_checks: wgpu::ShaderRuntimeChecks,
    ) -> DispatchShaderModule {
        let text = match desc.source {
            wgpu::ShaderSource::Wgsl(t) if t.len() <= 65536 => t.into_owned(),
            _ => {
                self.reject();
                String::new()
            }
        };
        DispatchShaderModule::custom(Shader(text))
    }
    unsafe fn create_shader_module_passthrough(
        &self,
        desc: &wgpu::ShaderModuleDescriptorPassthrough<'_>,
    ) -> DispatchShaderModule {
        self.reject();
        DispatchShaderModule::custom(Shader(String::new()))
    }
    fn create_bind_group_layout(
        &self,
        desc: &wgpu::BindGroupLayoutDescriptor<'_>,
    ) -> DispatchBindGroupLayout {
        if desc.entries.is_empty() || desc.entries.len() > 8 {
            self.reject();
            return DispatchBindGroupLayout::custom(Rejected);
        }
        DispatchBindGroupLayout::custom(BindGroupLayout {
            _entry_count: desc.entries.len(),
        })
    }
    fn create_bind_group(&self, desc: &wgpu::BindGroupDescriptor<'_>) -> DispatchBindGroup {
        DispatchBindGroup::custom(self.bind_group(desc))
    }
    fn create_pipeline_layout(
        &self,
        desc: &wgpu::PipelineLayoutDescriptor<'_>,
    ) -> DispatchPipelineLayout {
        if desc.bind_group_layouts.len() > 2 || desc.immediate_size != 0 {
            self.reject();
            return DispatchPipelineLayout::custom(Rejected);
        }
        for l in desc.bind_group_layouts {
            if l.is_none_or(|b| b.as_custom::<BindGroupLayout>().is_none()) {
                self.reject();
                return DispatchPipelineLayout::custom(Rejected);
            }
        }
        DispatchPipelineLayout::custom(PipelineLayout {
            group_count: desc.bind_group_layouts.len(),
        })
    }
    fn create_render_pipeline(
        &self,
        desc: &wgpu::RenderPipelineDescriptor<'_>,
    ) -> DispatchRenderPipeline {
        DispatchRenderPipeline::custom(self.pipeline(desc))
    }
    fn create_mesh_pipeline(
        &self,
        desc: &wgpu::MeshPipelineDescriptor<'_>,
    ) -> DispatchRenderPipeline {
        self.reject();
        DispatchRenderPipeline::custom(Pipeline::Invalid)
    }
    fn create_compute_pipeline(
        &self,
        desc: &wgpu::ComputePipelineDescriptor<'_>,
    ) -> DispatchComputePipeline {
        self.reject();
        DispatchComputePipeline::custom(Rejected)
    }
    unsafe fn create_pipeline_cache(
        &self,
        desc: &wgpu::PipelineCacheDescriptor<'_>,
    ) -> DispatchPipelineCache {
        self.reject();
        DispatchPipelineCache::custom(Rejected)
    }
    fn create_buffer(&self, desc: &wgpu::BufferDescriptor<'_>) -> DispatchBuffer {
        DispatchBuffer::custom(self.buffer(desc))
    }
    fn create_texture(&self, desc: &wgpu::TextureDescriptor<'_>) -> DispatchTexture {
        DispatchTexture::custom(self.texture(desc))
    }
    fn create_external_texture(
        &self,
        desc: &wgpu::ExternalTextureDescriptor<'_>,
        planes: &[&wgpu::TextureView],
    ) -> DispatchExternalTexture {
        self.reject();
        DispatchExternalTexture::custom(Rejected)
    }
    fn create_blas(
        &self,
        desc: &wgpu::CreateBlasDescriptor<'_>,
        sizes: wgpu::BlasGeometrySizeDescriptors,
    ) -> (Option<u64>, DispatchBlas) {
        self.reject();
        (None, DispatchBlas::custom(Rejected))
    }
    fn create_tlas(&self, desc: &wgpu::CreateTlasDescriptor<'_>) -> DispatchTlas {
        self.reject();
        DispatchTlas::custom(Rejected)
    }
    fn create_sampler(&self, desc: &wgpu::SamplerDescriptor<'_>) -> DispatchSampler {
        if desc.compare.is_some() || desc.anisotropy_clamp != 1 {
            self.reject();
        }
        DispatchSampler::custom(Rejected)
    }
    fn create_query_set(&self, desc: &wgpu::QuerySetDescriptor<'_>) -> DispatchQuerySet {
        self.reject();
        DispatchQuerySet::custom(Rejected)
    }
    fn create_command_encoder(
        &self,
        desc: &wgpu::CommandEncoderDescriptor<'_>,
    ) -> DispatchCommandEncoder {
        DispatchCommandEncoder::custom(Encoder {
            ctx: self.clone(),
            batch: Default::default(),
        })
    }
    fn create_render_bundle_encoder(
        &self,
        desc: &wgpu::RenderBundleEncoderDescriptor<'_>,
    ) -> DispatchRenderBundleEncoder {
        self.reject();
        DispatchRenderBundleEncoder::custom(Rejected)
    }
    fn set_device_lost_callback(&self, device_lost_callback: BoxDeviceLostCallback) {
        *self.0.lost.0.lock().unwrap() = Some(device_lost_callback);
        if self.is_lost() {
            self.lose(wgpu::DeviceLostReason::Unknown)
        }
    }
    fn on_uncaptured_error(&self, handler: Arc<dyn wgpu::UncapturedErrorHandler>) {
        *self.0.uncaptured.0.lock().unwrap() = Some(handler);
    }
    fn push_error_scope(&self, filter: wgpu::ErrorFilter) -> u32 {
        let id = self.0.next_scope_id.fetch_add(1, Ordering::Relaxed);
        self.0.error_scopes.lock().unwrap().push(ErrorScope {
            id,
            filter,
            captured: None,
        });
        id
    }
    fn pop_error_scope(&self, index: u32) -> Pin<Box<dyn PopErrorScopeFuture>> {
        let mut scopes = self.0.error_scopes.lock().unwrap();
        let err = if let Some(pos) = scopes.iter().rposition(|s| s.id == index) {
            scopes.remove(pos).captured
        } else {
            None
        };
        Box::pin(std::future::ready(err))
    }
    unsafe fn start_graphics_debugger_capture(&self) {
        self.reject();
    }
    unsafe fn stop_graphics_debugger_capture(&self) {
        self.reject();
    }
    fn poll(&self, poll_type: wgt::PollType<u64>) -> Result<wgpu::PollStatus, wgpu::PollError> {
        Ok(wgpu::PollStatus::Poll)
    }
    fn get_internal_counters(&self) -> wgpu::InternalCounters {
        Default::default()
    }
    fn generate_allocator_report(&self) -> Option<wgpu::AllocatorReport> {
        None
    }
    fn destroy(&self) {
        self.lose(wgpu::DeviceLostReason::Destroyed)
    }
}
impl QueueInterface for Context {
    fn write_buffer(&self, buffer: &DispatchBuffer, offset: wgpu::BufferAddress, data: &[u8]) {
        if let Some(b) = buffer
            .as_custom::<Buffer>()
            .filter(|b| b.usage.contains(wgpu::BufferUsages::COPY_DST))
        {
            b.write(offset, data)
        } else {
            self.reject()
        }
    }
    fn create_staging_buffer(&self, size: wgpu::BufferSize) -> Option<DispatchQueueWriteBuffer> {
        if size.get() > u64::from(self.0.profile.buffer_bytes) {
            self.fail(Error::Quota);
            return None;
        }
        Some(DispatchQueueWriteBuffer::custom(Staging {
            bytes: vec![0; size.get() as usize],
            dest: None,
        }))
    }
    fn validate_write_buffer(
        &self,
        buffer: &DispatchBuffer,
        offset: wgpu::BufferAddress,
        size: wgpu::BufferSize,
    ) -> Option<()> {
        buffer
            .as_custom::<Buffer>()
            .filter(|b| {
                b.usage.contains(wgpu::BufferUsages::COPY_DST)
                    && offset
                        .checked_add(size.get())
                        .is_some_and(|end| end <= b.size)
            })
            .map(|_| ())
    }
    fn write_staging_buffer(
        &self,
        buffer: &DispatchBuffer,
        offset: wgpu::BufferAddress,
        staging_buffer: &DispatchQueueWriteBuffer,
    ) {
        if let Some(s) = staging_buffer.as_custom::<Staging>() {
            self.write_buffer(buffer, offset, &s.bytes)
        } else {
            self.reject()
        }
    }
    fn write_texture(
        &self,
        texture: wgpu::TexelCopyTextureInfo<'_>,
        data: &[u8],
        data_layout: wgpu::TexelCopyBufferLayout,
        size: wgpu::Extent3d,
    ) {
        self.upload_texture(texture, data, data_layout, size)
    }
    fn submit(&self, command_buffers: &mut dyn Iterator<Item = DispatchCommandBuffer>) -> u64 {
        self.submit_batch(command_buffers)
    }
    fn get_timestamp_period(&self) -> f32 {
        0.0
    }
    fn on_submitted_work_done(&self, callback: BoxSubmittedWorkDoneCallback) {
        self.reject();
    }
    fn compact_blas(&self, blas: &DispatchBlas) -> (Option<u64>, DispatchBlas) {
        self.reject();
        (None, DispatchBlas::custom(Rejected))
    }
    fn present(&self, detail: &DispatchSurfaceOutputDetail) {
        self.reject();
    }
}
impl ShaderModuleInterface for Shader {
    fn get_compilation_info(&self) -> Pin<Box<dyn ShaderCompilationInfoFuture>> {
        Box::pin(std::future::ready(wgpu::CompilationInfo {
            messages: vec![],
        }))
    }
}
impl BufferInterface for Buffer {
    fn map_async(
        &self,
        mode: wgpu::MapMode,
        range: Range<wgpu::BufferAddress>,
        callback: BufferMapCallback,
    ) {
        self.ctx.reject();
        callback(Err(wgpu::BufferAsyncError))
    }
    fn get_mapped_range(
        &self,
        sub_range: Range<wgpu::BufferAddress>,
    ) -> Result<DispatchBufferMappedRange, wgpu::MapRangeError> {
        let valid = sub_range.start <= sub_range.end
            && sub_range.end <= self.size
            && self.size <= u64::from(self.ctx.0.profile.buffer_bytes);
        if !valid {
            self.ctx.reject();
        }
        Ok(DispatchBufferMappedRange::custom(Staging {
            bytes: vec![
                0;
                if valid {
                    (sub_range.end - sub_range.start) as usize
                } else {
                    0
                }
            ],
            dest: valid.then(|| (self.clone(), sub_range.start)),
        }))
    }
    fn unmap(&self) {}
    fn destroy(&self) {
        self.res.release()
    }
}
impl TextureInterface for Texture {
    fn create_view(&self, desc: &wgpu::TextureViewDescriptor<'_>) -> DispatchTextureView {
        DispatchTextureView::custom(self.clone())
    }
    fn destroy(&self) {
        match &self.kind {
            TextureKind::Image(im) => im.res.release(),
            TextureKind::ReadOnlyExternal { .. } => self.ctx.reject(),
            TextureKind::Surface => {}
        }
    }
}
impl RenderPipelineInterface for Pipeline {
    fn get_bind_group_layout(&self, index: u32) -> DispatchBindGroupLayout {
        DispatchBindGroupLayout::custom(Rejected)
    }
}
impl CommandEncoderInterface for Encoder {
    fn copy_buffer_to_buffer(
        &self,
        source: &DispatchBuffer,
        source_offset: wgpu::BufferAddress,
        destination: &DispatchBuffer,
        destination_offset: wgpu::BufferAddress,
        copy_size: Option<wgpu::BufferAddress>,
    ) {
        self.ctx.reject();
    }
    fn copy_buffer_to_texture(
        &self,
        source: wgpu::TexelCopyBufferInfo<'_>,
        destination: wgpu::TexelCopyTextureInfo<'_>,
        copy_size: wgpu::Extent3d,
    ) {
        self.ctx.reject();
    }
    fn copy_texture_to_buffer(
        &self,
        source: wgpu::TexelCopyTextureInfo<'_>,
        destination: wgpu::TexelCopyBufferInfo<'_>,
        copy_size: wgpu::Extent3d,
    ) {
        self.ctx.reject();
    }
    fn copy_texture_to_texture(
        &self,
        source: wgpu::TexelCopyTextureInfo<'_>,
        destination: wgpu::TexelCopyTextureInfo<'_>,
        copy_size: wgpu::Extent3d,
    ) {
        self.ctx.reject();
    }
    fn begin_compute_pass(&self, desc: &wgpu::ComputePassDescriptor<'_>) -> DispatchComputePass {
        self.ctx.reject();
        DispatchComputePass::custom(Rejected)
    }
    fn begin_render_pass(&self, desc: &wgpu::RenderPassDescriptor<'_>) -> DispatchRenderPass {
        DispatchRenderPass::custom(self.render(desc))
    }
    fn finish(&mut self) -> DispatchCommandBuffer {
        DispatchCommandBuffer::custom(self.clone())
    }
    fn clear_texture(
        &self,
        texture: &DispatchTexture,
        subresource_range: &wgpu::ImageSubresourceRange,
    ) {
        self.ctx.reject();
    }
    fn clear_buffer(
        &self,
        buffer: &DispatchBuffer,
        offset: wgpu::BufferAddress,
        size: Option<wgpu::BufferAddress>,
    ) {
        self.ctx.reject();
    }
    fn insert_debug_marker(&self, label: &str) {}
    fn push_debug_group(&self, label: &str) {}
    fn pop_debug_group(&self) {}
    fn write_timestamp(&self, query_set: &DispatchQuerySet, query_index: u32) {
        self.ctx.reject();
    }
    fn resolve_query_set(
        &self,
        query_set: &DispatchQuerySet,
        first_query: u32,
        query_count: u32,
        destination: &DispatchBuffer,
        destination_offset: wgpu::BufferAddress,
    ) {
        self.ctx.reject();
    }
    fn mark_acceleration_structures_built<'a>(
        &self,
        blas: &mut dyn Iterator<Item = &'a Blas>,
        tlas: &mut dyn Iterator<Item = &'a Tlas>,
    ) {
        self.ctx.reject();
    }
    fn build_acceleration_structures<'a>(
        &self,
        blas: &mut dyn Iterator<Item = &'a wgpu::BlasBuildEntry<'a>>,
        tlas: &mut dyn Iterator<Item = &'a wgpu::Tlas>,
    ) {
        self.ctx.reject();
    }
    fn transition_resources<'a>(
        &mut self,
        buffer_transitions: &mut dyn Iterator<Item = wgt::BufferTransition<&'a DispatchBuffer>>,
        texture_transitions: &mut dyn Iterator<Item = wgt::TextureTransition<&'a DispatchTexture>>,
    ) {
        self.ctx.reject();
    }
}
impl RenderPassInterface for Pass {
    fn set_pipeline(&mut self, pipeline: &DispatchRenderPipeline) {
        self.pipeline(pipeline)
    }
    fn set_bind_group(
        &mut self,
        index: u32,
        bind_group: Option<&DispatchBindGroup>,
        offsets: &[wgpu::DynamicOffset],
    ) {
        if !offsets.is_empty() {
            self.encoder.ctx.reject();
            return;
        }
        self.bind_group(index, bind_group)
    }
    fn set_index_buffer(
        &mut self,
        buffer: &DispatchBuffer,
        index_format: wgpu::IndexFormat,
        offset: wgpu::BufferAddress,
        size: Option<wgpu::BufferSize>,
    ) {
        self.index_buffer(buffer, index_format, offset, size)
    }
    fn set_vertex_buffer(
        &mut self,
        slot: u32,
        buffer: Option<&DispatchBuffer>,
        offset: wgpu::BufferAddress,
        size: Option<wgpu::BufferSize>,
    ) {
        self.vertex(slot, buffer, offset, size)
    }
    fn set_immediates(&mut self, offset: u32, data: &[u8]) {
        self.encoder.ctx.reject();
    }
    fn set_blend_constant(&mut self, color: wgpu::Color) {
        self.encoder.ctx.reject();
    }
    fn set_scissor_rect(&mut self, x: u32, y: u32, width: u32, height: u32) {
        self.encoder
            .emit(|b| b.set_scissor_rect(x, y, width, height))
    }
    fn set_viewport(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        min_depth: f32,
        max_depth: f32,
    ) {
        self.encoder
            .emit(|b| b.set_viewport(x, y, width, height, min_depth, max_depth))
    }
    fn set_stencil_reference(&mut self, reference: u32) {
        self.encoder.ctx.reject();
    }
    fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        self.geometry(vertices, instances, false)
    }
    fn draw_indexed(&mut self, indices: Range<u32>, base_vertex: i32, instances: Range<u32>) {
        if base_vertex != 0 {
            self.encoder.ctx.reject();
            return;
        }
        self.geometry(indices, instances, true)
    }
    fn draw_mesh_tasks(&mut self, group_count_x: u32, group_count_y: u32, group_count_z: u32) {
        self.encoder.ctx.reject();
    }
    fn draw_indirect(
        &mut self,
        indirect_buffer: &DispatchBuffer,
        indirect_offset: wgpu::BufferAddress,
    ) {
        self.encoder.ctx.reject();
    }
    fn draw_indexed_indirect(
        &mut self,
        indirect_buffer: &DispatchBuffer,
        indirect_offset: wgpu::BufferAddress,
    ) {
        self.encoder.ctx.reject();
    }
    fn draw_mesh_tasks_indirect(
        &mut self,
        indirect_buffer: &DispatchBuffer,
        indirect_offset: wgpu::BufferAddress,
    ) {
        self.encoder.ctx.reject();
    }
    fn multi_draw_indirect(
        &mut self,
        indirect_buffer: &DispatchBuffer,
        indirect_offset: wgpu::BufferAddress,
        count: u32,
    ) {
        self.encoder.ctx.reject();
    }
    fn multi_draw_indexed_indirect(
        &mut self,
        indirect_buffer: &DispatchBuffer,
        indirect_offset: wgpu::BufferAddress,
        count: u32,
    ) {
        self.encoder.ctx.reject();
    }
    fn multi_draw_indirect_count(
        &mut self,
        indirect_buffer: &DispatchBuffer,
        indirect_offset: wgpu::BufferAddress,
        count_buffer: &DispatchBuffer,
        count_buffer_offset: wgpu::BufferAddress,
        max_count: u32,
    ) {
        self.encoder.ctx.reject();
    }
    fn multi_draw_mesh_tasks_indirect(
        &mut self,
        indirect_buffer: &DispatchBuffer,
        indirect_offset: wgpu::BufferAddress,
        count: u32,
    ) {
        self.encoder.ctx.reject();
    }
    fn multi_draw_indexed_indirect_count(
        &mut self,
        indirect_buffer: &DispatchBuffer,
        indirect_offset: wgpu::BufferAddress,
        count_buffer: &DispatchBuffer,
        count_buffer_offset: wgpu::BufferAddress,
        max_count: u32,
    ) {
        self.encoder.ctx.reject();
    }
    fn multi_draw_mesh_tasks_indirect_count(
        &mut self,
        indirect_buffer: &DispatchBuffer,
        indirect_offset: wgpu::BufferAddress,
        count_buffer: &DispatchBuffer,
        count_buffer_offset: wgpu::BufferAddress,
        max_count: u32,
    ) {
        self.encoder.ctx.reject();
    }
    fn insert_debug_marker(&mut self, label: &str) {}
    fn push_debug_group(&mut self, group_label: &str) {}
    fn pop_debug_group(&mut self) {}
    fn write_timestamp(&mut self, query_set: &DispatchQuerySet, query_index: u32) {
        self.encoder.ctx.reject();
    }
    fn begin_occlusion_query(&mut self, query_index: u32) {
        self.encoder.ctx.reject();
    }
    fn end_occlusion_query(&mut self) {
        self.encoder.ctx.reject();
    }
    fn begin_pipeline_statistics_query(&mut self, query_set: &DispatchQuerySet, query_index: u32) {
        self.encoder.ctx.reject();
    }
    fn end_pipeline_statistics_query(&mut self) {
        self.encoder.ctx.reject();
    }
    fn execute_bundles(&mut self, render_bundles: &mut dyn Iterator<Item = &DispatchRenderBundle>) {
        self.encoder.ctx.reject();
    }
}
impl QueueWriteBufferInterface for Staging {
    fn len(&self) -> usize {
        self.bytes.len()
    }
    unsafe fn write_slice(&mut self) -> WriteOnly<'_, [u8]> {
        WriteOnly::from_mut(self.bytes.as_mut_slice())
    }
}
impl BufferMappedRangeInterface for Staging {
    fn len(&self) -> usize {
        self.bytes.len()
    }
    unsafe fn read_slice(&self) -> &[u8] {
        &self.bytes
    }
    unsafe fn write_slice(&mut self) -> WriteOnly<'_, [u8]> {
        WriteOnly::from_mut(self.bytes.as_mut_slice())
    }
}
impl ExternalTextureInterface for Rejected {
    fn destroy(&self) {}
}
impl BlasInterface for Rejected {
    fn prepare_compact_async(&self, callback: BlasCompactCallback) {}
    fn ready_for_compaction(&self) -> bool {
        false
    }
}
impl QuerySetInterface for Rejected {
    fn destroy(&self) {}
}
impl ComputePipelineInterface for Rejected {
    fn get_bind_group_layout(&self, index: u32) -> DispatchBindGroupLayout {
        DispatchBindGroupLayout::custom(Rejected)
    }
}
impl PipelineCacheInterface for Rejected {
    fn get_data(&self) -> Option<Vec<u8>> {
        None
    }
}
impl ComputePassInterface for Rejected {
    fn set_pipeline(&mut self, pipeline: &DispatchComputePipeline) {}
    fn set_bind_group(
        &mut self,
        index: u32,
        bind_group: Option<&DispatchBindGroup>,
        offsets: &[wgpu::DynamicOffset],
    ) {
    }
    fn set_immediates(&mut self, offset: u32, data: &[u8]) {}
    fn insert_debug_marker(&mut self, label: &str) {}
    fn push_debug_group(&mut self, group_label: &str) {}
    fn pop_debug_group(&mut self) {}
    fn write_timestamp(&mut self, query_set: &DispatchQuerySet, query_index: u32) {}
    fn begin_pipeline_statistics_query(&mut self, query_set: &DispatchQuerySet, query_index: u32) {}
    fn end_pipeline_statistics_query(&mut self) {}
    fn dispatch_workgroups(&mut self, x: u32, y: u32, z: u32) {}
    fn dispatch_workgroups_indirect(
        &mut self,
        indirect_buffer: &DispatchBuffer,
        indirect_offset: wgpu::BufferAddress,
    ) {
    }
    fn transition_resources<'a>(
        &mut self,
        buffer_transitions: &mut dyn Iterator<Item = wgt::BufferTransition<&'a DispatchBuffer>>,
        texture_transitions: &mut dyn Iterator<
            Item = wgt::TextureTransition<&'a DispatchTextureView>,
        >,
    ) {
    }
}
impl RenderBundleEncoderInterface for Rejected {
    fn set_pipeline(&mut self, pipeline: &DispatchRenderPipeline) {}
    fn set_bind_group(
        &mut self,
        index: u32,
        bind_group: Option<&DispatchBindGroup>,
        offsets: &[wgpu::DynamicOffset],
    ) {
    }
    fn set_index_buffer(
        &mut self,
        buffer: &DispatchBuffer,
        index_format: wgpu::IndexFormat,
        offset: wgpu::BufferAddress,
        size: Option<wgpu::BufferSize>,
    ) {
    }
    fn set_vertex_buffer(
        &mut self,
        slot: u32,
        buffer: Option<&DispatchBuffer>,
        offset: wgpu::BufferAddress,
        size: Option<wgpu::BufferSize>,
    ) {
    }
    fn set_immediates(&mut self, offset: u32, data: &[u8]) {}
    fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {}
    fn draw_indexed(&mut self, indices: Range<u32>, base_vertex: i32, instances: Range<u32>) {}
    fn draw_indirect(
        &mut self,
        indirect_buffer: &DispatchBuffer,
        indirect_offset: wgpu::BufferAddress,
    ) {
    }
    fn draw_indexed_indirect(
        &mut self,
        indirect_buffer: &DispatchBuffer,
        indirect_offset: wgpu::BufferAddress,
    ) {
    }
    fn finish(self, desc: &wgpu::RenderBundleDescriptor<'_>) -> DispatchRenderBundle
    where
        Self: Sized,
    {
        DispatchRenderBundle::custom(Rejected)
    }
    fn finish_boxed(
        self: Box<Self>,
        desc: &wgpu::RenderBundleDescriptor<'_>,
    ) -> DispatchRenderBundle {
        DispatchRenderBundle::custom(Rejected)
    }
}
