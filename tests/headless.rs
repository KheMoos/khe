//! Renders without a window and checks the pixels.
//!
//! The image tests are reported as ignored, with the reason, on a machine without any graphics
//! adapter. Set `KHE_REQUIRE_ADAPTER=1` to make them fail there instead.

use khe::wgpu::{self, util::DeviceExt};
use khe::{AdapterChoice, Error, InstanceInput, Renderer};
use libtest_mimic::{Arguments, Completion, Failed, Trial};
use std::alloc::{GlobalAlloc, Layout, System};
use std::{
    ffi::OsStr,
    panic::{AssertUnwindSafe, catch_unwind},
    process::ExitCode,
};

/// Refuses huge allocations, so that a test can run out of memory without using it up.
struct LimitedAllocator;

const MAX_ALLOCATION: usize = 1 << 30;

#[global_allocator]
static ALLOCATOR: LimitedAllocator = LimitedAllocator;

// SAFETY: a null pointer reports a failed allocation, and everything else is left to `System`.
unsafe impl GlobalAlloc for LimitedAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() > MAX_ALLOCATION {
            return std::ptr::null_mut();
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

const BACKGROUND: [u8; 4] = [13, 13, 20, 255];
// The middle of a particle that lies between the lines of the refraction shader's grid.
const PARTICLE: [u8; 4] = [7, 17, 40, 255];
// Drivers round the last bit, and the particle is sampled half a pixel from its middle.
const TOLERANCE: u8 = 3;

fn main() -> ExitCode {
    let tests = vec![
        image_test("background_fills_an_image_of_the_requested_size", || {
            let image = draw(&renderer(64, 48)?, &[])?;
            assert_eq!(image.dimensions(), (64, 48));
            for (x, y, _) in image.enumerate_pixels() {
                assert_pixel(&image, x, y, BACKGROUND);
            }
            Ok(())
        }),
        image_test("red_and_blue_are_not_swapped", || {
            let image = draw(&renderer(64, 64)?, &[particle_at(40, 24, 64, 64)])?;
            assert_pixel(&image, 40, 24, PARTICLE);
            assert_pixel(&image, 4, 4, BACKGROUND);
            for (x, y) in [(40, 24), (4, 4)] {
                let [red, _, blue, _] = image.get_pixel(x, y).0;
                assert!(blue > red + 4, "red {red}, blue {blue} at ({x}, {y})");
            }
            Ok(())
        }),
        image_test("row_padding_is_removed", || {
            // 100 pixels take 400 bytes, which the device pads to 512.
            let image = draw(
                &renderer(100, 80)?,
                &[particle_at(20, 10, 100, 80), particle_at(85, 70, 100, 80)],
            )?;
            assert_eq!(image.dimensions(), (100, 80));
            for (x, y, _) in image.enumerate_pixels() {
                let near = |px: u32, py: u32| x.abs_diff(px) <= 10 && y.abs_diff(py) <= 10;
                if !near(20, 10) && !near(85, 70) {
                    assert_pixel(&image, x, y, BACKGROUND);
                }
            }
            assert_pixel(&image, 20, 10, PARTICLE);
            assert_pixel(&image, 85, 70, PARTICLE);
            Ok(())
        }),
        image_test("particles_are_round_and_have_their_radius", || {
            let mut particle = particle_at(40, 24, 64, 64);
            particle.radius = 20.0;
            let image = draw(&renderer(64, 64)?, &[particle])?;
            // Values worked out from the shader's formulas at 0.8 and 0.9 of the radius. From 0.85
            // outwards the particle fades into the background, so the second needs blending.
            for (x, y) in [(56, 24), (40, 8)] {
                assert_pixel(&image, x, y, [13, 23, 45, 255]);
            }
            for (x, y) in [(58, 24), (40, 6)] {
                assert_pixel(&image, x, y, [24, 31, 48, 255]);
            }
            for (x, y) in [(61, 24), (19, 24), (40, 3), (40, 45)] {
                assert_pixel(&image, x, y, BACKGROUND);
            }
            for (x, y) in [(57, 7), (23, 7), (57, 41), (23, 41)] {
                assert_pixel(&image, x, y, BACKGROUND);
            }
            Ok(())
        }),
        image_test("positions_and_radii_may_come_from_separate_buffers", || {
            let renderer = renderer(64, 64)?;
            // The fourth number is the caller's own, and would be a visible wrong radius.
            let positions = [[-16.5f32, 0.5, 0.0, 1.0], [15.5, 0.5, 0.0, 1.0]];
            // The first radius is outside the slice that is drawn.
            let radii = [30.0f32, 4.0, 12.0];
            let pipeline = renderer.particle_pipeline(&[
                wgpu::VertexBufferLayout {
                    array_stride: 16,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                },
                wgpu::VertexBufferLayout {
                    array_stride: 4,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![1 => Float32],
                },
            ]);
            let positions = vertex_buffer(&renderer, bytemuck::cast_slice(&positions));
            let radii = vertex_buffer(&renderer, bytemuck::cast_slice(&radii));
            renderer.render_with(&pipeline, &[positions.slice(..), radii.slice(4..)], 2);
            let image = renderer.capture()?;
            for x in [13, 17, 37, 57] {
                assert_is_particle(&image, x, 31);
            }
            for x in [10, 20, 34, 60] {
                assert_pixel(&image, x, 31, BACKGROUND);
            }
            Ok(())
        }),
        Trial::test(
            "layouts_that_do_not_advance_per_particle_are_refused",
            || {
                let (device, queue) = noop_device(1 << 20);
                let renderer = Renderer::new(device, queue, 64, 64).map_err(Failed::from)?;
                for (array_stride, step_mode, reason) in [
                    (16, wgpu::VertexStepMode::Vertex, "VertexStepMode::Instance"),
                    (0, wgpu::VertexStepMode::Instance, "stride above 0"),
                ] {
                    let layout = wgpu::VertexBufferLayout {
                        array_stride,
                        step_mode,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32],
                    };
                    let refused =
                        catch_unwind(AssertUnwindSafe(|| renderer.particle_pipeline(&[layout])))
                            .expect_err("the layout was accepted");
                    let message = refused.downcast_ref::<String>().expect("a message");
                    assert!(message.contains(reason), "got {message}");
                }
                Ok(())
            },
        ),
        image_test("resize_changes_the_image", || {
            let mut renderer = renderer(64, 64)?;
            draw(&renderer, &[])?;
            renderer.resize(130, 50)?;
            renderer.update_camera_ortho(130.0, 50.0);
            let image = draw(&renderer, &[particle_at(100, 35, 130, 50)])?;
            assert_eq!(image.dimensions(), (130, 50));
            assert_pixel(&image, 100, 35, PARTICLE);
            assert_pixel(&image, 10, 10, BACKGROUND);
            Ok(())
        }),
        image_test("impossible_image_sizes_are_errors", || {
            let mut renderer = renderer(64, 64)?;
            let max = renderer.device().limits().max_texture_dimension_2d;
            for (width, height) in [(0, 64), (64, 0), (max + 1, 64)] {
                let result = renderer.resize(width, height);
                assert!(
                    matches!(result, Err(Error::ImageSize { .. })),
                    "{width}x{height} gave {result:?}"
                );
            }
            Ok(())
        }),
        image_test("capture_from_a_lost_device_is_an_error", || {
            let renderer = renderer(64, 64)?;
            renderer.device().destroy();
            let result = renderer.capture();
            assert!(matches!(result, Err(Error::Capture(_))), "got {result:?}");
            Ok(())
        }),
        image_test("an_adapter_is_found_by_name_in_any_case", || {
            let name = renderer(64, 64)?.device().adapter_info().name;
            for spelling in [name.clone(), name.to_uppercase(), name.to_lowercase()] {
                let choice = AdapterChoice::Named(spelling);
                let found = pollster::block_on(Renderer::headless(&choice, 64, 64))?;
                assert_eq!(found.device().adapter_info().name, name);
            }
            Ok(())
        }),
        Trial::test("image_too_large_to_capture_is_an_error", || {
            // 128 pixels take exactly 512 bytes per row, and 129 are padded to 768.
            let (device, queue) = noop_device(512 * 128);
            let mut renderer = Renderer::new(device, queue, 128, 128).map_err(Failed::from)?;
            let result = renderer.resize(129, 128);
            assert!(
                matches!(result, Err(Error::ImageSize { .. })),
                "got {result:?}"
            );
            Ok(())
        }),
        Trial::test("running_out_of_memory_is_an_error", || {
            // The noop backend allocates buffers but not textures, so only the capture fails.
            let (device, queue) = noop_device(2 * MAX_ALLOCATION as u64);
            let renderer = Renderer::new(device, queue, 1 << 14, 1 << 15).map_err(Failed::from)?;
            match renderer.capture() {
                Err(Error::Capture(reason)) => {
                    assert!(reason.to_lowercase().contains("memory"), "got {reason}")
                }
                other => return Err(format!("got {other:?}").into()),
            }
            Ok(())
        }),
        Trial::test("adapter_requirement_can_be_switched_off", || {
            assert!(is_on(Some(OsStr::new("1"))));
            for off in [None, Some(OsStr::new("")), Some(OsStr::new("0"))] {
                assert!(!is_on(off), "{off:?} is on");
            }
            Ok(())
        }),
        Trial::test("unknown_adapter_is_an_error", || {
            let choice = AdapterChoice::Named("no such adapter".to_string());
            match pollster::block_on(Renderer::headless(&choice, 64, 64)) {
                Err(Error::NoAdapter { choice: failed, .. }) => assert_eq!(failed, choice),
                Err(e) => return Err(format!("wrong error: {e}").into()),
                Ok(_) => return Err("an adapter was found".into()),
            }
            Ok(())
        }),
        Trial::test("software_choice_never_gives_a_gpu", || {
            match pollster::block_on(Renderer::headless(&AdapterChoice::Software, 64, 64)) {
                Ok(renderer) => assert_eq!(
                    renderer.device().adapter_info().device_type,
                    wgpu::DeviceType::Cpu
                ),
                Err(Error::NoAdapter { choice, .. }) => {
                    assert_eq!(choice, AdapterChoice::Software)
                }
                Err(e) => return Err(format!("wrong error: {e}").into()),
            }
            Ok(())
        }),
    ];
    libtest_mimic::run(&Arguments::from_args(), tests).exit_code()
}

