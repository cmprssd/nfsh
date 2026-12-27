//! Draws on the real device (lavapipe on Linux, the GPU on Windows) and reads the
//! pixels back.

use frostbite::level::{Mesh, Placement, Transform, Zone};
use frostbite::mesh::{Frame, Geometry, Switches};
use frostbite::texture::{Kind, Texture};
use nfsh_render::cull;
use nfsh_render::scene::{
    self, Asphalt, Dirt, Edge, Lettered, Model, Section, Shading, Trunk, TwoLayer,
};
use nfsh_render::zone::{DetailTextures, Loaded};
use nfsh_render::{Camera, Gpu, Light, Target, ZoneRenderer};

const W: u32 = 64;
const H: u32 = 48;

/// A sun behind the camera, shining straight at what it looks at.
const LIGHT: Light = Light {
    sun: [0.0, 0.0, -1.0],
    sun_light: [1.0; 3],
    sky: [0.3, 0.3, 0.4],
    ground: 0.05,
    lamps: 0.0,
    grade: (0, 0, 0.0),
    wet: 0.0,
    shadows: false,
};

fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

/// A 2 m square facing -z, placed at `z` metres ahead of a camera at the origin.
fn square_zone(placed: &[f32]) -> (Zone, Geometry) {
    let zone = Zone {
        meshes: vec![Mesh {
            name: "square".into(),
            kind: "RigidMeshAsset".into(),
            partition: [0; 16],
        }],
        placements: placed
            .iter()
            .map(|&z| {
                let mut transform = Transform::IDENTITY;
                transform.trans = [0.0, 0.0, z];
                Placement {
                    mesh: 0,
                    transform,
                    meets: Default::default(),
                }
            })
            .collect(),
        ..Zone::default()
    };
    let square = Geometry {
        positions: vec![
            [-1.0, -1.0, 0.0],
            [1.0, -1.0, 0.0],
            [1.0, 1.0, 0.0],
            [-1.0, 1.0, 0.0],
        ],
        uvs: Some(vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]),
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Geometry::default()
    };
    (zone, square)
}

/// A 4×4 texture of Heat's `format`, every mip one BC1 block.
fn bc1(format: u32, block: [u8; 8]) -> Loaded {
    let texture = Texture {
        kind: Kind::Flat,
        format,
        flags: 0,
        width: 4,
        height: 4,
        layers: 1,
        mip_sizes: vec![8; 3],
        streamed: 0,
        chunk: [0; 16],
        group: "Props".into(),
    };
    (format!("bc1_{format:#x}"), texture, block.repeat(3).into())
}

/// Solid red: both end colours red (5:6:5), every index 0.
const RED: [u8; 8] = [0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0];
/// Transparent: end colours in the order that gives 1-bit alpha, every index 3.
const CLEAR: [u8; 8] = [0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];

/// Draws the square at 5 m, as `section` makes it, with the textures from `load`;
/// returns the middle pixel and what was reported missing.
fn middle(
    section: impl Fn(&Geometry) -> Section,
    load: impl FnMut(&[u8; 16]) -> frostbite::Result<Loaded>,
) -> ([u8; 4], Vec<(String, String)>) {
    middle_of(|g| vec![section(g)], load)
}

/// [`middle`], for a mesh of several sections, each the same square.
fn middle_of(
    sections: impl Fn(&Geometry) -> Vec<Section>,
    load: impl FnMut(&[u8; 16]) -> frostbite::Result<Loaded>,
) -> ([u8; 4], Vec<(String, String)>) {
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[5.0]);
    let scene = scene::build(&zone, |_| Ok(Model::whole(sections(&square))));
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        load,
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &LIGHT),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &LIGHT, inputs),
        )
        .unwrap();
    (pixel(&rgba, W / 2, H / 2), renderer.missing.clone())
}

fn textured(texture: u8, shading: Shading) -> impl Fn(&Geometry) -> Section {
    move |g| Section {
        geometry: g.clone(),
        texture: Some([texture; 16]),
        shading,
        ..Section::default()
    }
}

/// Plain grey, without a texture.
fn grey(g: &Geometry) -> Section {
    Section {
        geometry: g.clone(),
        ..Section::default()
    }
}

/// Plain grey, every vertex taking `normal` as the mesh's own.
fn grey_facing(normal: [f32; 3]) -> impl Fn(&Geometry) -> Section {
    move |g| {
        let mut g = g.clone();
        let frame = Frame {
            normal,
            tangent: [1.0, 0.0, 0.0],
            sign: 1.0,
        };
        g.frames = Some(vec![frame; g.positions.len()]);
        grey(&g)
    }
}

#[test]
fn a_mesh_is_lit_by_its_own_normals() {
    let no_texture = |_: &[u8; 16]| unreachable!();
    let (flat, _) = middle(grey, no_texture);
    // Facing the sun, as the square itself does: lit the same.
    assert_eq!(middle(grey_facing([0.0, 0.0, -1.0]), no_texture).0, flat);
    // Turned 60 degrees from it: half the sun, the same sky.
    let s = 60f32.to_radians();
    let (turned, _) = middle(grey_facing([s.sin(), 0.0, -s.cos()]), no_texture);
    // Within a step of 8 bits: the scene's light is kept in a float format whose
    // rounding moves a channel by up to one (resource.rs, LIGHT_FORMAT).
    let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(&b).all(|(x, y)| x.abs_diff(*y) <= 1);
    assert!(near(flat, [213, 213, 215, 255]), "{flat:?}");
    assert!(near(turned, [184, 184, 188, 255]), "{turned:?}");
    // Pointing to the side not seen: turned to the side seen.
    assert_eq!(middle(grey_facing([0.0, 0.0, 1.0]), no_texture).0, flat);
}

#[test]
fn what_stands_between_the_sun_and_a_surface_shadows_it() {
    let gpu = Gpu::new_headless().unwrap();
    // A wall 5 m ahead, 2 m square, and out of view on the left (+x: -x is right at
    // yaw 0) a square 3 m ahead and 5 m across. From the wall towards a sun high on
    // the left and behind the eye, 2 m along x for each 1 m back along z, the wall's
    // left half (x 0 to 1) meets the square (x 4 to 6), its right half passes it.
    let (mut zone, square) = square_zone(&[5.0, 3.0]);
    zone.placements[1].transform.trans[0] = 5.0;
    let scene = scene::build(&zone, |_| {
        Ok(Model::whole(vec![grey_facing([0.0, 0.0, -1.0])(&square)]))
    });
    let no_texture = |_: &[u8; 16]| unreachable!();
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        no_texture,
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let l = 2f32.hypot(0.1).hypot(1.0);
    let mut shot = |shadows: bool| {
        let light = Light {
            sun: [2.0 / l, 0.1 / l, -1.0 / l],
            shadows,
            ..LIGHT
        };
        target
            .render_layered(
                |cmd| renderer.shadows(cmd, &camera, &light),
                |cmd| renderer.record(cmd, &camera, extent, &light),
                |cmd, inputs| renderer.post(cmd, &camera, extent, &light, inputs),
            )
            .unwrap()
    };
    let (lit, shaded) = (shot(false), shot(true));
    // The frames after, which keep the far slices' tiles drawn before (shadow.rs,
    // `schedule`), shade the same.
    assert_eq!(shot(true), shaded);
    assert_eq!(shot(true), shaded);
    // x 0.5 and -0.5 on the wall, on the screen's left and right of the middle.
    let (left, right) = (27, 36);
    let at = |rgba: &[u8], x| pixel(rgba, x, H / 2);
    // In the shadow, the sky's light alone: well under the sun's and the sky's.
    assert!(
        at(&shaded, left)[0] + 40 < at(&lit, left)[0],
        "{:?} {:?}",
        at(&shaded, left),
        at(&lit, left)
    );
    // Past the square, as lit as without shadows.
    assert!(at(&shaded, right)[0].abs_diff(at(&lit, right)[0]) <= 1);
    // Shadows on again with the sun down: none.
    let night = Light {
        sun: [2.0 / l, -0.1 / l, -1.0 / l],
        shadows: true,
        ..LIGHT
    };
    let down = target
        .render_layered(
            |cmd| renderer.shadows(cmd, &camera, &night),
            |cmd| renderer.record(cmd, &camera, extent, &night),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &night, inputs),
        )
        .unwrap();
    let off = Light {
        shadows: false,
        ..night
    };
    let unshadowed = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &off),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &off, inputs),
        )
        .unwrap();
    assert_eq!(pixel(&down, 27, H / 2), pixel(&unshadowed, 27, H / 2));
}

/// A BC1 block of one colour, from its 5:6:5 red, green and blue.
fn solid(r: u16, g: u16, b: u16) -> [u8; 8] {
    let [lo, hi] = (r << 11 | g << 5 | b).to_le_bytes();
    [lo, hi, lo, hi, 0, 0, 0, 0]
}

/// Plain grey facing the camera, its frame's tangent along +x (u) and bitangent
/// along +y (v decreasing, as the square's coordinates run) when `sign` is -1, with a
/// normal map.
fn grey_mapped(sign: f32) -> impl Fn(&Geometry) -> Section {
    move |g| {
        let mut g = g.clone();
        let frame = Frame {
            normal: [0.0, 0.0, -1.0],
            tangent: [1.0, 0.0, 0.0],
            sign,
        };
        g.frames = Some(vec![frame; g.positions.len()]);
        Section {
            normal_map: Some([9; 16]),
            ..grey(&g)
        }
    }
}

#[test]
fn a_normal_map_bends_the_mesh_normal() {
    let no_texture = |_: &[u8; 16]| unreachable!();
    let (flat, _) = middle(grey, no_texture);
    let map = |sign, block| {
        let (m, missing) = middle(grey_mapped(sign), |_| Ok(bc1(0x36, block)));
        assert_eq!(missing, []);
        m
    };
    let close = |a: [u8; 4], b: [u8; 4]| a.iter().zip(&b).all(|(x, y)| x.abs_diff(*y) <= 2);
    // Red and green a half: flat.
    let level = map(1.0, solid(16, 32, 0));
    assert!(close(level, flat), "{level:?} {flat:?}");
    // Red 60 degrees along the tangent: lit as a mesh normal turned as much.
    let s = 60f32.to_radians();
    let (turned, _) = middle(grey_facing([s.sin(), 0.0, -s.cos()]), no_texture);
    let red = map(1.0, solid(29, 32, 0));
    assert!(close(red, turned), "{red:?} {turned:?}");
    // Green towards v decreasing (up here): more sky than towards v increasing.
    let (up, down) = (map(-1.0, solid(16, 55, 0)), map(-1.0, solid(16, 8, 0)));
    assert!(up[2] > down[2] + 10, "{up:?} {down:?}");
    // With the bitangent the other way, the other way.
    assert_eq!(map(1.0, solid(16, 55, 0)), down);
    // A grey stand-in for a missing map is flat.
    let (m, missing) = middle(grey_mapped(1.0), |_| Ok(bc1(0x3A, RED)));
    assert!(close(m, flat), "{m:?} {flat:?}");
    assert_eq!(missing.len(), 1);
}

/// Far vegetation (`Shading::Vista`) on the square, grey, its frame's normal
/// `normal` (towards the camera: -z) and its tangent along +x with `sign`, with a
/// normal map.
fn vista(normal: [f32; 3], sign: f32, shading: Shading) -> impl Fn(&Geometry) -> Section {
    move |g| {
        let mut g = g.clone();
        let frame = Frame {
            normal,
            tangent: [1.0, 0.0, 0.0],
            sign,
        };
        g.frames = Some(vec![frame; g.positions.len()]);
        Section {
            normal_map: Some([9; 16]),
            ..textured(1, shading)(&g)
        }
    }
}

#[test]
fn far_vegetation_takes_its_normal_maps_blue_and_mirrors_it_behind() {
    let draw = |section, map: [u8; 8]| {
        let (m, missing) = middle(section, |id| {
            Ok(if *id == [9; 16] {
                bc1(0x36, map)
            } else {
                bc1(0x37, solid(16, 32, 16))
            })
        });
        assert_eq!(missing, []);
        m
    };
    let front = [0.0, 0.0, -1.0];
    // Blue whole: as flat as a leaf's map whose blue is made up.
    let flat = draw(vista(front, 1.0, Shading::Cutout), solid(16, 32, 0));
    let whole = draw(vista(front, 1.0, Shading::Vista), solid(16, 32, 31));
    assert!(
        whole.iter().zip(&flat).all(|(a, b)| a.abs_diff(*b) <= 2),
        "{whole:?} {flat:?}"
    );
    // Blue none: the normal points into the card, away from the sun.
    let none = draw(vista(front, 1.0, Shading::Vista), solid(16, 32, 0));
    assert!(none[0] + 20 < whole[0], "{none:?} {whole:?}");
    // Green 60 degrees up the bitangent, seen from behind: mirrored across the card,
    // lit as the same map seen from the front (whose bitangent then runs the other
    // way), not turned around as a leaf's normal is.
    let up = solid(16, 59, 16);
    // The bitangent runs up here: the mirrored normal still points up, tinted by
    // the sky's blue; the leaf's, turned around, points down.
    let behind = draw(vista([0.0, 0.0, 1.0], 1.0, Shading::Vista), up);
    assert_eq!(behind, draw(vista(front, -1.0, Shading::Vista), up));
    let leaf = draw(vista([0.0, 0.0, 1.0], 1.0, Shading::Cutout), up);
    let sky = |p: [u8; 4]| i32::from(p[2]) - i32::from(p[0]);
    assert!(sky(behind) > sky(leaf) + 10, "{behind:?} {leaf:?}");
}

#[test]
fn a_vista_structure_makes_its_normals_z_up_as_its_program_does() {
    let draw = |shading, map: [u8; 8]| {
        let (m, missing) = middle(vista([0.0, 0.0, -1.0], 1.0, shading), |id| {
            Ok(if *id == [9; 16] {
                bc1(0x36, map)
            } else {
                bc1(0x37, solid(16, 32, 16))
            })
        });
        assert_eq!(missing, []);
        m
    };
    // A flat map: as a leaf's.
    let flat = solid(16, 32, 0);
    let (structure, leaf) = (draw(Shading::Structure, flat), draw(Shading::Cutout, flat));
    assert!(
        structure
            .iter()
            .zip(&leaf)
            .all(|(a, b)| a.abs_diff(*b) <= 2),
        "{structure:?} {leaf:?}"
    );
    // Red at 0.87 along the tangent: z 1 − xy (1 here), so 41 degrees off the mesh's
    // normal, where a leaf's √(1 − x²) leans it 60.
    let red = solid(29, 32, 0);
    let (structure, leaf) = (draw(Shading::Structure, red), draw(Shading::Cutout, red));
    assert!(
        structure.iter().zip(&leaf).any(|(a, b)| a.abs_diff(*b) > 4),
        "{structure:?} {leaf:?}"
    );
}

