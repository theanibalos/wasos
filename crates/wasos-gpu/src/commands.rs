//! Codificación del stream de comandos `GpuCommand` (cómputo, offscreen y pase principal).

use crate::GpuDeviceState;
use wasos_protocol::GpuCommand;

const MAX_OFFSCREEN_DEPTH_CACHE_ENTRIES: usize = 4;

fn ensure_fallback_depth_entry(state: &mut GpuDeviceState, width: u32, height: u32) {
    let key = (width, height);
    if state.offscreen_depth_cache.contains_key(&key) {
        return;
    }
    if state.offscreen_depth_cache.len() >= MAX_OFFSCREEN_DEPTH_CACHE_ENTRIES {
        state.offscreen_depth_cache.clear();
    }
    let tex = state.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wasos-offscreen-auto-depth"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        texture_binding_view_dimension: None,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    state.offscreen_depth_cache.insert(key, (tex, view));
}

fn encode_render_pass_body<'a>(
    state: &'a GpuDeviceState,
    pass: &mut wgpu::RenderPass<'a>,
    target_width: u32,
    target_height: u32,
    cmds: &[GpuCommand],
    idx: &mut usize,
    stop_on_pass_boundary: bool,
) -> Option<wgpu::Color> {
    let mut bound_pipeline = false;
    let mut scissor_empty = false;
    while *idx < cmds.len() {
        let cmd = cmds[*idx];
        match cmd {
            GpuCommand::BeginComputePass
            | GpuCommand::BeginRenderPassOffscreen { .. }
            | GpuCommand::EndRenderPass => {
                if stop_on_pass_boundary {
                    return None;
                }
                *idx += 1;
                return None;
            }
            GpuCommand::Clear { r, g, b, a } => {
                *idx += 1;
                return Some(wgpu::Color {
                    r: r as f64,
                    g: g as f64,
                    b: b as f64,
                    a: a as f64,
                });
            }
            GpuCommand::SetPipeline(h) => {
                *idx += 1;
                if let Some(pl) = state.pipelines.get(&h.0) {
                    pass.set_pipeline(&pl.pipeline);
                    if let Some(t) = &pl.textures {
                        let tex_group = u32::from(t.with_uniform);
                        pass.set_bind_group(tex_group, &t.group, &[]);
                    }
                    bound_pipeline = true;
                }
            }
            GpuCommand::SetVertexBuffer { slot, buffer } => {
                *idx += 1;
                if let Some(buf) = state.buffers.get(&buffer.0) {
                    pass.set_vertex_buffer(slot, buf.buffer.slice(..));
                }
            }
            GpuCommand::SetUniformBuffer { binding, buffer } => {
                *idx += 1;
                if let Some(bg) = state
                    .buffers
                    .get(&buffer.0)
                    .and_then(|b| b.uniform_bind_group.as_ref())
                {
                    pass.set_bind_group(binding, bg, &[]);
                }
            }
            GpuCommand::SetBindGroup { group, bind_group } => {
                *idx += 1;
                if let Some(bg) = state.bind_groups.get(&bind_group.0) {
                    pass.set_bind_group(group, &bg.group, &[]);
                }
            }
            GpuCommand::SetIndexBuffer { buffer } => {
                *idx += 1;
                if let Some(buf) = state.buffers.get(&buffer.0) {
                    pass.set_index_buffer(buf.buffer.slice(..), wgpu::IndexFormat::Uint32);
                }
            }
            GpuCommand::Draw {
                vertex_count,
                first_vertex,
                first_instance,
                instance_count,
            } => {
                *idx += 1;
                if bound_pipeline && !scissor_empty {
                    pass.draw(
                        first_vertex..(first_vertex + vertex_count),
                        first_instance..first_instance + instance_count,
                    );
                }
            }
            GpuCommand::DrawIndexed {
                index_count,
                first_index,
                first_instance,
                instance_count,
            } => {
                *idx += 1;
                if bound_pipeline && !scissor_empty {
                    pass.draw_indexed(
                        first_index..(first_index + index_count),
                        0,
                        first_instance..first_instance + instance_count,
                    );
                }
            }
            GpuCommand::SetViewport {
                x,
                y,
                width,
                height,
                min_depth,
                max_depth,
            } => {
                *idx += 1;
                let max_w = target_width as f32;
                let max_h = target_height as f32;
                if x < max_w && y < max_h && width > 0.0 && height > 0.0 {
                    let rw = width.min(max_w - x);
                    let rh = height.min(max_h - y);
                    pass.set_viewport(x, y, rw, rh, min_depth, max_depth);
                }
            }
            GpuCommand::SetScissorRect {
                x,
                y,
                width,
                height,
            } => {
                *idx += 1;
                if x >= target_width || y >= target_height || width == 0 || height == 0 {
                    scissor_empty = true;
                } else {
                    let rw = width.min(target_width - x);
                    let rh = height.min(target_height - y);
                    pass.set_scissor_rect(x, y, rw, rh);
                    scissor_empty = false;
                }
            }
            GpuCommand::SetComputePipeline(_)
            | GpuCommand::DispatchWorkgroups { .. }
            | GpuCommand::EndComputePass => {
                *idx += 1;
            }
        }
    }
    None
}

