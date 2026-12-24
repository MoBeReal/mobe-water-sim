//! Draws the cube with OpenGL. Every frame has two passes: beams from every lamp are sent through
//! the water to find where they bunch up on the floor, then one ray per pixel is followed through glass and water.

use crate::lights::{Light, MAX_LIGHTS, glow};
use crate::math::*;
use crate::shape::Shape;
use crate::spill::{self, Picture};
use eframe::glow::{self, HasContext, PixelUnpackData};
use half::f16;

const OPTICS: &str = include_str!("../shaders/optics.glsl");
/// Side of the textures that hold the light on the floor. Phones get by with less.
const LIGHT_SIZE: i32 = if cfg!(target_os = "android") { 512 } else { 768 };
/// Beams along each side of the light pass, with up to two lamps and with more.
const BEAMS: [u32; 2] = if cfg!(target_os = "android") { [240, 150] } else { [360, 230] };
/// How shaders start on a computer, and on a phone, where OpenGL ES wants every precision spelled out.
const DESKTOP: &str = "#version 330 core\n";
const EMBEDDED: &str = "#version 300 es
precision highp float; precision highp int;
precision highp sampler2D; precision highp sampler3D; precision highp sampler2DArray;
";

/// How steeply the camera looks down, in radians.
pub const LOOKS_DOWN: f32 = 0.36;

/// Everything one frame needs to know.
#[derive(Clone)]
pub struct Scene {
    pub shape: Shape,
    pub open: bool,
    pub turn: Quat,
    pub offset: Vec3,
    /// How far the camera is rolled to its left, in radians.
    pub roll: f32,
    pub night: bool,
    /// Camera distance for a roomy window.
    pub distance: f32,
    /// Share of the window's height, from the bottom, that the controls cover.
    pub covered: f32,
    /// Share of its width, from the right, that the Lights window covers.
    pub aside: f32,
    /// Picture sharpness: 1 draws every pixel of the window.
    pub sharpness: f32,
    pub lights: Vec<Light>,
    /// Light that comes from everywhere; 1 is normal.
    pub ambient: f32,
}

/// Looks at the cube from the front and a little above, level unless rolled. Sizes are in whatever unit the window's
/// size was given in, with y upwards.
#[derive(Clone, Copy)]
pub struct Camera {
    pub eye: Vec3,
    side: Vec3,
    up: Vec3,
    back: Vec3,
    middle: [f32; 2],
    zoom: f32,
}

impl Camera {
    pub fn new(w: f32, h: f32, covered: f32, aside: f32, distance: f32, roll: f32) -> Self {
        let w = w * (1.0 - aside);
        let free = h * (1.0 - covered);
        let (s, c) = LOOKS_DOWN.sin_cos();
        let back = [0.0, s, c];
        let held = held(roll);
        Self {
            eye: scale(back, distance * (0.95 * free / w).max(1.0)),
            side: held.rotate([1.0, 0.0, 0.0]),
            up: held.rotate([0.0, c, -s]),
            back,
            middle: [w / 2.0, h * covered + free * 0.49],
            zoom: 0.62 / free,
        }
    }

    /// Where a point of the room appears, and how much of the room one unit covers there.
    pub fn project(&self, p: Vec3) -> ([f32; 2], f32) {
        let v: Vec3 = std::array::from_fn(|k| p[k] - self.eye[k]);
        let unit = (-dot(v, self.back)).max(0.2) * self.zoom;
        ([self.middle[0] + dot(v, self.side) / unit, self.middle[1] + dot(v, self.up) / unit], unit)
    }

    /// Moves a point right and up, as seen on screen, and towards the viewer.
    pub fn shift(&self, p: Vec3, right: f32, up: f32, nearer: f32) -> Vec3 {
        std::array::from_fn(|k| p[k] + self.side[k] * right + self.up[k] * up + self.back[k] * nearer)
    }
}

/// The turn of a camera that is rolled by `roll`, and of everything held still in front of it.
pub fn held(roll: f32) -> Quat {
    let (s, c) = LOOKS_DOWN.sin_cos();
    Quat::turn(scale([0.0, s, c], roll))
}

struct Program {
    id: glow::Program,
}