/// The square at 5 m turned 45 degrees about y, its +u side towards the camera, red
/// on its left half and green on its right, with a flat normal map whose blue is 1;
/// the middle pixel, drawn as `shading`.
fn turned_halves(shading: Shading) -> [u8; 4] {
    let gpu = Gpu::new_headless().unwrap();
    let (mut zone, mut square) = square_zone(&[5.0]);
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let t = &mut zone.placements[0].transform;
    t.right = [s, 0.0, -s];
    t.forward = [s, 0.0, s];
    // The bitangent along +y, v decreasing, as the square's coordinates run.
    let frame = Frame {
        normal: [0.0, 0.0, -1.0],
        tangent: [1.0, 0.0, 0.0],
        sign: -1.0,
    };
    square.frames = Some(vec![frame; square.positions.len()]);
    let section = Section {
        geometry: square,
        texture: Some([1; 16]),
        normal_map: Some([9; 16]),
        shading,
        ..Section::default()
    };
    let scene = scene::build(&zone, |_| Ok(Model::whole(vec![section.clone()])));
    // Red (index 0) in the first two texels of every row, green (1) in the others.
    const HALVES: [u8; 8] = [0x00, 0xF8, 0xE0, 0x07, 0x50, 0x50, 0x50, 0x50];
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |id| {
            Ok(if *id == [9; 16] {
                bc1(0x36, solid(16, 32, 31))
            } else {
                bc1(0x37, HALVES)
            })
        },
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(renderer.missing, []);
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &LIGHT),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &LIGHT, inputs),
        )
        .unwrap();
    pixel(&rgba, W / 2, H / 2)
}

#[test]
fn parallax_moves_the_colour_towards_the_eye_where_the_blue_stands_out() {
    let parallax = |height, neutral| {
        Shading::Parallax(scene::Parallax {
            height,
            steps: [16.0, 32.0],
            neutral,
            tint: [1.0; 3],
            cover: None,
        })
    };
    let green = |p: [u8; 4]| i32::from(p[1]) - i32::from(p[0]);
    // The middle of the square is where its halves meet.
    let plain = turned_halves(Shading::Colour);
    // Standing out half the height (blue 1 over a neutral half), seen 45 degrees from
    // +u: a twentieth of the square towards +u, into the green.
    let raised = turned_halves(parallax(1.0, 0.5));
    assert!(green(raised) > green(plain) + 20, "{raised:?} {plain:?}");
    // A height below zero sinks it: towards the red.
    let sunken = turned_halves(parallax(-1.0, 0.5));
    assert!(green(sunken) + 20 < green(plain), "{sunken:?} {plain:?}");
    // A blue that is the neutral one lies on the surface: nothing moves.
    let level = turned_halves(parallax(1.0, 1.0));
    assert!(
        level.iter().zip(&plain).all(|(a, b)| a.abs_diff(*b) <= 2),
        "{level:?} {plain:?}"
    );
}

#[test]
fn draws_a_placed_mesh_where_the_camera_sees_it() {
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[5.0]);
    let section = Section {
        geometry: square,
        ..Section::default()
    };
    let scene = scene::build(&zone, |_| Ok(Model::whole(vec![section.clone()])));
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |_| unreachable!(),
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;

    // Straight at it: the middle is lit grey, a corner is the black background.
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &LIGHT),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &LIGHT, inputs),
        )
        .unwrap();
    let middle = pixel(&rgba, W / 2, H / 2);
    assert!(middle[0] > 40 && middle[3] == 255, "middle {middle:?}");
    assert_eq!(pixel(&rgba, 0, 0), [0, 0, 0, 255]);

    // Turned away: nothing.
    let away = Camera::new([0.0; 3], 180.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &away, extent, &LIGHT),
            |cmd, inputs| renderer.post(cmd, &away, extent, &LIGHT, inputs),
        )
        .unwrap();
    assert!(rgba.chunks(4).all(|p| p == [0, 0, 0, 255]));
}

/// A grading LUT giving every colour `to`.
fn flat_lut(to: [f32; 3]) -> Vec<u32> {
    frostbite::lighting::Grading::NEUTRAL.bake(Some(&vec![to; frostbite::lighting::LUT_TEXELS]))
}

#[test]
fn a_mesh_is_graded_by_the_two_times_luts_blended() {
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[5.0]);
    let section = Section {
        geometry: square,
        ..Section::default()
    };
    let mut scene = scene::build(&zone, |_| Ok(Model::whole(vec![section.clone()])));
    // Time 0 grades everything red, time 1 blue.
    scene.grades = [flat_lut([1.0, 0.0, 0.0]), flat_lut([0.0, 0.0, 1.0])].concat();
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |_| unreachable!(),
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let mut at = |grade| {
        let light = Light { grade, ..LIGHT };
        let rgba = target
            .render_layered(
                |_| {},
                |cmd| renderer.record(cmd, &camera, extent, &light),
                |cmd, inputs| renderer.post(cmd, &camera, extent, &light, inputs),
            )
            .unwrap();
        pixel(&rgba, W / 2, H / 2)
    };
    assert_eq!(at((0, 1, 0.0)), [255, 0, 0, 255]);
    assert_eq!(at((0, 1, 1.0)), [0, 0, 255, 255]);
    assert_eq!(at((1, 0, 0.0)), [0, 0, 255, 255]);
    // Halfway: half of each, as the LUTs give it (encoded).
    let half = at((0, 1, 0.5));
    assert!(
        half[0].abs_diff(128) <= 2 && half[2].abs_diff(128) <= 2,
        "{half:?}"
    );
}

#[test]
fn a_placed_instance_is_drawn_and_culled_where_it_is_moved() {
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[]);
    let section = Section {
        geometry: square,
        ..Section::default()
    };
    // A car: placed after the zone's meshes (here none), 5 m ahead.
    let mut scene = scene::build(&zone, |_| unreachable!());
    let mut ahead = Transform::IDENTITY;
    ahead.trans = [0.0, 0.0, 5.0];
    let i = scene::place(&mut scene, "car", Model::whole(vec![section]), &ahead).unwrap();
    assert_eq!((i, scene.instances.len(), scene.bounds), (0, 1, None));
    let local = cull::local_bounds(&scene, i).unwrap();
    assert_eq!(local, [[-1.0, -1.0, 0.0], [1.0, 1.0, 0.0]]);
    let mut renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |_| unreachable!(),
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let front = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let back = Camera::new([0.0; 3], 180.0, 0.0, W, H);
    let mut draw = |renderer: &mut ZoneRenderer, camera: &Camera| {
        let moves = renderer.take_moves();
        let renderer = &*renderer;
        let rgba = target
            .render_layered(
                |cmd| renderer.upload_moves(cmd, &moves),
                |cmd| renderer.record(cmd, camera, extent, &LIGHT),
                |cmd, inputs| renderer.post(cmd, camera, extent, &LIGHT, inputs),
            )
            .unwrap();
        pixel(&rgba, W / 2, H / 2)[0] > 40
    };
    assert!(draw(&mut renderer, &front));
    assert!(!draw(&mut renderer, &back));
    // Moved behind the camera: drawn there (its box moved too, or it would be culled
    // where it was), gone from ahead.
    let mut behind = Transform::IDENTITY;
    behind.trans = [0.0, 0.0, -5.0];
    renderer.move_instance(i, scene::instance(&behind), &local);
    assert!(draw(&mut renderer, &back));
    assert!(!draw(&mut renderer, &front));
}

