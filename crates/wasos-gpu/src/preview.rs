//! Canalización y envío de previsualización YUV fuera del host multimedia.

use wasos_protocol::{
    GpuBridge, GpuBufferUsage, GpuCommand, GpuError, GpuHandle, GpuPipelineDesc, GpuVertexLayout,
    SessionId, encode_gpu_commands,
};

const WGSL_MEDIA_YUV: &str = "@group(0) @binding(0) var y: texture_2d<f32>; @group(0) @binding(1) var u: texture_2d<f32>; @group(0) @binding(2) var v: texture_2d<f32>; @group(0) @binding(3) var smp: sampler; struct VOut { @builtin(position) pos: vec4f, @location(0) uv: vec2f }; @vertex fn vs_main(@location(0) p: vec3f) -> VOut { var o: VOut; o.pos = vec4f(p, 1.); o.uv = vec2f((p.x + 1.) * 0.5, (1. - p.y) * 0.5); return o; } @fragment fn fs_main(i: VOut) -> @location(0) vec4f { let l = textureSample(y, smp, i.uv).r; let cb = textureSample(u, smp, i.uv).r - 0.5; let cr = textureSample(v, smp, i.uv).r - 0.5; return vec4f(l + 1.402 * cr, l - 0.344136 * cb - 0.714136 * cr, l + 1.772 * cb, 1.); }";

const MEDIA_QUAD_VERTS: [f32; 18] = [
    -1.0, -1.0, 0.0, 0.0, 0.0, 0.0, //
    3.0, -1.0, 0.0, 0.0, 0.0, 0.0, //
    -1.0, 3.0, 0.0, 0.0, 0.0, 0.0, //
];

/// Crea shader, buffer de vértices y canalización de previsualización YUV para `planes`.
/// Libera los recursos parciales si algún paso falla.
pub fn create_yuv_preview_pipeline(
    bridge: &mut dyn GpuBridge,
    session: SessionId,
    planes: [GpuHandle; 3],
) -> Result<[GpuHandle; 3], GpuError> {
    let shader = bridge.create_shader(session, WGSL_MEDIA_YUV)?;
    let vbytes: Vec<u8> = MEDIA_QUAD_VERTS
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let vbuf = match bridge.create_buffer(session, GpuBufferUsage::Vertex, vbytes.len()) {
        Ok(h) => h,
        Err(err) => {
            let _ = bridge.destroy_handle(session, shader);
            return Err(err);
        }
    };
    if let Err(err) = bridge.write_buffer(session, vbuf, 0, &vbytes) {
        let _ = bridge.destroy_handle(session, vbuf);
        let _ = bridge.destroy_handle(session, shader);
        return Err(err);
    }
    let desc = GpuPipelineDesc {
        shader,
        vertex_layout: GpuVertexLayout::Pos3Color3,
        depth_test: false,
        cull_back: false,
        alpha_blend: false,
        line_list: false,
    };
    let pipeline = match bridge.create_texture_pipeline(session, desc, &planes) {
        Ok(h) => h,
        Err(err) => {
            let _ = bridge.destroy_handle(session, vbuf);
            let _ = bridge.destroy_handle(session, shader);
            return Err(err);
        }
    };
    Ok([shader, vbuf, pipeline])
}

/// Envía el triángulo a pantalla completa que muestrea los planos YUV con `pipeline` y `vbuf`.
pub fn submit_yuv_preview(
    bridge: &mut dyn GpuBridge,
    session: SessionId,
    pipeline: GpuHandle,
    vbuf: GpuHandle,
) -> Result<(), GpuError> {
    let cmds = encode_gpu_commands(&[
        GpuCommand::SetPipeline(pipeline),
        GpuCommand::SetVertexBuffer {
            slot: 0,
            buffer: vbuf,
        },
        GpuCommand::Draw {
            vertex_count: 3,
            first_vertex: 0,
            first_instance: 0,
            instance_count: 1,
        },
    ]);
    bridge.submit_commands(session, &cmds)
}
