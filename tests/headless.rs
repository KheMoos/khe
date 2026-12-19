//! Renders without a window and checks the pixels.
//!
//! The image tests are reported as ignored, with the reason, on a machine without any graphics
//! adapter. Set `KHE_REQUIRE_ADAPTER` to make them fail there instead.

use khe::wgpu::{self, util::DeviceExt};
use khe::{AdapterChoice, Error, InstanceInput, Renderer};
use libtest_mimic::{Arguments, Completion, Failed, Trial};
use std::process::ExitCode;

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
        Err(e @ Error::NoAdapter { .. }) if std::env::var_os("KHE_REQUIRE_ADAPTER").is_none() => {
            Ok(Completion::ignored_with(e))
        }
        Err(e) => Err(Failed::from(e)),
    })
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
    // A vertex buffer cannot be empty, so it holds one particle more than is drawn.
    let mut contents = particles.to_vec();
    contents.push(particle_at(0, 0, 1, 1));
    let instances = renderer
        .device()
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Test Particles"),
            contents: bytemuck::cast_slice(&contents),
            usage: wgpu::BufferUsages::VERTEX,
        });
    renderer.render(&instances, particles.len() as u32);
    renderer.capture()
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