/// A window in one zone before a wall in another, and a car in none: drawn as the scene
/// is whole, the window over the wall though its zone is drawn first, and the car where
/// it is moved by its index.
#[test]
fn a_scene_drawn_by_zone_looks_as_it_does_whole() {
    let gpu = Gpu::new_headless().unwrap();
    let (mut zone, square) = square_zone(&[4.0, 5.0]);
    let wall = zone.meshes[0].clone();
    zone.meshes.push(wall);
    zone.placements[1].mesh = 1;
    let section = |shading| Section {
        geometry: Geometry {
            colours: Some(vec![[255; 4]; 4]),
            ..square.clone()
        },
        shading,
        ..Section::default()
    };
    let mut loaded = 0;
    let mut scene = scene::build(&zone, |_| {
        loaded += 1;
        Ok(Model::whole(vec![section(match loaded {
            1 => Shading::Glass { tint: 0.5 },
            _ => Shading::Solid {
                colour: [0.8, 0.1, 0.1],
            },
        })]))
    });
    let mut behind = Transform::IDENTITY;
    behind.trans = [0.0, 0.0, -5.0];
    let paint = section(Shading::Solid {
        colour: [0.1, 0.1, 0.9],
    });
    let car = scene::place(&mut scene, "car", Model::whole(vec![paint]), &behind).unwrap();
    let local = cull::local_bounds(&scene, car).unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let mut draw = |zones: &[u32], parts: usize| {
        scene.zones = zones.to_vec();
        let mut renderer = ZoneRenderer::new(
            &gpu,
            &scene,
            Target::COLOR_FORMAT,
            |_| unreachable!(),
            &[],
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
        assert_eq!(renderer.part_bytes().len(), parts);
        let mut frame = |renderer: &mut ZoneRenderer| {
            let moves = renderer.take_moves();
            let renderer = &*renderer;
            target
                .render_layered(
                    |cmd| renderer.upload_moves(cmd, &moves),
                    |cmd| renderer.record(cmd, &camera, extent, &LIGHT),
                    |cmd, inputs| renderer.post(cmd, &camera, extent, &LIGHT, inputs),
                )
                .unwrap()
        };
        let still = frame(&mut renderer);
        let mut ahead = Transform::IDENTITY;
        ahead.trans = [0.0, 0.0, 3.0];
        renderer.move_instance(car, scene::instance(&ahead), &local);
        [still, frame(&mut renderer)]
    };
    let whole = draw(&[], 1);
    let [still, moved] = [0, 1].map(|i| pixel(&whole[i], W / 2, H / 2));
    assert!(
        still[0] > still[2] + 20,
        "the wall through the window: {still:?}"
    );
    assert!(moved[2] > moved[0] + 20, "the car before both: {moved:?}");
    // The window's zone first, then last.
    assert_eq!(draw(&[0, 1], 3), whole);
    assert_eq!(draw(&[1, 0], 3), whole);
}

/// A BC1 texture `size` texels square, its one mip red above its middle row and blue
/// below.
fn red_over_blue(size: u16) -> Loaded {
    let (_, mut texture, _) = bc1(0x37, RED);
    let half = (usize::from(size) / 4).pow(2) / 2;
    let mut blocks = RED.repeat(half);
    blocks.extend(solid(0, 0, 31).repeat(half));
    (texture.width, texture.height) = (size, size);
    texture.mip_sizes = vec![blocks.len() as u32];
    ("red over blue".into(), texture, blocks.into())
}

/// A zone made on another thread and taken in a piece a frame: not drawn until all of it
/// is there, then as if loaded with the rest, its lamp too; dropped, as if it had never
/// been. Its texture is larger than a piece, and one the first zone has isn't read again.
#[test]
fn a_zone_that_comes_in_pieces_is_drawn_as_one_loaded_and_goes() {
    let gpu = Gpu::new_headless().unwrap();
    const SHARED: [u8; 16] = [1; 16];
    const OWN: [u8; 16] = [2; 16];
    // A small square ahead of a larger one, each a mesh of its own.
    let scene_of = |meshes: &[([u8; 16], f32)]| {
        let (mut zone, square) = square_zone(&meshes.iter().map(|m| m.1).collect::<Vec<_>>());
        zone.meshes = vec![zone.meshes[0].clone(); meshes.len()];
        for (i, p) in zone.placements.iter_mut().enumerate() {
            p.mesh = i;
        }
        let mut next = meshes.iter();
        scene::build(&zone, |_| {
            let (texture, _) = next.next().unwrap();
            let mut section = textured(0, Shading::Colour)(&square);
            section.texture = Some(*texture);
            let mut shared = section.clone();
            shared.texture = Some(SHARED);
            for p in &mut shared.geometry.positions {
                p[0] += 2.0;
            }
            Ok(Model::whole(vec![section, shared]))
        })
    };
    let lamp = frostbite::lights::Light {
        position: [0.0, 0.0, 2.0],
        model: [0.0; 3],
        direction: [0.0, 0.0, 1.0],
        colour: [1.0; 3],
        candela: 3.0,
        radius: 20.0,
        cos_inner: -1.0,
        cos_outer: -1.0,
        right: [1.0, 0.0, 0.0],
        profile: None,
    };
    let lit = Light {
        sun_light: [0.2; 3],
        lamps: 0.5,
        ..LIGHT
    };
    let load = |guid: &[u8; 16]| match *guid {
        OWN => Ok(red_over_blue(8192)),
        _ => Ok(bc1(0x37, solid(0, 63, 0))),
    };
    let renderer = |scene: &scene::Scene| {
        let (detail, far) = (Vec::new(), Vec::new());
        ZoneRenderer::new(&gpu, scene, Target::COLOR_FORMAT, load, &[], detail, far).unwrap()
    };
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let mut frame = |r: &mut ZoneRenderer| {
        let came = r.advance();
        let moves = r.take_moves();
        let r = &*r;
        let drawn = target
            .render_layered(
                |cmd| r.upload_moves(cmd, &moves),
                |cmd| r.record(cmd, &camera, extent, &lit),
                |cmd, inputs| r.post(cmd, &camera, extent, &lit, inputs),
            )
            .unwrap();
        (came, drawn)
    };

    let first = scene_of(&[(SHARED, 8.0)]);
    let mut own = scene_of(&[(OWN, 5.0)]);
    own.lights = vec![lamp];
    let mut whole = scene_of(&[(SHARED, 8.0), (OWN, 5.0)]);
    whole.lights = vec![lamp];
    let (_, alone) = frame(&mut renderer(&first));
    let (_, both) = frame(&mut renderer(&whole));
    let [above, below] = [H / 2 - 2, H / 2 + 2].map(|y| pixel(&both, W / 2, y));
    assert!(above[0] > above[2] + 50 && below[2] > below[0] + 50);

    let mut first = first;
    first.zones = vec![0];
    let mut r = renderer(&first);
    let mut maker = r.zone_maker(&first, vec![(0, Vec::new())]).unwrap();
    let own = std::sync::Arc::new(own);
    // What is drawn before it comes: the second time, still lit by its lamp.
    let mut before = alone.clone();
    for _ in 0..2 {
        // Not in a scope, which would wait for it for ever if a check below failed.
        let own = own.clone();
        let made = std::thread::spawn(move || {
            let mut read = Vec::new();
            let load = |guid: &[u8; 16]| {
                read.push(*guid);
                load(guid)
            };
            let detail = || (Vec::new(), Vec::new());
            let made = maker.make(7, &own, &[0], load, &[], detail).unwrap();
            (maker, made, read)
        });
        let mut frames = 0;
        let drawn = loop {
            let ((came, _), drawn) = frame(&mut r);
            if came.is_some() {
                assert_eq!(came, Some(7));
                break drawn;
            }
            assert!(drawn == before, "drawn before all of it was there");
            frames += 1;
            assert!(frames < 100_000, "it never came");
        };
        assert!(drawn == both, "not as loaded whole");
        assert!(frames >= 4, "32 MiB in {frames} frames");
        let (back, made, read) = made.join().unwrap();
        maker = back;
        assert_eq!((made.missing, read), (vec![], vec![OWN]));
        assert!(made.texture_bytes >= 32 << 20 && made.bytes > 0);
        assert_eq!(r.zones().collect::<Vec<_>>(), [0, 7]);
        r.drop_zone(7);
        assert_eq!(r.zones().collect::<Vec<_>>(), [0]);
        // Its memory comes back once the frames that may read it are done.
        let mut trash = Vec::new();
        for _ in 0..4 {
            let ((_, freed), drawn) = frame(&mut r);
            trash.extend(freed);
            before = drawn;
        }
        assert_eq!(trash.len(), 2, "the zone, and the lamps before it");
    }
    assert!(before != alone, "its lamp goes with the next zone's coming");
    let made = std::thread::spawn(move || {
        let detail = || (Vec::new(), Vec::new());
        maker.make(8, &scene::Scene::default(), &[0], load, &[], detail)
    });
    while frame(&mut r).0.0.is_none() {}
    made.join().unwrap().unwrap();
    assert!(frame(&mut r).1 == alone, "not as before it came");
}

/// A lamp in a zone, hit: gone from where it stood, and its light out.
#[test]
fn what_breaks_falls_and_its_light_goes_out() {
    let gpu = Gpu::new_headless().unwrap();
    // A wall, and before it a lamp that breaks.
    let (mut zone, square) = square_zone(&[6.0, 3.0]);
    zone.meshes.push(zone.meshes[0].clone());
    zone.placements[1].mesh = 1;
    zone.placements[1].meets = frostbite::level::Meets::Breaks(Default::default());
    let section = Section {
        geometry: Geometry {
            colours: Some(vec![[255; 4]; 4]),
            ..square
        },
        shading: Shading::Solid {
            colour: [0.5, 0.5, 0.5],
        },
        ..Section::default()
    };
    let mut scene = scene::build(&zone, |_| Ok(Model::whole(vec![section.clone()])));
    let lamp = |model: [f32; 3]| frostbite::lights::Light {
        position: [0.0, 0.0, 4.0],
        model,
        direction: [0.0, 0.0, 1.0],
        colour: [1.0; 3],
        candela: 3.0,
        radius: 20.0,
        cos_inner: -1.0,
        cos_outer: -1.0,
        right: [1.0, 0.0, 0.0],
        profile: None,
    };
    let lit = Light {
        sun_light: [0.2; 3],
        lamps: 0.5,
        ..LIGHT
    };
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let mut drawn = |scene: &scene::Scene, fall: Option<&Transform>| {
        let mut r = ZoneRenderer::new(
            &gpu,
            scene,
            Target::COLOR_FORMAT,
            |_| unreachable!(),
            &[],
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
        if let Some(fall) = fall {
            r.fell([0.0, 0.0, 3.0], fall);
        }
        let moves = r.take_moves();
        target
            .render_layered(
                |cmd| r.upload_moves(cmd, &moves),
                |cmd| r.record(cmd, &camera, extent, &lit),
                |cmd, inputs| r.post(cmd, &camera, extent, &lit, inputs),
            )
            .unwrap()
    };
    let mut wall = scene.clone();
    wall.draws.retain(|d| d.first_instance == 0);
    let dark = drawn(&wall, None);
    let mut away = Transform::IDENTITY;
    away.trans = [0.0, -50.0, 0.0];
    for zones in [vec![], vec![0, 1]] {
        scene.zones = zones;
        // Its own lamp's goes out; one of another model's stays.
        scene.lights = vec![lamp([0.0, 0.0, 3.0])];
        assert!(drawn(&scene, None) != dark);
        assert!(drawn(&scene, Some(&away)) == dark);
        scene.lights = vec![lamp([0.0, 0.0, 6.0])];
        assert!(drawn(&scene, Some(&away)) != dark);
    }
}

/// A lamp masked by an IES profile lights only where its profile does: here the half
/// of its beam toward its `right` (columns 0 to 360° from facing away from it), and
/// with `right` turned round, the other half.
#[test]
fn an_ies_profile_masks_its_lamp() {
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[6.0]);
    let section = Section {
        geometry: Geometry {
            colours: Some(vec![[255; 4]; 4]),
            ..square
        },
        shading: Shading::Solid {
            colour: [0.5, 0.5, 0.5],
        },
        ..Section::default()
    };
    let mut scene = scene::build(&zone, |_| Ok(Model::whole(vec![section.clone()])));
    let profile = [7; 16];
    scene.profiles = vec![(
        profile,
        frostbite::lights::Ies {
            columns: 8,
            rows: 2,
            lumens: 1.0,
            peak: 1.0,
            // Lit from 135 to 225° (toward `right`), dark from -45 to 45°.
            values: [0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0].repeat(2),
        },
    )];
    let lamp = |right: [f32; 3], profile: Option<[u8; 16]>| frostbite::lights::Light {
        position: [0.0, 0.0, 4.0],
        model: [0.0; 3],
        direction: [0.0, 0.0, 1.0],
        colour: [1.0; 3],
        candela: 3.0,
        radius: 20.0,
        cos_inner: -1.0,
        cos_outer: -1.0,
        right,
        profile,
    };
    let lit = Light {
        sun_light: [0.2; 3],
        lamps: 0.5,
        ..LIGHT
    };
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let mut sides = |lights: Vec<frostbite::lights::Light>| {
        let mut scene = scene.clone();
        scene.lights = lights;
        let r = ZoneRenderer::new(
            &gpu,
            &scene,
            Target::COLOR_FORMAT,
            |_| unreachable!(),
            &[],
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
        let drawn = target
            .render_layered(
                |_| {},
                |cmd| r.record(cmd, &camera, extent, &lit),
                |cmd, inputs| r.post(cmd, &camera, extent, &lit, inputs),
            )
            .unwrap();
        [W / 2 - 3, W / 2 + 3].map(|x| pixel(&drawn, x, H / 2)[0])
    };
    let dark = sides(Vec::new());
    let open = sides(vec![lamp([1.0, 0.0, 0.0], None)]);
    assert!(
        open[0] > dark[0] + 20 && open[1] > dark[1] + 20,
        "{open:?} {dark:?}"
    );
    let near = |a: u8, b: u8| a.abs_diff(b) <= 2;
    let x = sides(vec![lamp([1.0, 0.0, 0.0], Some(profile))]);
    let turned = sides(vec![lamp([-1.0, 0.0, 0.0], Some(profile))]);
    assert!(
        (near(x[0], dark[0]) && near(x[1], open[1]))
            || (near(x[0], open[0]) && near(x[1], dark[1])),
        "{x:?} {open:?} {dark:?}"
    );
    assert!(
        near(turned[0], x[1]) && near(turned[1], x[0]),
        "{turned:?} {x:?}"
    );
    // A profile the scene doesn't have: unmasked.
    assert_eq!(sides(vec![lamp([1.0, 0.0, 0.0], Some([8; 16]))]), open);
}

/// A lamp in a zone, hit, in pieces: put away, and its one piece, held where it stood but
/// drawn nowhere, drawn where the lamp was looks as the lamp did.
#[test]
fn what_breaks_is_drawn_as_its_pieces() {
    use frostbite::level::Meets;
    let gpu = Gpu::new_headless().unwrap();
    let (mut zone, square) = square_zone(&[6.0, 3.0]);
    zone.meshes.push(zone.meshes[0].clone());
    zone.meshes.push(frostbite::level::Mesh {
        name: "lamp_dc_mesh".into(),
        ..zone.meshes[0].clone()
    });
    zone.placements[1].mesh = 1;
    zone.placements[1].meets = Meets::Breaks(Default::default());
    let pieces = [3; 16];
    zone.placements.push(frostbite::level::Placement {
        mesh: 2,
        meets: Meets::Piece { pieces, part: 0 },
        ..zone.placements[1]
    });
    let section = Section {
        geometry: Geometry {
            colours: Some(vec![[255; 4]; 4]),
            ..square
        },
        shading: Shading::Solid {
            colour: [0.5, 0.5, 0.5],
        },
        ..Section::default()
    };
    let mut scene = scene::build(&zone, |_| Ok(Model::whole(vec![section.clone()])));
    let standing = zone.placements[1].transform;
    let origin = standing.trans;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let mut drawn = |scene: &scene::Scene, act: &dyn Fn(&mut ZoneRenderer)| {
        let mut r = ZoneRenderer::new(
            &gpu,
            scene,
            Target::COLOR_FORMAT,
            |_| unreachable!(),
            &[],
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
        act(&mut r);
        let moves = r.take_moves();
        target
            .render_layered(
                |cmd| r.upload_moves(cmd, &moves),
                |cmd| r.record(cmd, &camera, extent, &LIGHT),
                |cmd, inputs| r.post(cmd, &camera, extent, &LIGHT, inputs),
            )
            .unwrap()
    };
    let mut wall = scene.clone();
    wall.draws.retain(|d| d.first_instance == 0);
    let bare = drawn(&wall, &|_| {});
    for zones in [vec![], vec![0, 1, 1]] {
        scene.zones = zones;
        let whole = drawn(&scene, &|_| {});
        assert!(whole != bare, "the lamp isn't drawn");
        let put_away = |r: &mut ZoneRenderer| r.fell(origin, &scene::HIDDEN);
        assert!(
            drawn(&scene, &put_away) == bare,
            "its piece is drawn before it is placed"
        );
        let in_pieces = |r: &mut ZoneRenderer| {
            assert_eq!(r.shards_held(origin, pieces), 1);
            assert_eq!(r.shards_held([9.0; 3], pieces), 0);
            r.fell(origin, &scene::HIDDEN);
            r.place_shard(origin, pieces, 0, 0, &standing);
            // One not held is passed over.
            r.place_shard(origin, pieces, 0, 1, &standing);
            r.place_shard(origin, pieces, 1, 0, &standing);
        };
        assert!(
            drawn(&scene, &in_pieces) == whole,
            "its piece isn't where it stood"
        );
    }
}

/// A car made after the scene was drawn, as a part of its own: drawn where its instance is
/// moved by its part and index; the same index of the scene's own, which has none, or of a
/// part not drawn, is passed over.
#[test]
fn a_part_that_came_has_its_instance_moved() {
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[]);
    let first = scene::build(&zone, |_| unreachable!());
    let mut car = scene::build(&zone, |_| unreachable!());
    let mut ahead = Transform::IDENTITY;
    ahead.trans = [0.0, 0.0, 5.0];
    let section = Section {
        geometry: square,
        ..Section::default()
    };
    let i = scene::place(&mut car, "car", Model::whole(vec![section]), &ahead).unwrap();
    let local = cull::local_bounds(&car, i).unwrap();
    let (detail, far) = (Vec::new(), Vec::new());
    let load = |_: &[u8; 16]| -> frostbite::Result<Loaded> { unreachable!() };
    let mut r =
        ZoneRenderer::new(&gpu, &first, Target::COLOR_FORMAT, load, &[], detail, far).unwrap();
    let mut maker = r.zone_maker(&first, Vec::new()).unwrap();
    let made = std::thread::spawn(move || {
        let detail = || (Vec::new(), Vec::new());
        maker.make(7, &car, &[], load, &[], detail).map(|_| ())
    });
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let front = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let back = Camera::new([0.0; 3], 180.0, 0.0, W, H);
    let mut draw = |r: &mut ZoneRenderer, camera: &Camera| {
        let (came, _) = r.advance();
        let moves = r.take_moves();
        let r = &*r;
        let rgba = target
            .render_layered(
                |cmd| r.upload_moves(cmd, &moves),
                |cmd| r.record(cmd, camera, extent, &LIGHT),
                |cmd, inputs| r.post(cmd, camera, extent, &LIGHT, inputs),
            )
            .unwrap();
        (came, pixel(&rgba, W / 2, H / 2)[0] > 40)
    };
    let mut frames = 0;
    while draw(&mut r, &front).0.is_none() {
        frames += 1;
        assert!(frames < 100_000, "it never came");
    }
    made.join().unwrap().unwrap();
    assert!(draw(&mut r, &front).1 && !draw(&mut r, &back).1);
    let mut behind = Transform::IDENTITY;
    behind.trans = [0.0, 0.0, -5.0];
    let behind = scene::instance(&behind);
    r.move_instance(i, behind, &local);
    r.move_in(Some(8), i, behind, &local);
    assert!(draw(&mut r, &front).1 && !draw(&mut r, &back).1, "moved");
    r.move_in(Some(7), i, behind, &local);
    assert!(draw(&mut r, &back).1, "not moved behind");
    assert!(!draw(&mut r, &front).1, "still ahead");
}

/// A maker whose renderer is gone fails instead of waiting for it.
#[test]
fn a_zone_made_for_a_renderer_that_is_gone_fails() {
    let gpu = Gpu::new_headless().unwrap();
    let scene = scene::Scene::default();
    let (detail, far) = (Vec::new(), Vec::new());
    let load = |_: &[u8; 16]| Ok(red_over_blue(8192));
    let mut r =
        ZoneRenderer::new(&gpu, &scene, Target::COLOR_FORMAT, load, &[], detail, far).unwrap();
    let mut maker = r.zone_maker(&scene, Vec::new()).unwrap();
    drop(r);
    let scene = scene::Scene {
        textures: vec![[2; 16]],
        ..scene
    };
    let detail = || (Vec::new(), Vec::new());
    assert!(maker.make(1, &scene, &[], load, &[], detail).is_err());
}

#[test]
fn a_moving_light_lights_what_its_beam_reaches_where_it_is_moved() {
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[5.0]);
    let section = Section {
        geometry: square,
        ..Section::default()
    };
    let mut scene = scene::build(&zone, |_| Ok(Model::whole(vec![section.clone()])));
    // A spot light 1 m ahead of the camera, its 40 degree beam on the square.
    let beam = frostbite::lights::Light {
        position: [0.0, 0.0, 1.0],
        model: [0.0; 3],
        direction: [0.0, 0.0, 1.0],
        colour: [1.0; 3],
        candela: 400.0,
        radius: 20.0,
        cos_inner: 1.0,
        cos_outer: 20f32.to_radians().cos(),
        right: [1.0, 0.0, 0.0],
        profile: None,
    };
    scene.moving_lights = vec![beam];
    let mut renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |_| unreachable!(),
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    // Night: no sun or sky, the lamps on.
    let night = Light {
        sun_light: [0.0; 3],
        sky: [0.0; 3],
        ground: 0.0,
        lamps: 1.0,
        ..LIGHT
    };
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let mut draw = |renderer: &mut ZoneRenderer| {
        let moves = renderer.take_moves();
        let renderer = &*renderer;
        let rgba = target
            .render_layered(
                |cmd| renderer.upload_moves(cmd, &moves),
                |cmd| renderer.record(cmd, &camera, extent, &night),
                |cmd, inputs| renderer.post(cmd, &camera, extent, &night, inputs),
            )
            .unwrap();
        pixel(&rgba, W / 2, H / 2)[0]
    };
    let lit = draw(&mut renderer);
    assert!(lit > 40, "lit {lit}");
    // Turned away: the square is dark.
    renderer.move_light(
        0,
        &frostbite::lights::Light {
            direction: [0.0, 0.0, -1.0],
            ..beam
        },
    );
    let away = draw(&mut renderer);
    assert!(away < 5, "turned away {away}");
    // A light the scene doesn't have, and one gone wrong, light nothing.
    renderer.move_light(1, &beam);
    renderer.move_light(
        0,
        &frostbite::lights::Light {
            position: [f32::NAN; 3],
            ..beam
        },
    );
    assert!(draw(&mut renderer) < 5);
    // Back on it.
    renderer.move_light(0, &beam);
    assert_eq!(draw(&mut renderer), lit);
}

#[test]
fn a_texture_colours_what_it_is_on() {
    let (m, missing) = middle(textured(1, Shading::Colour), |_| Ok(bc1(0x37, RED)));
    assert_eq!(missing, []);
    assert!(m[0] > 100 && m[1] < 20 && m[2] < 20, "middle {m:?}");
}

#[test]
fn a_cutout_leaves_out_what_its_alpha_does() {
    let (m, missing) = middle(textured(1, Shading::Cutout), |_| Ok(bc1(0x39, CLEAR)));
    assert_eq!(missing, []);
    assert_eq!(m, [0, 0, 0, 255]);
    // An opaque texel of a cutout is drawn.
    let (m, _) = middle(textured(1, Shading::Cutout), |_| Ok(bc1(0x39, RED)));
    assert!(m[0] > 100, "middle {m:?}");
}

#[test]
fn asphalt_is_its_textures_red_as_grey_times_its_tint() {
    let asphalt = Shading::Grey {
        tint: [1.0, 1.0, 0.5],
    };
    let (m, missing) = middle(textured(1, asphalt), |_| Ok(bc1(0x37, RED)));
    assert_eq!(missing, []);
    // Red's 1 in every channel, the blue halved (the sky adds a little blue back).
    assert!(m[0] > 100 && m[0] == m[1] && m[2] < m[1], "middle {m:?}");
}

#[test]
fn asphalt_shows_its_damaged_layer_where_the_mask_is_dark() {
    const WHITE: [u8; 8] = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    const BLACK: [u8; 8] = [0; 8];
    let asphalt = Shading::Asphalt(Asphalt {
        tint: [[0.4; 3]; 2],
        tiling: [[1.0; 2]; 2],
        blend: [0.17, 0.88],
        tyre: [0.5, 0.88],
        tyre_tint: [0.5; 3],
        bias: 0.21,
        detail: [[0.5; 3]; 5],
        edge: None,
        dirt: None,
    });
    let section = |g: &Geometry| Section {
        lod: 0,
        geometry: Geometry {
            uvs2: g.uvs.clone(),
            ..g.clone()
        },
        texture: Some([1; 16]),
        layers: [2, 3, 4, 5, 0, 0].map(|t| (t > 0).then_some([t; 16])),
        normal_map: None,
        shading: asphalt,
        painted: false,
    };
    // A white clean layer, a black damaged one, a full height, no noise; the mask's
    // red is `mask`.
    let draw = |mask| {
        middle(section, move |guid| {
            Ok(bc1(
                0x36,
                match guid[0] {
                    1 | 3 => WHITE,
                    4 => mask,
                    _ => BLACK,
                },
            ))
        })
    };
    let (clean, missing) = draw(RED);
    assert_eq!(missing, []);
    let (damaged, _) = draw(BLACK);
    // White tinted 0.4 (203 here), against black lifted to the darkest asphalt, 0.04
    // (57: lit and tonemapped, a grey of 0.04 is far from black).
    assert!(clean[0] > 180 && clean[0] == clean[1], "clean {clean:?}");
    assert!(
        damaged[0] < 80 && damaged[0] == damaged[1],
        "damaged {damaged:?}"
    );
}

/// The middle pixel of the square at 5 m drawn as asphalt with dirt (scene.rs, Dirt):
/// a white clean layer at full height, the mask `mask` (its green keeps the road), a
/// blue dirt at the height `dirt_height` (its normal map's blue, 0 to 31), the vertex
/// colour's red `red` (255 keeps the road).
fn dirt_over_asphalt(mask: [u8; 8], dirt_height: u16, red: u8) -> [u8; 4] {
    const WHITE: [u8; 8] = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    let frame = Frame {
        normal: [0.0, 0.0, -1.0],
        tangent: [1.0, 0.0, 0.0],
        sign: 1.0,
    };
    let asphalt = Shading::Asphalt(Asphalt {
        tint: [[0.4; 3]; 2],
        tiling: [[1.0; 2]; 2],
        blend: [0.17, 0.88],
        tyre: [0.5, 0.88],
        tyre_tint: [0.5; 3],
        bias: 0.21,
        detail: [[0.5; 3]; 5],
        edge: None,
        dirt: Some(Dirt {
            tint: [1.0; 3],
            tiling: [1.0; 2],
            height: [0.216, 0.815, 0.0],
        }),
    });
    let section = move |g: &Geometry| Section {
        lod: 0,
        geometry: Geometry {
            uvs2: g.uvs.clone(),
            colours: Some(vec![[red, 255, 255, 255]; 4]),
            frames: Some(vec![frame; 4]),
            ..g.clone()
        },
        texture: Some([1; 16]),
        layers: [2, 3, 4, 5, 6, 7].map(|t| Some([t; 16])),
        normal_map: Some([8; 16]),
        shading: asphalt,
        painted: false,
    };
    let (m, missing) = middle(section, move |guid| {
        Ok(bc1(
            0x36,
            match guid[0] {
                1 => WHITE,
                // Flat, at full height.
                3 | 6 => solid(16, 32, 31),
                4 => mask,
                7 => solid(0, 0, 31),
                8 => solid(16, 32, dirt_height),
                _ => [0; 8],
            },
        ))
    });
    assert_eq!(missing, []);
    m
}

#[test]
fn dirt_lies_over_asphalt_where_the_mask_and_its_height_say() {
    const WHITE: [u8; 8] = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    let grey = |m: [u8; 4]| m[0] > 150 && m[0] == m[1] && m[2].abs_diff(m[0]) < 20;
    let blue = |m: [u8; 4]| m[2] > m[0] + 60;
    // The mask's green white: the road, grey.
    let road = dirt_over_asphalt(WHITE, 31, 0);
    assert!(grey(road), "road {road:?}");
    // The mask's green black (red, its red keeping the clean layer): the dirt, blue.
    let dirt = dirt_over_asphalt(RED, 0, 0);
    assert!(blue(dirt), "dirt {dirt:?}");
    // The vertex colour's red keeps the road.
    let kept = dirt_over_asphalt(RED, 0, 255);
    assert!(grey(kept), "kept {kept:?}");
    // At half green, the dirt shows where it stands high, not where it lies low.
    let half = solid(31, 32, 0);
    let low = dirt_over_asphalt(half, 0, 0);
    let high = dirt_over_asphalt(half, 31, 0);
    assert!(grey(low), "low {low:?}");
    // Its blue is held to 0.4, as this shader's program holds its colour.
    assert!(
        high[2] > high[0] + 20 && high[0] < low[0] - 20,
        "high {high:?}, low {low:?}"
    );
}

#[test]
fn decals_blend_over_what_is_under_them() {
    let blue_paint = |opacity| Shading::Decal {
        select: [0.0, 1.0],
        opacity,
        colour: Some([0.0, 0.0, 1.0]),
        wet: scene::DecalWet::default(),
    };
    let (plain, _) = middle_of(|g| vec![grey(g)], |_| unreachable!());
    // Listed before the road it lies on, a decal is still drawn over it: half blue
    // paint (the texture's alpha, weighted by select, times the opacity) over grey,
    // blended in the scene's light before the tonemap (half the red light, 213 down
    // to 175).
    let (m, missing) = middle_of(
        |g| vec![textured(1, blue_paint(0.5))(g), grey(g)],
        |_| Ok(bc1(0x37, RED)),
    );
    assert_eq!(missing, []);
    assert!(
        m[2] > m[0] + 40 && m[0] < plain[0] - 30 && m[0] > 20,
        "middle {m:?}, grey {plain:?}"
    );
    // Opaque paint hides the grey.
    let (m, _) = middle_of(
        |g| vec![grey(g), textured(1, blue_paint(1.0))(g)],
        |_| Ok(bc1(0x37, RED)),
    );
    assert!(m[0] < 5 && m[2] > 100, "middle {m:?}");
    // Where the selected alpha is 0, nothing shows.
    let (m, _) = middle_of(
        |g| vec![grey(g), textured(1, blue_paint(1.0))(g)],
        |_| Ok(bc1(0x39, CLEAR)),
    );
    assert_eq!(m, plain);
}

/// A manhole ([`Shading::Parallax`], flat: no height) of colour texture 1 over grey,
/// its SMD texture 2, its flat normal map 9, the textures as `load` gives them.
fn manhole_over_grey(
    tint: f32,
    cover: Option<scene::Cover>,
    load: impl Fn(u8) -> Loaded,
) -> [u8; 4] {
    let manhole = move |g: &Geometry| {
        let parallax = scene::Parallax {
            height: 0.0,
            steps: [8.0, 8.0],
            neutral: 0.5,
            tint: [tint; 3],
            cover,
        };
        let mut layers = [None; 6];
        layers[0] = Some([2; 16]);
        // Facing the camera; a normal map needs the frame.
        let frame = Frame {
            normal: [0.0, 0.0, -1.0],
            tangent: [1.0, 0.0, 0.0],
            sign: -1.0,
        };
        let geometry = Geometry {
            frames: Some(vec![frame; g.positions.len()]),
            ..g.clone()
        };
        Section {
            layers,
            normal_map: Some([9; 16]),
            ..textured(1, Shading::Parallax(parallax))(&geometry)
        }
    };
    let (m, missing) = middle_of(
        |g| vec![manhole(g), grey(g)],
        |id| {
            Ok(match id[0] {
                9 => bc1(0x36, solid(16, 32, 31)),
                k => load(k),
            })
        },
    );
    assert_eq!(missing, []);
    m
}

#[test]
fn a_manhole_blends_over_the_road_by_its_alpha_or_its_smds_blue() {
    let (plain, _) = middle_of(|g| vec![grey(g)], |_| unreachable!());
    let red = |k| bc1(0x37, if k == 1 { RED } else { CLEAR });
    let clear = |_| bc1(0x39, CLEAR);
    let by = |select, opacity| {
        Some(scene::Cover {
            select,
            opacity,
            pool: scene::WATER_COLOUR,
        })
    };
    // `…_noopacity`: opaque red, listed before the grey and still over it…
    let opaque = manhole_over_grey(1.0, None, red);
    assert!(opaque[0] > 100 && opaque[1] < 5, "{opaque:?}");
    // …and its tint darkens it.
    let tinted = manhole_over_grey(0.4, None, red);
    assert!(
        u16::from(tinted[0]) + 30 < u16::from(opaque[0]),
        "{tinted:?} {opaque:?}"
    );
    // Covering by the colour's alpha: opaque where it is 1, the grey whole where 0.
    assert_eq!(manhole_over_grey(1.0, by([1.0, 0.0], 1.0), red), opaque);
    assert_eq!(manhole_over_grey(1.0, by([1.0, 0.0], 1.0), clear), plain);
    // Half the opacity: between the red and the grey.
    let half = manhole_over_grey(1.0, by([1.0, 0.0], 0.5), red);
    assert!(
        half[1] > opaque[1] + 30 && half[1] + 10 < plain[1] && half[0] > plain[0],
        "{half:?} {opaque:?} {plain:?}"
    );
    // Covering by the SMD's blue: its clear SMD (blue 0) leaves the grey whole,
    // whatever the colour's alpha.
    assert_eq!(manhole_over_grey(1.0, by([0.0, 1.0], 1.0), red), plain);
}

#[test]
fn a_rotor_blur_blends_its_own_colour_by_its_alpha() {
    // Its vertex colour, black, weighs nothing: the alpha alone does.
    let blur = |g: &Geometry| Section {
        geometry: Geometry {
            colours: Some(vec![[0, 0, 0, 255]; g.positions.len()]),
            ..g.clone()
        },
        ..textured(1, Shading::Blend)(g)
    };
    let (plain, _) = middle_of(|g| vec![grey(g)], |_| unreachable!());
    let (red, _) = middle_of(
        |g| vec![textured(1, Shading::Colour)(g)],
        |_| Ok(bc1(0x37, RED)),
    );
    // Listed before the grey, an opaque texel is still drawn over it, in its colour.
    let (m, missing) = middle_of(|g| vec![blur(g), grey(g)], |_| Ok(bc1(0x37, RED)));
    assert_eq!(missing, []);
    assert_eq!(m, red, "grey {plain:?}");
    // Where its alpha is 0, what is behind shows whole.
    let (m, _) = middle_of(|g| vec![grey(g), blur(g)], |_| Ok(bc1(0x39, CLEAR)));
    assert_eq!(m, plain);
}

#[test]
fn a_window_lets_through_what_is_behind_it_by_its_tint() {
    let glass = |tint, green: u8| {
        move |g: &Geometry| Section {
            geometry: Geometry {
                colours: Some(vec![[255, green, 255, 255]; g.positions.len()]),
                ..g.clone()
            },
            shading: Shading::Glass { tint },
            ..Section::default()
        }
    };
    let (plain, _) = middle_of(|g| vec![grey(g)], |_| unreachable!());
    // Listed first, a window is still drawn over the grey behind it, without a
    // texture. Clear glass seen face on shows nearly all of it (its reflection adds
    // a little sky).
    let (clear, missing) = middle_of(|g| vec![glass(1.0, 255)(g), grey(g)], |_| unreachable!());
    assert_eq!(missing, []);
    let near = |a: u8, b: u8| a.abs_diff(b) < 20;
    assert!(
        (0..3).all(|c| near(clear[c], plain[c])),
        "clear {clear:?}, grey {plain:?}"
    );
    // Half tinted, darker; fully tinted, or on the band at its edge (the vertex
    // colour's green 0), the sky it reflects alone.
    let (half, _) = middle_of(|g| vec![grey(g), glass(0.5, 255)(g)], |_| unreachable!());
    let (dark, _) = middle_of(|g| vec![grey(g), glass(0.0, 255)(g)], |_| unreachable!());
    let (band, _) = middle_of(|g| vec![grey(g), glass(1.0, 0)(g)], |_| unreachable!());
    assert!(
        half[0] < clear[0] - 15 && dark[0] < half[0] - 15,
        "clear {clear:?}, half {half:?}, dark {dark:?}"
    );
    assert_eq!(band, dark);
}

#[test]
fn a_trim_swatch_takes_its_metal_maps_metalness() {
    const WHITE: [u8; 8] = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    // Red the metalness, green the smoothness (half).
    let rough = solid(0, 32, 0);
    let metal = solid(31, 32, 0);
    let swatch = |map: Option<u8>| {
        move |g: &Geometry| {
            let mut layers = [None; 6];
            layers[0] = map.map(|m| [m; 16]);
            Section {
                layers,
                ..textured(1, Shading::Swatch)(g)
            }
        }
    };
    let load = |rough_or_metal: [u8; 8]| {
        move |t: &[u8; 16]| {
            Ok(match t[0] {
                1 => bc1(0x37, WHITE),
                _ => bc1(0x36, rough_or_metal),
            })
        }
    };
    let (plain, _) = middle(textured(1, Shading::Colour), load(rough));
    let (dielectric, missing) = middle(swatch(Some(2)), load(rough));
    assert_eq!(missing, []);
    let (metallic, _) = middle(swatch(Some(2)), load(metal));
    // The base colour is 0.6 of the swatch's, diffused, with a little sky reflected;
    // a metal diffuses none, and face on reflects the sky at its base colour.
    assert!(
        dielectric[0] < plain[0] - 10 && metallic[0] < dielectric[0] - 50,
        "plain {plain:?}, dielectric {dielectric:?}, metal {metallic:?}"
    );
    assert!(metallic[0] > 0, "the sky it reflects");
    // Without its metal map, the swatch's colour as it is.
    let (alone, _) = middle(swatch(None), load(rough));
    assert_eq!(alone, plain);
}

#[test]
fn a_two_layer_surface_shows_its_background_where_its_foreground_is_clear() {
    // The background green, at the second coordinates; its normal map flat.
    let green = solid(0, 63, 0);
    let load = move |t: &[u8; 16]| {
        Ok(match t[0] {
            1 => bc1(0x37, RED),
            2 => bc1(0x39, CLEAR),
            3 => bc1(0x37, green),
            _ => bc1(0x36, solid(16, 32, 16)),
        })
    };
    let layered = |foreground: u8, layer: TwoLayer, second: bool| {
        move |g: &Geometry| {
            let mut g = g.clone();
            g.uvs2 = second.then(|| g.uvs.clone().unwrap());
            g.frames = Some(vec![
                Frame {
                    normal: [0.0, 0.0, -1.0],
                    tangent: [1.0, 0.0, 0.0],
                    sign: 1.0,
                };
                g.positions.len()
            ]);
            let mut layers = [None; 6];
            layers[0] = Some([3; 16]);
            Section {
                layers,
                normal_map: Some([9; 16]),
                ..textured(foreground, Shading::TwoLayer(layer))(&g)
            }
        }
    };
    let plain = TwoLayer {
        foreground: [1.0; 3],
        background: [[1.0; 3]; 2],
        opacity: 1.0,
        tiling: 1.0,
    };
    let (red, missing) = middle(layered(1, plain, true), load);
    assert_eq!(missing, []);
    assert!(red[0] > 100 && red[1] < 20, "red {red:?}");
    // The foreground clear, or weighed to nothing: the background.
    let (clear, _) = middle(layered(2, plain, true), load);
    assert!(clear[1] > 100 && clear[0] < 20, "clear {clear:?}");
    let none = TwoLayer {
        opacity: 0.0,
        ..plain
    };
    let (weighed, _) = middle(layered(1, none, true), load);
    assert!(
        weighed.iter().zip(&clear).all(|(a, b)| a.abs_diff(*b) <= 2),
        "{weighed:?}"
    );
    // The background's tint where its alpha is 1 (the first): halved, darker.
    let dark = TwoLayer {
        background: [[0.5; 3], [1.0; 3]],
        ..none
    };
    let (darker, _) = middle(layered(1, dark, true), load);
    assert!(darker[1] + 20 < clear[1], "{darker:?} {clear:?}");
    // Without the second coordinates, the foreground alone.
    let (alone, _) = middle(layered(1, none, false), load);
    let (colour, _) = middle(textured(1, Shading::Colour), load);
    assert_eq!(alone, colour);
}

#[test]
fn a_trunk_is_overlaid_by_its_tint_and_takes_its_tiling_layer_by_the_second_colours_blue() {
    let grey = solid(16, 32, 16);
    // `shift` moves the coordinates by whole units (⌊u⌋, which the break weight
    // multiplies).
    let trunk = |t: Trunk, blue: Option<u8>, shift: f32| {
        move |g: &Geometry| {
            let mut g = g.clone();
            g.colours2 = blue.map(|b| vec![[0, 0, b, 255]; g.positions.len()]);
            g.uvs = g
                .uvs
                .map(|uvs| uvs.iter().map(|&[u, v]| [u + shift, v]).collect());
            let mut layers = [None; 6];
            layers[0] = Some([2; 16]);
            layers[1] = Some([3; 16]);
            layers[2] = Some([4; 16]);
            layers[3] = Some([3; 16]);
            Section {
                layers,
                ..textured(1, Shading::Trunk(t))(&g)
            }
        }
    };
    let plain_trunk = |tint: f32, blend: bool| Trunk {
        tint: [tint; 3],
        blend,
        tiling: [1.0; 2],
        detail_tiling: [3.0; 2],
        relief: [1.0, 0.0],
        packed: false,
        broken: false,
        break_tiling: [1.0; 2],
        break_tint: [0.5; 3],
    };
    // The bark grey, the tiling layer red, the break surface blue, the normal maps
    // flat.
    let load = move |t: &[u8; 16]| {
        Ok(match t[0] {
            1 => bc1(0x37, grey),
            2 => bc1(0x37, RED),
            4 => bc1(0x37, solid(0, 0, 31)),
            _ => bc1(0x36, solid(16, 32, 16)),
        })
    };
    let (plain, _) = middle(textured(1, Shading::Colour), load);
    let (half, missing) = middle(trunk(plain_trunk(0.5, false), None, 0.0), load);
    assert_eq!(missing, []);
    let (dark, _) = middle(trunk(plain_trunk(0.25, false), None, 0.0), load);
    // A tint of a half leaves the colour; under it darkens.
    assert!(
        half.iter().zip(&plain).all(|(a, b)| a.abs_diff(*b) <= 2),
        "half {half:?}, plain {plain:?}"
    );
    assert!(dark[0] + 20 < half[0], "dark {dark:?}, half {half:?}");
    // The tiling layer where the second colour's blue is 1; none where it is 0 or
    // where the mesh has no second colour.
    let (tiled, _) = middle(trunk(plain_trunk(0.5, true), Some(255), 0.0), load);
    assert!(
        tiled[0] > half[0] + 20 && tiled[1] + 20 < half[1],
        "tiled {tiled:?}"
    );
    for blue in [Some(0), None] {
        let (bark, _) = middle(trunk(plain_trunk(0.5, true), blue, 0.0), load);
        assert!(
            bark.iter().zip(&half).all(|(a, b)| a.abs_diff(*b) <= 2),
            "{blue:?}: {bark:?}"
        );
    }
    // Packed (its wind's vertex program): the blend is the blue's two low bits, so
    // 0xF0, smooth as a colour, is none, and 3 all of it.
    let packed = Trunk {
        packed: true,
        ..plain_trunk(0.5, true)
    };
    let (high, _) = middle(trunk(packed, Some(0xF0), 0.0), load);
    assert!(
        high.iter().zip(&half).all(|(a, b)| a.abs_diff(*b) <= 2),
        "{high:?}"
    );
    let (low, _) = middle(trunk(packed, Some(3), 0.0), load);
    assert!(
        low.iter().zip(&tiled).all(|(a, b)| a.abs_diff(*b) <= 2),
        "{low:?}"
    );
    // The break surface where ⌊u⌋ is 1 and the break bits (the two above) are set;
    // not where ⌊u⌋ is 0, nor without them.
    let broken = Trunk {
        broken: true,
        ..packed
    };
    let (face, _) = middle(trunk(broken, Some(0b1100), 1.0), load);
    assert!(
        face[2] > half[2] + 20 && face[0] + 20 < half[0],
        "face {face:?}"
    );
    for (blue, shift) in [(0b1100, 0.0), (0, 1.0)] {
        let (bark, _) = middle(trunk(broken, Some(blue), shift), load);
        assert!(
            bark.iter().zip(&half).all(|(a, b)| a.abs_diff(*b) <= 2),
            "{blue:#b} at +{shift}: {bark:?}"
        );
    }
}

#[test]
fn a_tyre_reflects_as_its_metal_maps_red_says() {
    // Red the reflectance (4% at full), green the smoothness (none).
    let none = solid(0, 0, 0);
    let full = solid(31, 0, 0);
    let tyre = || textured(1, Shading::Tyre { colour: [0.0; 3] });
    let (plain, _) = middle(
        |g: &Geometry| Section {
            texture: None,
            ..textured(1, Shading::Solid { colour: [0.0; 3] })(g)
        },
        |_| unreachable!(),
    );
    let (dull, missing) = middle(tyre(), |_| Ok(bc1(0x36, none)));
    assert_eq!(missing, []);
    let (shiny, _) = middle(tyre(), |_| Ok(bc1(0x36, full)));
    // Black rubber: its base colour diffused, as one colour is, and the sky it
    // reflects on top as much as the red says.
    assert_eq!(dull, plain);
    assert!(
        (0..3).any(|c| shiny[c] > dull[c]) && (0..3).all(|c| shiny[c] >= dull[c]),
        "plain {plain:?}, dull {dull:?}, shiny {shiny:?}"
    );
}

#[test]
fn textures_that_fail_are_drawn_grey_and_listed() {
    for load in [
        Box::new(|_: &[u8; 16]| Err(frostbite::Error("no chunk".into())))
            as Box<dyn FnMut(&[u8; 16]) -> frostbite::Result<Loaded>>,
        Box::new(|_: &[u8; 16]| Ok(bc1(0x3A, RED))),
        Box::new(|_: &[u8; 16]| {
            let (name, t, data) = bc1(0x37, RED);
            Ok((name, t, data[..8].to_vec().into()))
        }),
    ] {
        let (m, missing) = middle(textured(2, Shading::Colour), load);
        assert_eq!(missing.len(), 1);
        // Grey, a little blue from the sky.
        assert!(m[0] > 40 && m[0] == m[1] && m[2] > m[1], "middle {m:?}");
    }
    let (_, missing) = middle(textured(2, Shading::Colour), |_| Ok(bc1(0x3A, RED)));
    assert_eq!(
        missing,
        [(
            "bc1_0x3a".to_owned(),
            "format 0x3a not worked out".to_owned()
        )]
    );
    let (_, missing) = middle(textured(2, Shading::Colour), |_| {
        Err(frostbite::Error("no chunk".into()))
    });
    assert_eq!(
        missing,
        [(
            "02020202020202020202020202020202".to_owned(),
            "no chunk".to_owned()
        )]
    );
}

#[test]
fn an_empty_scene_draws_nothing() {
    let gpu = Gpu::new_headless().unwrap();
    let scene = scene::build(&Zone::default(), |_| unreachable!());
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |_| unreachable!(),
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &LIGHT),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &LIGHT, inputs),
        )
        .unwrap();
    assert!(rgba.chunks(4).all(|p| p == [0, 0, 0, 255]));
}