fn image_test(name: &str, body: fn() -> Result<(), Error>) -> Trial {
    Trial::ignorable_test(name, move || match body() {
        Ok(()) => Ok(Completion::Completed),
        Err(
            e @ Error::NoAdapter {
                choice: AdapterChoice::Auto,
                ..
            },
        ) if !is_on(std::env::var_os("KHE_REQUIRE_ADAPTER").as_deref()) => {
            Ok(Completion::ignored_with(e))
        }
        Err(e) => Err(Failed::from(e)),
    })
}

fn is_on(variable: Option<&OsStr>) -> bool {
    variable.is_some_and(|value| !value.is_empty() && value != "0")
}

/// A device that draws nothing, from an adapter with this buffer limit and no other.
fn noop_device(max_buffer_size: u64) -> (wgpu::Device, wgpu::Queue) {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::NOOP;
    descriptor.backend_options.noop = wgpu::NoopBackendOptions {
        limits: Some(wgpu::Limits {
            max_buffer_size,
            ..wgpu::Limits::unlimited()
        }),
        ..wgpu::NoopBackendOptions::enabled()
    };
    let instance = wgpu::Instance::new(descriptor);
    let limits = wgpu::Limits::downlevel_webgl2_defaults();
    let (_, device, queue) = pollster::block_on(khe::request_device(
        &instance,
        &AdapterChoice::Auto,
        None,
        limits,
    ))
    .expect("the noop backend always has an adapter");
    (device, queue)
}

