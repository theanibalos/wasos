//! Renderizado GPU YUV->RGB (shader WGSL, quad y envío de comandos).

use crate::State;
use crate::abi::*;
use crate::ui::present_solid;

pub const WGSL_YUV: &[u8] = b"@group(0)@binding(0)var y:texture_2d<f32>;@group(0)@binding(1)var u:texture_2d<f32>;@group(0)@binding(2)var v:texture_2d<f32>;@group(0)@binding(3)var s:sampler;struct O{@builtin(position)p:vec4f,@location(0)t:vec2f}@vertex fn vs_main(@location(0)p:vec3f,@location(1)t:vec3f)->O{return O(vec4f(p,1.),t.xy);}@fragment fn fs_main(i:O)->@location(0)vec4f{let l=textureSample(y,s,i.t).r;let cb=textureSample(u,s,i.t).r-0.5;let cr=textureSample(v,s,i.t).r-0.5;return vec4f(l+1.402*cr,l-0.344136*cb-0.714136*cr,l+1.772*cb,1.);}";

#[inline(never)]
pub unsafe fn destroy_gpu_slot(h: &mut i32) {
    if *h > 0 {
        unsafe {
            let _ = gpu_destroy(*h);
        }
        *h = 0;
    }
}

#[inline(never)]
pub unsafe fn write_quad_verts(vbuf: i32, sx: f32, sy: f32) -> bool {
    let verts: [f32; 36] = [
        -sx, -sy, 0.0, 0.0, 1.0, 0.0, //
        sx, -sy, 0.0, 1.0, 1.0, 0.0, //
        -sx, sy, 0.0, 0.0, 0.0, 0.0, //
        sx, -sy, 0.0, 1.0, 1.0, 0.0, //
        sx, sy, 0.0, 1.0, 0.0, 0.0, //
        -sx, sy, 0.0, 0.0, 0.0, 0.0, //
    ];
    unsafe { gpu_write_buffer(vbuf, 0, verts.as_ptr() as i32, 144) == 0 }
}

pub unsafe fn ensure_yuv_shader_and_vbuf(st: &mut State) -> bool {
    unsafe {
        if st.shader <= 0 {
            let sh = gpu_create_shader(WGSL_YUV.as_ptr() as i32, WGSL_YUV.len() as i32);
            if sh <= 0 {
                return false;
            }
            st.shader = sh;
        }
        if st.vbuf <= 0 {
            let vb = gpu_create_buffer(BUF_VERTEX, 144);
            if vb <= 0 || !write_quad_verts(vb, 1.0, 1.0) {
                return false;
            }
            st.vbuf = vb;
        }
        true
    }
}

pub unsafe fn setup_gpu(st: &mut State) -> bool {
    unsafe {
        let ty = gpu_create_texture(st.width as i32, st.height as i32, TEX_R8_UNORM);
        let tu = gpu_create_texture((st.width / 2) as i32, (st.height / 2) as i32, TEX_R8_UNORM);
        let tv = gpu_create_texture((st.width / 2) as i32, (st.height / 2) as i32, TEX_R8_UNORM);
        if ty <= 0 || tu <= 0 || tv <= 0 || !ensure_yuv_shader_and_vbuf(st) {
            return false;
        }
        let planes = [ty as u32, tu as u32, tv as u32];
        let pipeline = gpu_create_texture_pipeline(
            st.shader,
            PIPELINE_POS3_COLOR3,
            0,
            planes.as_ptr() as i32,
            3,
        );
        if pipeline <= 0 {
            return false;
        }
        st.tex_y = ty;
        st.tex_u = tu;
        st.tex_v = tv;
        st.pipeline = pipeline;
        true
    }
}

#[inline(never)]
pub unsafe fn update_mp4_quad(st: &mut State) {
    if st.vbuf <= 0 || st.vid_w == 0 || st.vid_h == 0 || st.ui_w == 0 || st.ui_h == 0 {
        return;
    }
    let lhs = (st.vid_w as u64) * (st.ui_h as u64);
    let rhs = (st.vid_h as u64) * (st.ui_w as u64);
    let (sx, sy) = if lhs >= rhs {
        (1.0_f32, (rhs as f32) / (lhs as f32))
    } else {
        ((lhs as f32) / (rhs as f32), 1.0_f32)
    };
    let _ = unsafe { write_quad_verts(st.vbuf, sx, sy) };
    st.mp4_quad_w = st.ui_w;
    st.mp4_quad_h = st.ui_h;
}

#[inline(never)]
pub unsafe fn submit_pipeline(pipeline: i32, vbuf: i32) -> bool {
    let mut batch = [0u8; 43];
    batch[..3].copy_from_slice(&[0x82, 40, 0]);
    let mut t = &mut batch[3..];
    let p = t.as_mut_ptr();
    unsafe {
        *p = 1; // Clear(0,0,0,1)
        write_u32_le(&mut t, 13, 0x3f80_0000);
        *p.add(17) = 2; // SetPipeline
        write_u32_le(&mut t, 18, pipeline as u32);
        *p.add(22) = 3; // SetVertexBuffer
        write_u32_le(&mut t, 27, vbuf as u32);
        *p.add(31) = 6; // Draw(6, 0)
        write_u32_le(&mut t, 32, 6 | (1 << 24));
        gpu_submit(batch.as_ptr() as i32, batch.len() as i32) == 0
    }
}

pub unsafe fn submit_gpu(st: &State) -> bool {
    unsafe { submit_pipeline(st.pipeline, st.vbuf) }
}

pub unsafe fn upload_and_present(st: &mut State, buf: &[u8; MAX_FRAME_BYTES]) {
    let y_off = 0usize;
    let u_off = st.y_len;
    let v_off = st.y_len + st.uv_len;
    unsafe {
        if st.has_gpu {
            let ok_y = gpu_write_texture(
                st.tex_y,
                st.width as i32,
                buf.as_ptr().add(y_off) as i32,
                st.y_len as i32,
            ) == 0;
            let ok_u = gpu_write_texture(
                st.tex_u,
                (st.width / 2) as i32,
                buf.as_ptr().add(u_off) as i32,
                st.uv_len as i32,
            ) == 0;
            let ok_v = gpu_write_texture(
                st.tex_v,
                (st.width / 2) as i32,
                buf.as_ptr().add(v_off) as i32,
                st.uv_len as i32,
            ) == 0;
            if ok_y && ok_u && ok_v && submit_gpu(st) {
                return;
            }
            st.has_gpu = false;
        }
        let bp = buf.as_ptr();
        let l = *bp.add(y_off) as i32;
        let cb = *bp.add(u_off) as i32 - 128;
        let cr = *bp.add(v_off) as i32 - 128;
        let c = |v: i32| v.clamp(0, 255) as u8;
        present_solid([
            c(l + (359 * cr) / 256),
            c(l - (88 * cb + 183 * cr) / 256),
            c(l + (454 * cb) / 256),
            255,
        ]);
    }
}