/// The 2 m square, 5 m ahead, as ground in the sRGB-encoded `colour`, its vertices
/// all weighted for one detail layer, drawn with `detail`; the middle row of pixels
/// and what was reported missing.
fn ground_row(
    colour: [u8; 4],
    detail: Vec<scene::Detail>,
    loaded: Vec<DetailTextures>,
) -> (Vec<[u8; 4]>, Vec<(String, String)>) {
    ground_row_far(colour, detail, loaded, Vec::new())
}

/// [`ground_row`], with the far detail maps `far`.
fn ground_row_far(
    colour: [u8; 4],
    detail: Vec<scene::Detail>,
    loaded: Vec<DetailTextures>,
    far: Vec<frostbite::Result<Loaded>>,
) -> (Vec<[u8; 4]>, Vec<(String, String)>) {
    let gpu = Gpu::new_headless().unwrap();
    let (_, square) = square_zone(&[]);
    let ground = frostbite::terrain::Ground {
        positions: square.positions.iter().map(|p| [p[0], p[1], 5.0]).collect(),
        colours: vec![colour; 4],
        indices: square.indices.clone(),
        detail: vec![1],
        weights: vec![[255, 0, 0, 0, 0, 0, 0, 0]; 4],
        ..Default::default()
    };
    let mut scene = scene::Scene::default();
    scene::add_ground(&mut scene, &ground, detail);
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |_| unreachable!(),
        &[],
        loaded,
        far,
    )
    .unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &LIGHT),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &LIGHT, inputs),
        )
        .unwrap();
    let row = (0..W).map(|x| pixel(&rgba, x, H / 2)).collect();
    (row, renderer.missing.clone())
}