impl Program {
    unsafe fn new(gl: &glow::Context, vertex: &str, fragment: &str) -> Result<Self, String> {
        unsafe {
            let start = if gl.version().is_embedded { EMBEDDED } else { DESKTOP };

            let id = gl.create_program()?;
            for (kind, source) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, &format!("{start}{source}"));
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    return Err(gl.get_shader_info_log(shader));
                }
                gl.attach_shader(id, shader);
                gl.delete_shader(shader);
            }
            gl.bind_attrib_location(id, 0, "a");
            gl.link_program(id);
            if !gl.get_program_link_status(id) {
                return Err(gl.get_program_info_log(id));
            }
            Ok(Self { id })
        }
    }
    unsafe fn at(&self, gl: &glow::Context, name: &str) -> Option<glow::UniformLocation> {
        unsafe { gl.get_uniform_location(self.id, name) }
    }
}

pub struct Renderer {
    /// The view and light programs for each shape, in the order of [`Shape::ALL`].
    /// Each pair is built the first time its shape is drawn.
    programs: [Option<[Program; 2]>; Shape::ALL.len()],
    copy: Program,
    screen: glow::VertexArray,
    beams: [glow::VertexArray; 2],
    light_frame: glow::Framebuffer,
    /// One layer per lamp.
    light_texture: glow::Texture,
    view_target: Target,
    water: glow::Texture,
    water_side: usize,
    /// Water outside the vessel, and the box it is in.
    spill: glow::Texture,
    spilled: Option<(Vec3, Vec3)>,
}

struct Target {
    frame: glow::Framebuffer,
    texture: glow::Texture,
    size: (i32, i32),
}

impl Target {
    unsafe fn new(gl: &glow::Context, size: (i32, i32)) -> Result<Self, String> {
        unsafe {
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            for (name, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
            }
            let empty = PixelUnpackData::Slice(None);
            let (format, kind) = (glow::RGBA8 as i32, glow::UNSIGNED_BYTE);
            gl.tex_image_2d(glow::TEXTURE_2D, 0, format, size.0, size.1, 0, glow::RGBA, kind, empty);
            let frame = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(frame));
            let slot = glow::COLOR_ATTACHMENT0;
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, slot, glow::TEXTURE_2D, Some(texture), 0);
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                return Err("could not create an off-screen picture".into());
            }
            Ok(Self { frame, texture, size })
        }
    }
    unsafe fn delete(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_framebuffer(self.frame);
            gl.delete_texture(self.texture);
        }
    }
}

unsafe fn mesh(gl: &glow::Context, points: &[f32], indices: &[u32]) -> Result<glow::VertexArray, String> {
    let bytes = |b: &[u32]| b.iter().flat_map(|x| x.to_ne_bytes()).collect::<Vec<u8>>();
    let points: Vec<u32> = points.iter().map(|x| x.to_bits()).collect();
    unsafe {
        let array = gl.create_vertex_array()?;
        gl.bind_vertex_array(Some(array));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(gl.create_buffer()?));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes(&points), glow::STATIC_DRAW);
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);
        if !indices.is_empty() {
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(gl.create_buffer()?));
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, &bytes(indices), glow::STATIC_DRAW);
        }
        gl.bind_vertex_array(None);
        Ok(array)
    }
}

unsafe fn shape_programs(gl: &glow::Context, shape: Shape) -> Result<[Program; 2], String> {
    // Every bounce costs time, so the light pass follows fewer.
    let optics = |look: &str, steps: u32, bounces: u32| {
        let [x, y, z] = spill::SIDES.map(|n| n as f32 * spill::CELL);
        let [a, b, c] = spill::LOW;
        format!(
            "{look}#define STEPS {steps}\n#define BOUNCES {bounces}\n#define SPLASHES {bounces}\n\
                 #define ROOM_LOW vec3({a:?},{b:?},{c:?})\n#define ROOM_SIZE vec3({x:?},{y:?},{z:?})\n{}{OPTICS}\n",
            shape.defines()
        )
    };
    let look = format!("#define LOOK\n#define LAMPS {MAX_LIGHTS}\n");
    unsafe {
        Ok([
            Program::new(
                gl,
                include_str!("../shaders/quad.vert"),
                &(optics(&look, 130, 6) + include_str!("../shaders/view.frag")),
            )?,
            Program::new(
                gl,
                &(optics("", 110, 5) + include_str!("../shaders/light.vert")),
                include_str!("../shaders/light.frag"),
            )?,
        ])
    }
}