/// A renderer whose camera shows one world unit per pixel.
fn renderer(width: u32, height: u32) -> Result<Renderer, Error> {
    let mut renderer = pollster::block_on(Renderer::headless(&AdapterChoice::Auto, width, height))?;
    renderer.update_camera_ortho(width as f32, height as f32);
    Ok(renderer)
}

fn particle_at(x: u32, y: u32, width: u32, height: u32) -> InstanceInput {
    InstanceInput {
        position: [
            x as f32 + 0.5 - width as f32 / 2.0,
            height as f32 / 2.0 - y as f32 - 0.5,
            0.0,
        ],
        radius: 8.0,
        color: [0.0; 3],
        padding: 0.0,
    }
}

fn draw(renderer: &Renderer, particles: &[InstanceInput]) -> Result<image::RgbaImage, Error> {
    let instances = vertex_buffer(renderer, bytemuck::cast_slice(particles));
    renderer.render(&instances, particles.len() as u32);
    renderer.capture()
}

fn vertex_buffer(renderer: &Renderer, contents: &[u8]) -> wgpu::Buffer {
    renderer
        .device()
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Test Particles"),
            contents,
            usage: wgpu::BufferUsages::VERTEX,
        })
}

/// For any point inside a particle, where the shader's grid and highlight change the color.
#[track_caller]
fn assert_is_particle(image: &image::RgbaImage, x: u32, y: u32) {
    let actual = image.get_pixel(x, y).0;
    assert!(
        actual[2] > BACKGROUND[2] + 10,
        "pixel ({x}, {y}) is {actual:?}, which is not a particle"
    );
}

#[track_caller]
fn assert_pixel(image: &image::RgbaImage, x: u32, y: u32, expected: [u8; 4]) {
    let actual = image.get_pixel(x, y).0;
    let close = actual
        .iter()
        .zip(expected)
        .all(|(a, e)| a.abs_diff(e) <= TOLERANCE);
    assert!(
        close,
        "pixel ({x}, {y}) is {actual:?}, expected {expected:?}"
    );
}