#[test]
fn the_ground_is_drawn_in_its_vertex_colours() {
    let (row, missing) = ground_row([255, 0, 0, 255], Vec::new(), Vec::new());
    let m = row[W as usize / 2];
    assert!(m[0] > 100 && m[1] < 20 && m[2] < 20, "middle {m:?}");
    assert!(missing.is_empty());
}

#[test]
fn a_ground_layer_adds_its_diffuse_as_detail() {
    // 8 × 4 texels: white on the left half, black on the right, so its average is
    // half; at 0.5 a metre the square's 2 m cross one of each.
    let white = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    let black = [0; 8];
    let texture = Texture {
        kind: Kind::Flat,
        format: 0x37,
        flags: 0,
        width: 8,
        height: 4,
        layers: 1,
        mip_sizes: vec![16, 8, 8, 8],
        streamed: 0,
        chunk: [0; 16],
        group: "Props".into(),
    };
    let data = [white, black, white, white, white].concat();
    let detail = || {
        vec![scene::Detail {
            texture: "stripes".into(),
            normal: None,
            scale: 0.5,
            far: None,
        }]
    };
    let dark = [120, 0, 0, 255];
    let (plain, _) = ground_row(dark, Vec::new(), Vec::new());
    let loaded = vec![DetailTextures {
        diffuse: Ok(("stripes".to_string(), texture, data.into())),
        normal: None,
    }];
    let (row, missing) = ground_row(dark, detail(), loaded);
    assert!(missing.is_empty(), "{missing:?}");
    // Across the square, brighter where the detail is white, darker where black.
    let change: Vec<i16> = plain
        .iter()
        .zip(&row)
        .filter(|(p, _)| p[0] > 0)
        .map(|(p, r)| i16::from(r[0]) - i16::from(p[0]))
        .collect();
    assert!(change.len() > 4, "the square is on screen");
    assert!(change.iter().any(|&c| c > 15), "brighter: {change:?}");
    assert!(change.iter().any(|&c| c < -15), "darker: {change:?}");

    // A layer whose texture can't be read is left out and listed.
    let gone = vec![DetailTextures {
        diffuse: Err(frostbite::Error("gone".into())),
        normal: None,
    }];
    let (row, missing) = ground_row(dark, detail(), gone);
    assert_eq!(missing, [("stripes".to_string(), "gone".to_string())]);
    assert_eq!(row, plain);
}

