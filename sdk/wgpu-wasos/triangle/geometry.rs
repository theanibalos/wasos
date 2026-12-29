const SOURCE: &str = r#"
struct Out { @builtin(position) pos: vec4f, @location(0) color: vec3f }
@vertex fn vs_main(@location(0) pos: vec3f,@location(1) color: vec3f,@builtin(instance_index) i:u32) -> Out {
    var v: Out;
    v.pos=vec4f(pos.x+f32(i)-0.5,pos.yz,1.);
    v.color=color;
    return v;
}
@fragment fn fs_main(v:Out)->@location(0) vec4f {return vec4f(v.color,1.);}
"#;
const POINTS: [f32; 18] = [
    -0.4, -0.6, 0., 0., 1., 0., 0.4, -0.6, 0., 0., 1., 0., 0., 0.6, 0., 0., 1., 0.,
];