/// A grid of beams over the square from -1 to 1.
unsafe fn beam_grid(gl: &glow::Context, beams: u32) -> Result<glow::VertexArray, String> {
    let row = beams + 1;
    let share = |i: u32| i as f32 / beams as f32 * 2.0 - 1.0;
    let points: Vec<f32> = (0..row * row).flat_map(|i| [share(i % row), share(i / row)]).collect();
    let indices: Vec<u32> = (0..beams * beams)
        .map(|i| i % beams + i / beams * row)
        .flat_map(|c| [c, c + 1, c + row, c + 1, c + row + 1, c + row])
        .collect();
    unsafe { mesh(gl, &points, &indices) }
}

unsafe fn light_layers(gl: &glow::Context) -> Result<glow::Texture, String> {
    const KIND: u32 = glow::TEXTURE_2D_ARRAY;
    unsafe {
        let texture = gl.create_texture()?;
        gl.bind_texture(KIND, Some(texture));
        for (name, value) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(KIND, name, value as i32);
        }
        let (side, layers) = (LIGHT_SIZE, MAX_LIGHTS as i32);
        let empty = PixelUnpackData::Slice(None);
        let format = glow::RGBA16F as i32;
        gl.tex_image_3d(KIND, 0, format, side, side, layers, 0, glow::RGBA, glow::HALF_FLOAT, empty);
        gl.generate_mipmap(KIND);
        gl.bind_texture(KIND, None);
        Ok(texture)
    }
}