#[test]
fn a_ground_layers_normal_map_bends_the_ground() {
    // A white diffuse (its own average: no detail), and a normal map tilting the
    // normal all the way along x, across the sun shining straight at the square.
    const WHITE: [u8; 8] = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    const ALONG_X: [u8; 8] = [0x00, 0xFC, 0x00, 0xFC, 0, 0, 0, 0];
    let detail = |normal: Option<&str>| {
        vec![scene::Detail {
            texture: "white".into(),
            normal: normal.map(Into::into),
            scale: 0.5,
            far: None,
        }]
    };
    let textures = |normal: Option<frostbite::Result<Loaded>>| {
        vec![DetailTextures {
            diffuse: Ok(bc1(0x37, WHITE)),
            normal,
        }]
    };
    let grey = [180, 180, 180, 255];
    let middle = W as usize / 2;
    let (flat, missing) = ground_row(grey, detail(None), textures(None));
    assert!(missing.is_empty(), "{missing:?}");
    let (bent, missing) = ground_row(
        grey,
        detail(Some("along_x")),
        textures(Some(Ok(bc1(0x36, ALONG_X)))),
    );
    assert!(missing.is_empty(), "{missing:?}");
    assert!(
        bent[middle][0] + 30 < flat[middle][0],
        "turned from the sun: {:?}, not {:?}",
        bent[middle],
        flat[middle]
    );

    // A normal map that can't be read leaves the ground flat, and is listed.
    let (row, missing) = ground_row(
        grey,
        detail(Some("gone")),
        textures(Some(Err(frostbite::Error("gone".into())))),
    );
    assert_eq!(missing, [("gone".to_string(), "gone".to_string())]);
    assert_eq!(row, flat);
}

#[test]
fn a_ground_layers_far_detail_is_overlaid_on_its_colour_and_normal() {
    // A dark grey diffuse (its own average), and far maps with no green, and tilting
    // the normal all the way along x, across the sun shining straight at the square.
    const GREY: [u8; 8] = [0xEF, 0x7B, 0xEF, 0x7B, 0, 0, 0, 0];
    const NO_GREEN: [u8; 8] = [0x1F, 0xF8, 0x1F, 0xF8, 0, 0, 0, 0];
    const ALONG_X: [u8; 8] = [0x00, 0xFC, 0x00, 0xFC, 0, 0, 0, 0];
    let detail = |normal, colour| {
        vec![scene::Detail {
            texture: "grey".into(),
            normal: None,
            scale: 0.5,
            far: Some(scene::Far {
                texture: "far".into(),
                scale: 0.05,
                normal,
                colour,
            }),
        }]
    };
    let textures = || {
        vec![DetailTextures {
            diffuse: Ok(bc1(0x37, GREY)),
            normal: None,
        }]
    };
    let row = |normal, colour, far: [u8; 8]| {
        let (row, missing) = ground_row_far(
            [180; 4],
            detail(normal, colour),
            textures(),
            vec![Ok(bc1(0x36, far))],
        );
        assert!(missing.is_empty(), "{missing:?}");
        row
    };
    let middle = W as usize / 2;
    let (unseen, _) = ground_row([180; 4], detail(0.0, (1, 0.0)), textures());
    // Mixed in not at all, it is the ground as without it.
    let plain = row(0.0, (1, 0.0), NO_GREEN);
    assert_eq!(plain, unseen);
    // Its green overlaid on the grey under a half darkens it to black.
    let dark = row(0.0, (1, 1.0), NO_GREEN);
    assert!(
        dark[middle][0] + 60 < plain[middle][0],
        "darkened: {:?}, not {:?}",
        dark[middle],
        plain[middle]
    );
    // Overlaid on the flat normal (a half), its red and green are the normal.
    let bent = row(1.0, (1, 0.0), ALONG_X);
    assert!(
        bent[middle][0] + 30 < plain[middle][0],
        "turned from the sun: {:?}, not {:?}",
        bent[middle],
        plain[middle]
    );

    // A far map that can't be read leaves the layer without it, and is listed.
    let (row, missing) = ground_row_far(
        [180; 4],
        detail(1.0, (1, 1.0)),
        textures(),
        vec![Err(frostbite::Error("gone".into()))],
    );
    assert_eq!(missing, [("far".to_string(), "gone".to_string())]);
    assert_eq!(row, plain);
}

/// The middle pixel of the square at 5 m drawn as asphalt that gives way to a green
/// ground (its map; the ground's own square is hidden behind, at 6 m): a white clean
/// layer at full height, the shoulder's texture `shoulder` (its blue says where the
/// road shows) and the mask `mask` (its green times the height, under the dirt's
/// offset, lets the ground through); the map's normal `normal` (alpha 0 for none).
/// The layers' normal maps are flat; with `framed` the square has a frame facing the
/// camera, so normal maps bend it.
fn asphalt_over_ground(shoulder: [u8; 8], mask: [u8; 8], normal: [u8; 4], framed: bool) -> [u8; 4] {
    const WHITE: [u8; 8] = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    let frame = Frame {
        normal: [0.0, 0.0, -1.0],
        tangent: [1.0, 0.0, 0.0],
        sign: 1.0,
    };
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[5.0]);
    let asphalt = Shading::Asphalt(Asphalt {
        tint: [[0.4; 3]; 2],
        tiling: [[1.0; 2]; 2],
        blend: [0.17, 0.88],
        tyre: [0.5, 0.88],
        tyre_tint: [0.5; 3],
        bias: 0.21,
        detail: [[0.5; 3]; 5],
        edge: Some(Edge {
            tiling: [1.0; 2],
            dirt: [0.216, 0.815, 0.0],
        }),
        dirt: None,
    });
    let section = Section {
        lod: 0,
        geometry: Geometry {
            uvs2: square.uvs.clone(),
            uvs3: square.uvs.clone(),
            // The road pieces' red is 0: a red of 1 keeps the road over the ground.
            colours: Some(vec![[0, 255, 255, 255]; 4]),
            frames: framed.then(|| vec![frame; 4]),
            ..square.clone()
        },
        texture: Some([1; 16]),
        layers: [2, 3, 4, 5, 6, 7].map(|t| Some([t; 16])),
        normal_map: None,
        shading: asphalt,
        painted: false,
    };
    let mut scene = scene::build(&zone, |_| Ok(Model::whole(vec![section.clone()])));
    let ground = frostbite::terrain::Ground {
        positions: square.positions.iter().map(|p| [p[0], p[1], 6.0]).collect(),
        colours: vec![[0, 255, 0, 255]; 4],
        indices: square.indices.clone(),
        map: frostbite::terrain::GroundMap {
            min: [-10.0; 2],
            texel: 20.0,
            width: 1,
            height: 1,
            colours: vec![[0, 255, 0, 255]],
            weights: vec![[0; 8]],
            normals: vec![normal],
            heights: vec![[0; 4]],
        },
        ..Default::default()
    };
    scene::add_ground(&mut scene, &ground, Vec::new());
    let load = move |guid: &[u8; 16]| {
        Ok(bc1(
            0x36,
            match guid[0] {
                1 => WHITE,
                // Flat, at full height.
                3 | 6 => solid(16, 32, 31),
                4 => mask,
                7 => shoulder,
                _ => [0; 8],
            },
        ))
    };
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        load,
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(renderer.missing, []);
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &LIGHT),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &LIGHT, inputs),
        )
        .unwrap();
    pixel(&rgba, W / 2, H / 2)
}

#[test]
fn asphalt_gives_way_to_the_ground_where_its_shoulder_and_mask_say() {
    const WHITE: [u8; 8] = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    const BLACK: [u8; 8] = [0; 8];
    // The shoulder's blue and the mask's green white: the road, grey.
    let road = asphalt_over_ground(WHITE, WHITE, NONE, false);
    assert!(road[0] > 180 && road[0] == road[1], "road {road:?}");
    // The shoulder black: the ground's green.
    let off = asphalt_over_ground(BLACK, WHITE, NONE, false);
    assert!(off[1] > 150 && off[0] < 60, "off the shoulder {off:?}");
    // The mask's green black (dirt): the ground's green too.
    let dirt = asphalt_over_ground(WHITE, BLACK, NONE, false);
    assert!(dirt[1] > 150 && dirt[0] < 60, "dirt {dirt:?}");
}

/// The centre pixel of a white verge ([`Shading::TerrainBlend`]) facing the camera at
/// y 0, its vertex colour's red `red`, its normal map flat with a full blue (a reach of
/// 1 m), over green ground whose map says the ground is at `height` (`None`: no height).
fn verge_over_ground(red: u8, height: Option<f32>) -> [u8; 4] {
    const WHITE: [u8; 8] = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    let frame = Frame {
        normal: [0.0, 0.0, -1.0],
        tangent: [1.0, 0.0, 0.0],
        sign: 1.0,
    };
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[5.0]);
    let section = Section {
        lod: 0,
        geometry: Geometry {
            colours: Some(vec![[red, 0, 0, 255]; 4]),
            frames: Some(vec![frame; 4]),
            ..square.clone()
        },
        texture: Some([1; 16]),
        normal_map: Some([2; 16]),
        shading: Shading::TerrainBlend,
        ..Default::default()
    };
    let mut scene = scene::build(&zone, |_| Ok(Model::whole(vec![section.clone()])));
    let ground = frostbite::terrain::Ground {
        positions: square.positions.iter().map(|p| [p[0], p[1], 6.0]).collect(),
        colours: vec![[0, 255, 0, 255]; 4],
        indices: square.indices.clone(),
        map: frostbite::terrain::GroundMap {
            min: [-10.0; 2],
            texel: 20.0,
            width: 1,
            height: 1,
            colours: vec![[0, 255, 0, 255]],
            weights: vec![[0; 8]],
            normals: vec![NONE],
            heights: vec![height.map_or([0; 4], frostbite::terrain::pack_height)],
        },
        ..Default::default()
    };
    scene::add_ground(&mut scene, &ground, Vec::new());
    let load = move |guid: &[u8; 16]| {
        Ok(bc1(
            0x36,
            match guid[0] {
                1 => WHITE,
                _ => solid(16, 32, 31),
            },
        ))
    };
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        load,
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(renderer.missing, []);
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &LIGHT),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &LIGHT, inputs),
        )
        .unwrap();
    pixel(&rgba, W / 2, H / 2)
}

#[test]
fn a_verge_gives_way_to_the_ground_near_it_where_its_red_says() {
    // Red 1, the ground right under the pixel: 0.3 m of the 1 m reach, the ground's
    // green mostly.
    let near = verge_over_ground(255, Some(0.0));
    assert!(near[1] > near[0] + 60, "near the ground {near:?}");
    // Red 1, the ground 10 m down: the verge's own white.
    let high = verge_over_ground(255, Some(-10.0));
    assert!(
        high[0] > 150 && high[0].abs_diff(high[1]) < 8,
        "above the reach {high:?}"
    );
    // Red 0, or no height in the map: its own white too.
    for (red, height) in [(0, Some(0.0)), (255, None)] {
        let own = verge_over_ground(red, height);
        assert_eq!(own, high, "red {red}, height {height:?}");
    }
}

#[test]
fn the_shoulders_red_and_green_bend_the_road_with_its_layers() {
    // The shoulder's blue white (the road shows), its red and green a half: about
    // flat, lit as the sun faces it. Red full tilts it about 32 degrees along the
    // tangent, away from the sun: 9 levels darker (60 degrees takes 29).
    let flat = asphalt_over_ground(solid(16, 32, 31), WHITE_MASK, NONE, true);
    let tilted = asphalt_over_ground(solid(31, 32, 31), WHITE_MASK, NONE, true);
    assert!(flat[0] > 180 && flat[0] == flat[1], "flat {flat:?}");
    assert!(tilted[0] + 5 < flat[0], "tilted {tilted:?}, flat {flat:?}");
}