fn encode_compute_pass(
    state: &GpuDeviceState,
    encoder: &mut wgpu::CommandEncoder,
    cmds: &[GpuCommand],
    idx: &mut usize,
) {
    debug_assert!(matches!(cmds[*idx], GpuCommand::BeginComputePass));
    *idx += 1;
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("wasos-guest-compute"),
        timestamp_writes: None,
    });
    let mut bound_compute = false;
    while *idx < cmds.len() {
        let cmd = cmds[*idx];
        *idx += 1;
        match cmd {
            GpuCommand::EndComputePass => break,
            GpuCommand::SetComputePipeline(h) => {
                if let Some(cp) = state.compute_pipelines.get(&h.0) {
                    pass.set_pipeline(&cp.pipeline);
                    bound_compute = true;
                }
            }
            GpuCommand::SetBindGroup { group, bind_group } => {
                if let Some(bg) = state.bind_groups.get(&bind_group.0) {
                    pass.set_bind_group(group, &bg.group, &[]);
                }
            }
            GpuCommand::DispatchWorkgroups { x, y, z } => {
                if bound_compute {
                    pass.dispatch_workgroups(x, y, z);
                }
            }
            _ => {}
        }
    }
}

/// Las pasadas con destino propio tienen todas sus dimensiones al aceptar el lote.
/// Solo el dibujo principal depende de la superficie que elija el host más tarde.
/// Devuelve un indicador atómico que pasa a `1` cuando el controlador termina las pasadas enviadas.
pub(crate) fn submit_passes(
    state: &mut GpuDeviceState,
    cmds: &mut Vec<GpuCommand>,
) -> Option<std::sync::Arc<std::sync::atomic::AtomicU8>> {
    if !cmds.iter().any(|c| {
        matches!(
            c,
            GpuCommand::BeginComputePass | GpuCommand::BeginRenderPassOffscreen { .. }
        )
    }) {
        return None;
    }
    let mut encoder = state
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wasos-guest-passes"),
        });
    let mut idx = 0;
    let mut kept = 0;
    while idx < cmds.len() {
        match cmds[idx] {
            GpuCommand::BeginComputePass => {
                encode_compute_pass(state, &mut encoder, cmds, &mut idx);
            }
            GpuCommand::BeginRenderPassOffscreen {
                color,
                depth,
                clear_r,
                clear_g,
                clear_b,
                clear_a,
            } => {
                idx += 1;
                let Some((rt_w, rt_h)) = state
                    .textures
                    .get(&color.0)
                    .map(|t| (t.desc.width, t.desc.height))
                else {
                    while idx < cmds.len() {
                        let is_end = matches!(cmds[idx], GpuCommand::EndRenderPass);
                        idx += 1;
                        if is_end {
                            break;
                        }
                    }
                    continue;
                };
                let use_explicit_depth = depth.0 != 0 && state.textures.contains_key(&depth.0);
                if !use_explicit_depth {
                    ensure_fallback_depth_entry(state, rt_w, rt_h);
                }
                let state_ref: &GpuDeviceState = state;
                let rt_color_view = state_ref.textures[&color.0]
                    .image
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let explicit_depth_view = if use_explicit_depth {
                    Some(
                        state_ref.textures[&depth.0]
                            .image
                            .create_view(&wgpu::TextureViewDescriptor::default()),
                    )
                } else {
                    None
                };
                let rt_depth_view = match explicit_depth_view.as_ref() {
                    Some(v) => v,
                    None => &state_ref.offscreen_depth_cache[&(rt_w, rt_h)].1,
                };

                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("wasos-guest-offscreen"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &rt_color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: clear_r as f64,
                                g: clear_g as f64,
                                b: clear_b as f64,
                                a: clear_a as f64,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: rt_depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                let _ =
                    encode_render_pass_body(state_ref, &mut pass, rt_w, rt_h, cmds, &mut idx, true);
                if idx < cmds.len() && matches!(cmds[idx], GpuCommand::EndRenderPass) {
                    idx += 1;
                }
            }
            _ => {
                cmds[kept] = cmds[idx];
                kept += 1;
                idx += 1;
            }
        }
    }
    cmds.truncate(kept);
    state.queue.submit([encoder.finish()]);
    let done = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(0));
    let done_cb = std::sync::Arc::clone(&done);
    state.queue.on_submitted_work_done(move || {
        done_cb.store(
            wasos_protocol::GpuCompletionStatus::Completed as u8,
            std::sync::atomic::Ordering::Release,
        );
    });
    Some(done)
}

pub(crate) fn encode_session_pass(
    state: &mut GpuDeviceState,
    encoder: &mut wgpu::CommandEncoder,
    color_view: &wgpu::TextureView,
    depth_view: &wgpu::TextureView,
    target_width: u32,
    target_height: u32,
    cmds: &[GpuCommand],
) {
    let mut idx = 0usize;
    let mut main_cleared = false;

    while idx < cmds.len() {
        let clear_color = match cmds[idx] {
            GpuCommand::Clear { r, g, b, a } => {
                idx += 1;
                Some(wgpu::Color {
                    r: r as f64,
                    g: g as f64,
                    b: b as f64,
                    a: a as f64,
                })
            }
            _ if !main_cleared => Some(wgpu::Color {
                r: 0.05,
                g: 0.07,
                b: 0.10,
                a: 1.0,
            }),
            _ => None,
        };
        main_cleared = true;
        let mut next_clear = clear_color;
        loop {
            let load = match next_clear {
                Some(c) => wgpu::LoadOp::Clear(c),
                None => wgpu::LoadOp::Load,
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wasos-guest-3d"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: if next_clear.is_some() {
                            wgpu::LoadOp::Clear(1.0)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            next_clear = encode_render_pass_body(
                state,
                &mut pass,
                target_width,
                target_height,
                cmds,
                &mut idx,
                true,
            );
            if next_clear.is_none() {
                break;
            }
        }
    }

    if !main_cleared {
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wasos-guest-3d-clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.05,
                        g: 0.07,
                        b: 0.10,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }
}