impl Renderer {
    /// `first` is the shape that will be drawn first.
    pub fn new(gl: &glow::Context, first: Shape) -> Result<Self, String> {
        // SAFETY: plain OpenGL calls on eframe's context, which is current here.
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            let quad = include_str!("../shaders/quad.vert");
            let renderer = Self {
                programs: Default::default(),
                copy: Program::new(gl, quad, include_str!("../shaders/copy.frag"))?,
                screen: mesh(gl, &[-1.0, -1.0, 3.0, -1.0, -1.0, 3.0], &[])?,
                beams: [beam_grid(gl, BEAMS[0])?, beam_grid(gl, BEAMS[1])?],
                light_frame: gl.create_framebuffer()?,
                light_texture: light_layers(gl)?,
                view_target: Target::new(gl, (4, 4))?,
                water: gl.create_texture()?,
                water_side: 0,
                spill: gl.create_texture()?,
                spilled: None,
            };
            for texture in [renderer.water, renderer.spill] {
                gl.bind_texture(glow::TEXTURE_3D, Some(texture));
                for (name, value) in [
                    (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                    (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                    (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                    (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                    (glow::TEXTURE_WRAP_R, glow::CLAMP_TO_EDGE),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_3D, name, value as i32);
                }
            }
            gl.bind_texture(glow::TEXTURE_3D, None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            let mut renderer = renderer;
            renderer.programs[first as usize] = Some(shape_programs(gl, first)?);
            renderer.set_water(gl, 2, &[0.0; 8]);
            Ok(renderer)
        }
    }

    /// Hands over the water outside the vessel.
    pub fn set_spill(&mut self, gl: &glow::Context, picture: Option<&Picture>) {
        self.spilled = picture.map(|p| (p.low, p.high));
        let Some(picture) = picture else { return };
        let [x, y, z] = spill::SIDES;
        assert_eq!(picture.cells.len(), x * y * z);
        let (x, y, z) = (x as i32, y as i32, z as i32);
        let data = PixelUnpackData::Slice(Some(&picture.cells));
        // SAFETY: the length of `cells` was checked against the size of the texture.
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_3D, Some(self.spill));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.tex_image_3d(glow::TEXTURE_3D, 0, glow::R8 as i32, x, y, z, 0, glow::RED, glow::UNSIGNED_BYTE, data);
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            gl.bind_texture(glow::TEXTURE_3D, None);
        }
    }

    /// Hands over a new water field of `side`³ values.
    pub fn set_water(&mut self, gl: &glow::Context, side: usize, field: &[f32]) {
        assert_eq!(field.len(), side.pow(3));
        // Halves are what the texture stores. Android's emulator loses whole floats on the way.
        let bytes: Vec<u8> = field.iter().flat_map(|&x| f16::from_f32(x).to_ne_bytes()).collect();
        let (s, data) = (side as i32, PixelUnpackData::Slice(Some(&bytes)));
        // SAFETY: the length of `field` was checked against the size of the texture.
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_3D, Some(self.water));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 2);
            if side == self.water_side {
                gl.tex_sub_image_3d(glow::TEXTURE_3D, 0, 0, 0, 0, s, s, s, glow::RED, glow::HALF_FLOAT, data);
            } else {
                gl.tex_image_3d(glow::TEXTURE_3D, 0, glow::R16F as i32, s, s, s, 0, glow::RED, glow::HALF_FLOAT, data);
                self.water_side = side;
            }
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            gl.bind_texture(glow::TEXTURE_3D, None);
        }
    }

    /// Draws the scene into a rectangle of the window: x, y, width and height in pixels, y upwards.
    pub fn paint(&mut self, gl: &glow::Context, scene: &Scene, window: Option<glow::Framebuffer>, area: [i32; 4]) {
        let size = [area[2], area[3]].map(|x| ((x as f32 * scene.sharpness) as i32).max(8));
        let size = (size[0], size[1]);
        // SAFETY: plain OpenGL calls on eframe's context, which is current inside a paint callback.
        // egui sets its own state again afterwards.
        unsafe {
            let programs = &mut self.programs[scene.shape as usize];
            if programs.is_none() {
                *programs = shape_programs(gl, scene.shape).inspect_err(|e| eprintln!("{e}")).ok();
            }
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::BLEND);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            if self.view_target.size != size {
                gl.active_texture(glow::TEXTURE0);
                match Target::new(gl, size) {
                    Ok(target) => std::mem::replace(&mut self.view_target, target).delete(gl),
                    Err(e) => eprintln!("{e}"),
                }
            }
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, None);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_3D, Some(self.water));

            let Some([view_program, light_program]) = &self.programs[scene.shape as usize] else {
                return;
            };
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_3D, Some(self.spill));
            gl.active_texture(glow::TEXTURE0);

            // Each lamp's light on the floor.
            let lit = |l: &&Light| l.on && l.brightness > 0.0;
            let lights: Vec<Light> = scene.lights.iter().filter(lit).take(MAX_LIGHTS).copied().collect();
            let patches: Vec<[f32; 4]> =
                lights.iter().map(|l| l.patch(scene.shape, scene.turn, scene.offset, self.spilled)).collect();
            let grid = usize::from(lights.len() > 2);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.light_frame));
            gl.viewport(0, 0, LIGHT_SIZE, LIGHT_SIZE);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func(glow::ONE, glow::ONE);
            self.use_program(gl, light_program, scene);
            gl.bind_vertex_array(Some(self.beams[grid]));
            for (i, (light, patch)) in lights.iter().zip(&patches).enumerate() {
                let (slot, texture) = (glow::COLOR_ATTACHMENT0, Some(self.light_texture));
                gl.framebuffer_texture_layer(glow::FRAMEBUFFER, slot, texture, 0, i as i32);
                gl.clear(glow::COLOR_BUFFER_BIT);
                let [x, y, z] = light.position;
                gl.uniform_3_f32(light_program.at(gl, "lamp").as_ref(), x, y, z);
                gl.uniform_4_f32_slice(light_program.at(gl, "patch_").as_ref(), patch);
                let count = (BEAMS[grid] * BEAMS[grid] * 6) as i32;
                gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, 0);
            }
            gl.disable(glow::BLEND);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(self.light_texture));
            if !lights.is_empty() {
                gl.generate_mipmap(glow::TEXTURE_2D_ARRAY);
            }

            // The view.
            let Camera { eye, side, up, back, middle, zoom } =
                Camera::new(size.0 as f32, size.1 as f32, scene.covered, scene.aside, scene.distance, scene.roll);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.view_target.frame));
            gl.viewport(0, 0, size.0, size.1);
            self.use_program(gl, view_program, scene);
            let at = |name| view_program.at(gl, name);
            gl.uniform_1_i32(at("caustic").as_ref(), 1);
            gl.uniform_1_i32(at("lamps").as_ref(), lights.len() as i32);
            if !lights.is_empty() {
                let positions: Vec<f32> = lights.iter().flat_map(|l| l.position).collect();
                let powers: Vec<f32> = lights.iter().flat_map(Light::power).collect();
                gl.uniform_3_f32_slice(at("lampAt").as_ref(), &positions);
                gl.uniform_3_f32_slice(at("lampPower").as_ref(), &powers);
                gl.uniform_4_f32_slice(at("patches").as_ref(), patches.as_flattened());
            }
            gl.uniform_1_f32(at("ambient").as_ref(), scene.ambient);
            gl.uniform_3_f32_slice(at("eye").as_ref(), &eye);
            let axes = [side, up, back];
            gl.uniform_matrix_3_f32_slice(at("cam").as_ref(), false, axes.as_flattened());
            gl.uniform_2_f32_slice(at("mid").as_ref(), &middle);
            gl.uniform_1_f32(at("zoom").as_ref(), zoom);
            gl.bind_vertex_array(Some(self.screen));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);

            // Onto the window.
            gl.bind_framebuffer(glow::FRAMEBUFFER, window);
            let [x, y, w, h] = area;
            gl.viewport(x, y, w, h);
            gl.use_program(Some(self.copy.id));
            gl.bind_texture(glow::TEXTURE_2D, Some(self.view_target.texture));
            gl.uniform_1_i32(self.copy.at(gl, "image").as_ref(), 1);
            gl.uniform_4_f32(self.copy.at(gl, "area").as_ref(), x as f32, y as f32, w as f32, h as f32);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);

            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, None);
            for unit in [glow::TEXTURE2, glow::TEXTURE0] {
                gl.active_texture(unit);
                gl.bind_texture(glow::TEXTURE_3D, None);
            }
            gl.use_program(None);
        }
    }

    unsafe fn use_program(&self, gl: &glow::Context, program: &Program, scene: &Scene) {
        let m = scene.turn.to_mat();
        let columns: [f32; 9] = std::array::from_fn(|i| m[i % 3][i / 3]);
        let [x, y, z] = scene.offset;
        unsafe {
            gl.use_program(Some(program.id));
            let at = |name| program.at(gl, name);
            gl.uniform_1_i32(at("water").as_ref(), 0);
            gl.uniform_1_i32(at("spill").as_ref(), 2);
            gl.uniform_1_i32(at("spilling").as_ref(), self.spilled.is_some().into());
            if let Some((low, high)) = self.spilled {
                gl.uniform_3_f32_slice(at("spillLow").as_ref(), &low);
                gl.uniform_3_f32_slice(at("spillHigh").as_ref(), &high);
            }
            gl.uniform_1_i32(at("openTop").as_ref(), scene.open.into());
            gl.uniform_1_f32(at("vox").as_ref(), 1.0 / self.water_side as f32);
            gl.uniform_matrix_3_f32_slice(at("rot").as_ref(), false, &columns);
            gl.uniform_3_f32(at("cube").as_ref(), x, y, z);
            gl.uniform_3_f32_slice(at("glow").as_ref(), &glow(&scene.lights, scene.ambient));
            gl.uniform_1_f32(at("night").as_ref(), f32::from(u8::from(scene.night)));
        }
    }

    pub fn destroy(&self, gl: &glow::Context) {
        // SAFETY: called once, while the context is still current.
        unsafe {
            gl.delete_framebuffer(self.light_frame);
            gl.delete_texture(self.light_texture);
            self.view_target.delete(gl);
            gl.delete_texture(self.water);
            gl.delete_texture(self.spill);
            gl.delete_vertex_array(self.screen);
            self.beams.iter().for_each(|b| gl.delete_vertex_array(*b));
            for p in self.programs.iter().flatten().flatten().chain([&self.copy]) {
                gl.delete_program(p.id);
            }
        }
    }
}