/// The mask white: the road, not dirt.
const WHITE_MASK: [u8; 8] = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];

/// No normal in the ground's map.
const NONE: [u8; 4] = [0; 4];

#[test]
fn where_the_ground_shows_through_it_takes_the_grounds_own_normal() {
    const WHITE: [u8; 8] = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    const BLACK: [u8; 8] = [0; 8];
    // The sun faces the square: the ground's normal straight up turns it away, so
    // the ground showing off the shoulder darkens; without one it keeps the road's.
    const UP: [u8; 4] = [128, 255, 128, 255];
    let lit = asphalt_over_ground(BLACK, WHITE, NONE, false);
    let up = asphalt_over_ground(BLACK, WHITE, UP, false);
    assert!(
        u16::from(up[1]) + 50 < u16::from(lit[1]),
        "up {up:?}, not {lit:?}"
    );
    // Where the road shows, the ground's normal is not used.
    assert_eq!(
        asphalt_over_ground(WHITE, WHITE, UP, false),
        asphalt_over_ground(WHITE, WHITE, NONE, false)
    );
}

/// A 40 m square, red at its first LOD and grey at its second (from 50 m), not drawn
/// under 0.5% of the screen, placed `z` metres ahead: the middle pixel.
fn lod_middle(z: f32) -> [u8; 4] {
    let gpu = Gpu::new_headless().unwrap();
    let (mut zone, square) = square_zone(&[z]);
    let t = &mut zone.placements[0].transform;
    (t.right, t.up) = ([20.0, 0.0, 0.0], [0.0, 20.0, 0.0]);
    let switches = Switches {
        distances: [50.0, 1e4, 1e4, 1e4, 1e4, 1e4],
        cull_area: 0.5,
        cull_scale: 1.0,
    };
    let near = textured(1, Shading::Colour)(&square);
    let far = Section {
        lod: 1,
        ..grey(&square)
    };
    let scene = scene::build(&zone, |_| {
        Ok(Model {
            sections: vec![near.clone(), far.clone()],
            switches,
        })
    });
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |_| Ok(bc1(0x37, RED)),
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &LIGHT),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &LIGHT, inputs),
        )
        .unwrap();
    pixel(&rgba, W / 2, H / 2)
}

#[test]
fn each_placement_is_drawn_at_the_lod_its_distance_chooses() {
    // Near: the first LOD, red.
    let [r, g, b, _] = lod_middle(30.0);
    assert!(r > 100 && g < 30 && b < 30, "{r} {g} {b}");
    // Past 50 m: the second, grey.
    let [r, g, b, _] = lod_middle(100.0);
    assert!(
        r > 30 && r.abs_diff(g) < 8 && g.abs_diff(b) < 20,
        "{r} {g} {b}"
    );
    // So far that it covers under 0.5% of the screen (past about 510 m): nothing.
    assert_eq!(lod_middle(600.0), [0, 0, 0, 255]);
}

/// The square at 5 m in a fog that takes all of it, the fog's colour from a gradient
/// `load` gives (all red) where `gradient` names one: the middle pixel and what was
/// reported missing.
fn fogged(
    gradient: Option<[u8; 16]>,
    load: impl FnMut(&[u8; 16]) -> frostbite::Result<Loaded>,
) -> ([u8; 4], Vec<(String, String)>) {
    use nfsh_render::fog::Fog;
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[5.0]);
    let section = Section {
        geometry: square,
        ..Section::default()
    };
    let mut scene = scene::build(&zone, |_| Ok(Model::whole(vec![section.clone()])));
    // A depth fog whose curve is 1 throughout: all fog from the eye on.
    let fog = Fog {
        ramp: [0.0, 1.0, 0.0, 1.0],
        curve: [0.0, 0.0, 0.0, 1.0],
        sky: [1.0, 0.0, 1.0, 0.0],
        ..Fog::NONE
    };
    scene.fogs = vec![fog];
    scene.fog_gradients = vec![gradient];
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        load,
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &LIGHT),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &LIGHT, inputs),
        )
        .unwrap();
    (pixel(&rgba, W / 2, H / 2), renderer.missing.clone())
}

#[test]
fn the_fog_takes_its_sky_gradients_colour_along_the_view_ray() {
    let (p, missing) = fogged(Some([9; 16]), |_| Ok(bc1(0x36, RED)));
    assert!(missing.is_empty(), "{missing:?}");
    assert!(p[0] > 150 && p[1] < 30 && p[2] < 30, "{p:?}");
}

#[test]
fn a_fog_without_its_gradient_takes_the_light_in_the_air() {
    // None named, and one that can't be loaded (listed): the air's light, which the
    // sun and sky give a blue tinge, not the red.
    let (none, _) = fogged(None, |_| unreachable!());
    let (failed, missing) = fogged(Some([9; 16]), |_| Err(frostbite::Error("gone".into())));
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert_eq!(none, failed);
    assert!(none[2] >= none[0] && none[0] > 30, "{none:?}");
}

/// The middle pixel of the grey square at 5 m, drawn bare and with a white particle
/// half a metre across at `z` metres ahead.
fn particle_over_square(z: f32) -> ([u8; 4], [u8; 4]) {
    use nfsh_render::particles::{Particle, Particles};
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[5.0]);
    let scene = scene::build(&zone, |_| Ok(Model::whole(vec![grey(&square)])));
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |_| unreachable!(),
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let particles = Particles::new(&gpu, Target::COLOR_FORMAT, 4).unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let light = LIGHT;
    let mut draw = |list: &[Particle]| {
        let n = std::cell::Cell::new(0);
        let rgba = target
            .render_layered(
                |cmd| n.set(particles.upload(cmd, list)),
                |cmd| renderer.record(cmd, &camera, extent, &light),
                |cmd, inputs| {
                    renderer.post(cmd, &camera, extent, &light, inputs);
                    particles.record(cmd, &camera, extent, n.get());
                },
            )
            .unwrap();
        pixel(&rgba, W / 2, H / 2)
    };
    let white = Particle {
        at: [0.0, 0.0, z],
        size: 0.5,
        colour: [1.0; 4],
        ..Particle::default()
    };
    (draw(&[]), draw(&[white]))
}

#[test]
fn a_particle_is_drawn_in_front_and_hidden_behind() {
    let (bare, front) = particle_over_square(3.0);
    assert!(front[0] > bare[0].saturating_add(40), "{bare:?} {front:?}");
    let (_, behind) = particle_over_square(8.0);
    assert_eq!(behind, bare);
}

/// The square at 5 m seen straight on, over a sea at -0.5 m whose 4 × 4 map is
/// `bits` (a word a row), with a mask whose texels are all `mask` (red, green, blue,
/// alpha) or none; the pixels a little below the middle, where the view ray meets the
/// sea's plane before the square, the middle, where it doesn't, and the bottom middle,
/// under the square, where the scene drew nothing.
fn over_sea(bits: Option<u32>, mask: Option<[u8; 4]>) -> [[u8; 4]; 3] {
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[5.0]);
    let section = Section {
        geometry: square,
        ..Section::default()
    };
    let mut scene = scene::build(&zone, |_| Ok(Model::whole(vec![section.clone()])));
    scene.sea = bits.map(|b| nfsh_render::sea::Sea {
        water: frostbite::water::Sea::new(-0.5, [0.0, 0.0], 100.0, 4, 1, vec![b; 4]).unwrap(),
        tint: None,
        ripples: None,
        mask: mask.map(|_| [9; 16]),
        frames: None,
        foam: None,
    });
    let texture = Texture {
        kind: Kind::Flat,
        format: frostbite::texture::R8G8B8A8_SRGB,
        flags: 0,
        width: 4,
        height: 4,
        layers: 1,
        mip_sizes: vec![64],
        streamed: 0,
        chunk: [0; 16],
        group: "Default".into(),
    };
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |_| {
            let texel = mask.expect("only the mask is loaded");
            Ok(("mask".into(), texture.clone(), texel.repeat(16).into()))
        },
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &LIGHT),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &LIGHT, inputs),
        )
        .unwrap();
    // 0.3 of the half-height below the middle: down a sixth, on the plane at 3.2 m.
    [
        pixel(&rgba, W / 2, H / 2 + 7),
        pixel(&rgba, W / 2, H / 2),
        pixel(&rgba, W / 2, H - 1),
    ]
}

#[test]
fn the_sea_is_drawn_where_its_plane_is_nearer_and_its_map_says_water() {
    let [below, middle, empty] = over_sea(None, None);
    let [sea, level, past] = over_sea(Some(0b1111), None);
    // The square is lit grey; the sea in front of it is the water's blue-green.
    assert!(below[0].abs_diff(below[2]) <= 2, "{below:?}");
    assert!(
        i32::from(sea[2]) > i32::from(sea[0]) + 5,
        "{sea:?} over {below:?}"
    );
    // Looking level, the ray never comes down to the sea.
    assert_eq!(level, middle);
    // Where the scene drew nothing (the sky's, here left black), the sea still is.
    assert_eq!(empty, [0, 0, 0, 255]);
    assert!(i32::from(past[2]) > i32::from(past[0]) + 5, "{past:?}");
    // Where the map says land, nothing is drawn.
    assert_eq!(over_sea(Some(0), None), [below, middle, empty]);
}

#[test]
fn the_sea_is_drawn_only_where_its_mask_is_red() {
    let [below, middle, empty] = over_sea(None, None);
    let water = over_sea(Some(0b1111), None);
    // A mask red throughout, its waves at full strength, changes nothing...
    assert_eq!(over_sea(Some(0b1111), Some([255, 0, 255, 255])), water);
    // ...while one without red hides the sea the map says is there.
    let hidden = over_sea(Some(0b1111), Some([0, 0, 255, 255]));
    assert_eq!(hidden, [below, middle, empty]);
}

/// The square at 5 m as a shore strip ([`Shading::Shore`]) over a sea at -0.5 m whose
/// map is all water, its frames (`frames`: drawn with a white array of two, all cover)
/// or none; the pixels a quarter of the way down, where the strip stands above the
/// sea's plane, and near the bottom, where the view ray meets the plane before it.
fn shore_over_sea(frames: bool) -> [[u8; 4]; 2] {
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[5.0]);
    let section = Section {
        geometry: square,
        shading: Shading::Shore,
        ..Section::default()
    };
    let mut scene = scene::build(&zone, |_| Ok(Model::whole(vec![section.clone()])));
    scene.sea = Some(nfsh_render::sea::Sea {
        water: frostbite::water::Sea::new(-0.5, [0.0, 0.0], 100.0, 4, 1, vec![0b1111; 4]).unwrap(),
        tint: None,
        ripples: None,
        mask: None,
        frames: frames.then_some([7; 16]),
        foam: None,
    });
    // White BC1 blocks: every mip of both layers, a mip's layers one after another.
    let white = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    let array = Texture {
        kind: Kind::Array,
        format: 0x36,
        flags: 0,
        width: 4,
        height: 4,
        layers: 2,
        mip_sizes: vec![8; 3],
        streamed: 0,
        chunk: [0; 16],
        group: "Default".into(),
    };
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |_| Ok(("frames".into(), array.clone(), white.repeat(6).into())),
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &LIGHT),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &LIGHT, inputs),
        )
        .unwrap();
    [
        pixel(&rgba, W / 2, H / 2 - 4),
        pixel(&rgba, W / 2, H / 2 + 8),
    ]
}

#[test]
fn the_shore_is_drawn_over_the_sea_after_it_and_hidden_under_its_plane() {
    let [above_bare, under_bare] = shore_over_sea(false);
    let [above, under] = shore_over_sea(true);
    // Without its frames nothing is drawn: the sky's black above, the sea below.
    assert_eq!(above_bare, [0, 0, 0, 255]);
    assert!(under_bare[2] > 0, "{under_bare:?}");
    // With them the strip covers the sky where it stands over the plane...
    assert!(above[0] > 20 && above[1] > 20, "{above:?}");
    // ...and the sea hides it where it lies under.
    assert_eq!(under, under_bare);
}

/// The middle pixel of a grey wall at 5 m facing the eye, lit only by the sun's light
/// off the ground (the sun straight overhead, the default probe dark) and the local
/// light grid, `local` at every point.
fn wall_under(local: Option<frostbite::gigrid::Probe>) -> [u8; 4] {
    wall_between([(local, 1.0); 2], 0.0)
}

/// [`wall_under`], `t` of the way between two times, each its local light and its
/// exposure.
fn wall_between(times: [(Option<frostbite::gigrid::Probe>, f32); 2], t: f32) -> [u8; 4] {
    use frostbite::gigrid::Probe;
    use nfsh_render::fog::Fog;
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[5.0]);
    let mut scene = scene::build(&zone, |_| {
        Ok(Model::whole(vec![grey_facing([0.0, 0.0, -1.0])(&square)]))
    });
    let dark = Probe { sh: [[0.0; 3]; 4] };
    for (i, (local, exposure)) in times.iter().enumerate() {
        scene.fogs.push(
            Fog::NONE
                .with_exposure(*exposure)
                .with_probe(&dark, 1.0)
                .with_local([-4.0, -4.0, 0.0], 4.0, [3, 3, 3], 27 * i),
        );
        let points = [frostbite::giprobes::pack(local.as_ref()); 27];
        scene.local_light.extend(points);
    }
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |_| unreachable!(),
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let light = Light {
        sun: [0.0, 1.0, 0.0],
        sun_light: [0.5; 3],
        grade: (0, 1, t),
        ..LIGHT
    };
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &light),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &light, inputs),
        )
        .unwrap();
    pixel(&rgba, W / 2, H / 2)
}

#[test]
fn between_two_times_each_ones_baked_light_is_at_its_own_exposure() {
    let of = |c: f32| {
        let o = [0.0; 3];
        Some(frostbite::gigrid::Probe {
            sh: [[c; 3], o, o, o],
        })
    };
    // Dusk's 0.25 and midday's 256, a thousand times brighter and exposed as much
    // less, are the same light; at a blended exposure midday's would be white.
    let times = [(of(0.25), 1.0), (of(256.0), 1.0 / 1024.0)];
    let [dusk, half, midday] = [0.0, 0.5, 1.0].map(|t| wall_between(times, t));
    assert!((20..200).contains(&dusk[0]), "{dusk:?}");
    assert!(half[0].abs_diff(dusk[0]) <= 2, "{half:?} {dusk:?}");
    assert!(midday[0].abs_diff(dusk[0]) <= 2, "{midday:?} {dusk:?}");
}

