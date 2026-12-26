//! Codificación del stream de comandos `GpuCommand` en un `wgpu::RenderPass`.

use crate::GpuDeviceState;
use wasos_protocol::GpuCommand;

pub(crate) fn encode_session_pass(
    state: &GpuDeviceState,
    encoder: &mut wgpu::CommandEncoder,
    color_view: &wgpu::TextureView,
    depth_view: &wgpu::TextureView,
    target_width: u32,
    target_height: u32,
    cmds: &[GpuCommand],
) {
    let mut idx = 0usize;
    let initial_clear = match cmds.first() {
        Some(GpuCommand::Clear { r, g, b, a }) => {
            idx = 1;
            wgpu::Color {
                r: *r as f64,
                g: *g as f64,
                b: *b as f64,
                a: *a as f64,
            }
        }
        _ => wgpu::Color {
            r: 0.05,
            g: 0.07,
            b: 0.10,
            a: 1.0,
        },
    };

    let mut clear_color = initial_clear;
    loop {
        let mut restart_clear = None;
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wasos-guest-3d"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear_color),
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

            let mut bound_pipeline = false;
            let mut scissor_empty = false;
            while idx < cmds.len() {
                let cmd = cmds[idx];
                idx += 1;
                match cmd {
                    GpuCommand::Clear { r, g, b, a } => {
                        restart_clear = Some(wgpu::Color {
                            r: r as f64,
                            g: g as f64,
                            b: b as f64,
                            a: a as f64,
                        });
                        break;
                    }
                    GpuCommand::SetPipeline(h) => {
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
                        if let Some(buf) = state.buffers.get(&buffer.0) {
                            pass.set_vertex_buffer(slot, buf.buffer.slice(..));
                        }
                    }
                    GpuCommand::SetUniformBuffer { binding, buffer } => {
                        if let Some(bg) = state
                            .buffers
                            .get(&buffer.0)
                            .and_then(|b| b.uniform_bind_group.as_ref())
                        {
                            pass.set_bind_group(binding, bg, &[]);
                        }
                    }
                    GpuCommand::SetIndexBuffer { buffer } => {
                        if let Some(buf) = state.buffers.get(&buffer.0) {
                            pass.set_index_buffer(buf.buffer.slice(..), wgpu::IndexFormat::Uint32);
                        }
                    }
                    GpuCommand::Draw {
                        vertex_count,
                        first_vertex,
                    } => {
                        if bound_pipeline && !scissor_empty {
                            pass.draw(first_vertex..(first_vertex + vertex_count), 0..1);
                        }
                    }
                    GpuCommand::DrawIndexed {
                        index_count,
                        first_index,
                    } => {
                        if bound_pipeline && !scissor_empty {
                            pass.draw_indexed(first_index..(first_index + index_count), 0, 0..1);
                        }
                    }
                    GpuCommand::SetScissorRect {
                        x,
                        y,
                        width,
                        height,
                    } => {
                        if x >= target_width || y >= target_height || width == 0 || height == 0 {
                            scissor_empty = true;
                        } else {
                            let rw = width.min(target_width - x);
                            let rh = height.min(target_height - y);
                            pass.set_scissor_rect(x, y, rw, rh);
                            scissor_empty = false;
                        }
                    }
                }
            }
        }
        match restart_clear {
            Some(c) => clear_color = c,
            None => break,
        }
    }
}