#[test]
fn the_local_probes_light_a_wall_by_its_normal_in_place_of_the_guessed_bounce() {
    use frostbite::gigrid::Probe;
    // The wall faces -z. Light of 0.2 that comes all from there, or all from behind.
    let from = |z: f32| {
        Some(Probe {
            sh: [[0.2; 3], [0.0; 3], [0.0; 3], [z; 3]],
        })
    };
    // Where no probe reaches, the sun comes back up off the ground.
    let guessed = wall_under(None);
    assert!(guessed[0] > 20, "{guessed:?}");
    // Where one does, its own light is all there is: a dark one leaves the wall black.
    let dark = wall_under(Some(Probe { sh: [[0.0; 3]; 4] }));
    assert!(dark[0] < 3, "{dark:?}");
    let even = wall_under(from(0.0));
    let faced = wall_under(from(-0.2));
    let behind = wall_under(from(0.2));
    assert!(faced[0] > even[0] + 10, "{faced:?} {even:?}");
    assert!(even[0] > behind[0] + 10, "{even:?} {behind:?}");
    assert!(behind[0] < 3, "{behind:?}");
}

#[test]
fn a_tint_only_surface_is_drawn_in_its_base_colour() {
    let tint = |colour: [f32; 3]| {
        move |g: &Geometry| Section {
            geometry: g.clone(),
            shading: Shading::Tint { colour },
            ..Section::default()
        }
    };
    let none = |_: &[u8; 16]| -> frostbite::Result<Loaded> { unreachable!("no texture") };
    let (red, missing) = middle(tint([0.8, 0.05, 0.05]), none);
    assert_eq!(missing, []);
    assert!(red[0] > 3 * red[1].max(red[2]), "red {red:?}");
    // The shader's default, a half grey, is what a texture-less draw was.
    let (half, _) = middle(tint([0.5; 3]), none);
    let (plain, _) = middle(grey, none);
    assert!(
        half.iter().zip(&plain).all(|(a, b)| a.abs_diff(*b) <= 2),
        "half {half:?}, plain {plain:?}"
    );
}

/// A dim night's light: the moon behind the camera, a faint sky.
const NIGHT: Light = Light {
    sun_light: [0.05; 3],
    sky: [0.02; 3],
    ground: 0.0,
    ..LIGHT
};

/// The middle pixel of a cat's eye card ([`Shading::CatEye`]) `z` metres ahead, as
/// large on screen as a 2 m square at 5 m, over a grey one a fifth further, its SMD white (texture 1) and its Normal
/// opaque (texture 2), yellow with vertex alpha `a`, under a time whose glint is
/// `retro` at an exposure of 1 / 150 (the default `switch`, 15,000 cd/m² times
/// 0.01, is then 1 exposed).
fn cat_eye_at(z: f32, a: u8, retro: f32) -> [u8; 4] {
    use nfsh_render::fog::Fog;
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[z]);
    let k = z / 5.0;
    let n = square.positions.len();
    let card = Geometry {
        positions: square.positions.iter().map(|p| p.map(|v| v * k)).collect(),
        colours: Some(vec![[255, 255, 0, a]; n]),
        frames: Some(vec![
            Frame {
                normal: [0.0, 0.0, -1.0],
                tangent: [1.0, 0.0, 0.0],
                sign: -1.0,
            };
            n
        ]),
        ..square
    };
    let mut layers = [None; 6];
    layers[0] = Some([2; 16]);
    let section = Section {
        layers,
        ..textured(1, Shading::CatEye { switch: 15_000.0 })(&card)
    };
    let behind = Geometry {
        positions: (card.positions.iter())
            .map(|&[x, y, _]| [x * 1.2, y * 1.2, z * 0.2])
            .collect(),
        colours: None,
        ..card.clone()
    };
    let sections = vec![section, grey(&behind)];
    let mut scene = scene::build(&zone, |_| Ok(Model::whole(sections.clone())));
    scene.fogs = vec![
        Fog {
            sky: [0.0, 0.0, 0.0, 1.0 / 150.0],
            ..Fog::NONE
        }
        .with_retro_reflect(retro),
    ];
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |id| {
            Ok(match id[0] {
                1 => bc1(0x36, solid(31, 63, 31)),
                _ => bc1(0x37, solid(31, 63, 31)),
            })
        },
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(renderer.missing, []);
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &NIGHT),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &NIGHT, inputs),
        )
        .unwrap();
    pixel(&rgba, W / 2, H / 2)
}

#[test]
fn cat_eyes_show_past_their_distance_and_glint_at_night() {
    let nothing = cat_eye_at(5.0, 0, 0.0);
    // Near the eye they don't show, unless their vertex alpha is 1.
    let near = cat_eye_at(5.0, 255, 0.0);
    assert!(
        near[0] > nothing[0] + 5 && near[2] <= nothing[2] + 2,
        "{near:?} {nothing:?}"
    );
    // Past 80 m they show at alpha 0, yellow and lit; by day they don't glint.
    let day = cat_eye_at(100.0, 0, 0.0);
    assert!(
        day[0] > nothing[0] + 5 && day[0] > day[2] + 5,
        "{day:?} {nothing:?}"
    );
    // At night they glint, brighter, still yellow…
    let night = cat_eye_at(100.0, 0, 0.01);
    assert!(
        night[0] > day[0] + 40 && night[0] > night[2] + 40,
        "{night:?} {day:?}"
    );
    // …but not past 150 m.
    assert_eq!(cat_eye_at(200.0, 0, 0.01), cat_eye_at(200.0, 0, 0.0));
}

/// A 4×4 texture of one colour (5:6:5) and `alpha`, sRGB (Heat's BC3, 0x3D).
fn bc3(rgb: [u8; 8], alpha: u8) -> Loaded {
    let mut block = [0; 16];
    block[..2].fill(alpha);
    block[8..].copy_from_slice(&rgb);
    let (_, texture, _) = bc1(0x3D, rgb);
    let texture = Texture {
        mip_sizes: vec![16; 3],
        ..texture
    };
    ("bc3".into(), texture, block.repeat(3).into())
}

/// The middle pixel of a lettered sign ([`Shading::Lettered`]) `z` metres ahead, as
/// large on screen as a 2 m square at 5 m: a green panel under an atlas all red at
/// `alpha`, its mask's blue `mask` (0 to 31), at an exposure of 1 / 1,000.
fn sign_at(z: f32, alpha: u8, sign: Lettered, mask: u16) -> [u8; 4] {
    use nfsh_render::fog::Fog;
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[z]);
    let k = z / 5.0;
    let geometry = Geometry {
        positions: square.positions.iter().map(|p| p.map(|v| v * k)).collect(),
        uvs2: square.uvs.clone(),
        ..square
    };
    let mut layers = [None; 6];
    layers[0] = Some([2; 16]);
    layers[1] = Some([3; 16]);
    let section = Section {
        layers,
        ..textured(1, Shading::Lettered(sign))(&geometry)
    };
    let mut scene = scene::build(&zone, |_| Ok(Model::whole(vec![section.clone()])));
    scene.fogs = vec![Fog {
        sky: [0.0, 0.0, 0.0, 1.0 / 1000.0],
        ..Fog::NONE
    }];
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        |id| {
            Ok(match id[0] {
                1 => bc1(0x37, solid(0, 40, 0)),
                2 => bc3(solid(20, 0, 0), alpha),
                _ => bc1(0x36, solid(0, 0, mask)),
            })
        },
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(renderer.missing, []);
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &LIGHT),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &LIGHT, inputs),
        )
        .unwrap();
    pixel(&rgba, W / 2, H / 2)
}

#[test]
fn a_signs_letters_cover_its_panel_and_glow() {
    let sign = Lettered {
        tint: [1.0; 3],
        masked: false,
        tiling: [1.0; 2],
        studs: 1000.0,
        far: 1000.0,
        fade: [30.0, 370.0],
    };
    // Where the atlas is clear, the panel; at a letter's alpha (0.4), the letter.
    let panel = sign_at(5.0, 0, sign, 0);
    assert!(panel[1] > 60 && panel[0] < 20, "{panel:?}");
    let letter = sign_at(5.0, 102, sign, 0);
    assert!(letter[0] > 60 && letter[1] < 20, "{letter:?}");
    // Its studs glow near the eye, the letter itself only from afar, and past the
    // fade's end neither does: the studs alone go on.
    let stud = sign_at(5.0, 255, sign, 0);
    assert!(stud[0] > letter[0] + 15, "{stud:?} {letter:?}");
    let afar = sign_at(40.0, 102, sign, 0);
    assert!(afar[0] > letter[0] + 15, "{afar:?} {letter:?}");
    let past = sign_at(400.0, 102, sign, 0);
    assert!(past[0].abs_diff(letter[0]) <= 2, "{past:?} {letter:?}");
    // The panel never glows.
    assert_eq!(sign_at(40.0, 0, sign, 0), panel);
    // The tint darkens the panel whole, or only where the mask says.
    let tint = Lettered {
        tint: [0.2; 3],
        ..sign
    };
    let tinted = sign_at(5.0, 0, tint, 0);
    assert!(tinted[1] + 20 < panel[1], "{tinted:?} {panel:?}");
    let masked = Lettered {
        masked: true,
        ..tint
    };
    assert_eq!(sign_at(5.0, 0, masked, 0), panel);
    assert_eq!(sign_at(5.0, 0, masked, 31), tinted);
}

/// The centre pixel of a grey pavement ([`Shading::Paved`]) seen edge on, facing up at
/// a sun overhead with no sky, under the water `wet`: its normal map flat, its height
/// `blue` (0 to 31), the puddles' noise white where `noisy`, else none.
fn pavement(wet: f32, blue: u16, noisy: bool) -> [u8; 4] {
    facing_up(Shading::Paved { far: false }, wet, blue, noisy)
}

/// As [`pavement`], a surface of `shading`.
fn facing_up(shading: Shading, wet: f32, blue: u16, noisy: bool) -> [u8; 4] {
    let gpu = Gpu::new_headless().unwrap();
    let (zone, square) = square_zone(&[5.0]);
    let up = Frame {
        normal: [0.0, 1.0, 0.0],
        tangent: [1.0, 0.0, 0.0],
        sign: 1.0,
    };
    let section = Section {
        geometry: Geometry {
            frames: Some(vec![up; 4]),
            ..square.clone()
        },
        texture: Some([1; 16]),
        normal_map: Some([2; 16]),
        shading,
        ..Default::default()
    };
    // A decal writes no depth: it needs a surface under it to be seen.
    let mut sections = vec![section.clone()];
    if matches!(shading, Shading::Decal { .. }) {
        sections.insert(0, grey(&section.geometry));
    }
    let mut scene = scene::build(&zone, |_| Ok(Model::whole(sections.clone())));
    scene.water_noise = noisy.then_some([3; 16]);
    let load = move |guid: &[u8; 16]| {
        let texel = match guid[0] {
            1 => solid(12, 24, 12),
            2 => solid(16, 32, blue),
            _ => solid(31, 63, 31),
        };
        Ok(bc1(0x36, texel))
    };
    let renderer = ZoneRenderer::new(
        &gpu,
        &scene,
        Target::COLOR_FORMAT,
        load,
        &[],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(renderer.missing, []);
    let light = Light {
        sun: [0.0, 1.0, 0.0],
        sky: [0.0; 3],
        ground: 0.0,
        wet,
        ..LIGHT
    };
    let mut target = Target::new(&gpu, W, H).unwrap();
    let extent = target.color.extent;
    let camera = Camera::new([0.0; 3], 0.0, 0.0, W, H);
    let rgba = target
        .render_layered(
            |_| {},
            |cmd| renderer.record(cmd, &camera, extent, &light),
            |cmd, inputs| renderer.post(cmd, &camera, extent, &light, inputs),
        )
        .unwrap();
    pixel(&rgba, W / 2, H / 2)
}

#[test]
fn water_darkens_a_pavement_by_its_film_and_more_where_it_stands_low() {
    let dry = pavement(0.0, 31, false)[1];
    assert_eq!(
        pavement(0.0, 0, false)[1],
        dry,
        "dry, its height says nothing"
    );
    // In rain the high part takes the film, the low part a puddle.
    let film = pavement(1.0, 31, false)[1];
    let puddle = pavement(1.0, 0, false)[1];
    assert!(film + 4 < dry, "film {film}, dry {dry}");
    assert!(puddle + 4 < film, "puddle {puddle}, film {film}");
    // After it the film half dries and the puddle stays.
    let drying = pavement(1.2, 31, false)[1];
    assert!(
        film < drying && drying < dry,
        "after {drying}: {film}..{dry}"
    );
    assert!(pavement(1.2, 0, false)[1] < drying);
    // The noise lifts a middling height clear of the water.
    let (low, lifted) = (pavement(1.0, 8, false)[1], pavement(1.0, 8, true)[1]);
    assert!(low < lifted, "low {low}, lifted {lifted}");
}

#[test]
fn water_darkens_road_paint_and_hides_it_under_a_puddles_colour() {
    let paint = |pool, wet, blue| {
        let shading = Shading::Decal {
            select: [0.0, 1.0],
            opacity: 1.0,
            colour: Some([1.0, 0.0, 0.0]),
            wet: scene::DecalWet {
                pool,
                ..Default::default()
            },
        };
        facing_up(shading, wet, blue, false)
    };
    let green = Some([0.0, 1.0, 0.0]);
    let dry = paint(green, 0.0, 31);
    assert_eq!(paint(green, 0.0, 0), dry, "dry, its height says nothing");
    assert!(dry[0] > dry[1] + 40, "dry {dry:?}");
    // High paint takes the film alone, the same whatever its water's colour.
    let film = paint(green, 1.0, 31);
    assert!(film[0] + 4 < dry[0] && film[0] > film[1], "film {film:?}");
    assert_eq!(paint(None, 1.0, 31), film);
    // Low paint is hidden under the water's colour, in rain and after it, or without
    // one only darkened.
    for wet in [1.0, 1.2] {
        let hidden = paint(green, wet, 0);
        assert!(hidden[1] > hidden[0] + 40, "{wet}: {hidden:?}");
        let through = paint(None, wet, 0);
        assert!(through[0] > through[1], "{wet}: {through:?}");
    }
}
