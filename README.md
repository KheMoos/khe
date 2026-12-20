<p align="center">
  <img src="docs/assets/khe-whale-v1.png" alt="Khe icon" width="220">
</p>

# Khe

**Khe is a Rust rendering engine for real-world simulation and scientific visualization.**

Khe develops our own Rust rendering engine for real-world simulation: materials, lighting, fluid surfaces, and scientific visualization. Its companion, [Moo](https://github.com/KheMoos/moo), provides the general physics engine.

## Current state

This is an early rendering prototype using wgpu. It draws particles to an image, with or without a window, and has an egui/winit viewer. High-fidelity materials, fluid reconstruction, and physically based reflection/refraction remain roadmap work. Known rendering and simulation defects remain open; extracting this repository does not fix them.

## Build and run

Install Rust 1.95 or newer. Rendering needs a graphics driver that wgpu supports: a GPU driver, or a software one such as Mesa's llvmpipe. Khe has no CPU renderer of its own.

```sh
cargo test --locked
cargo run --locked
```

The viewer opens with Moo's simulation running. Pause stops it and Resume continues it. Reset returns to the start state and leaves the simulation running or paused. Moo is an early prototype: its particles fall and soon collapse into a thin line on the floor.

### Viewer options

| Option | Effect |
| --- | --- |
| `--adapter=auto` | Use the fastest graphics adapter. This is the default. |
| `--adapter=software` | Use only an adapter that runs on the CPU. |
| `--adapter=NAME` | Use the first adapter whose name contains `NAME`, in any letter case. |
| `--screenshot=FRAME` | Save a screenshot of this frame, counted from 1, and exit. |
| `--screenshot-path=PATH` | Where `--screenshot` and the Screenshot button save their image, always as PNG. The path must end in `.png`. The default is `khe-screenshot.png` in the current directory. An existing file is replaced once the new image is complete. |

```sh
cargo run --locked -- --screenshot=30 --screenshot-path=scene.png
```

A screenshot holds the rendered scene without the panels around it. `--screenshot` still needs a visible window. The viewer prints an error and exits with a non-zero code when it cannot start, cannot draw, or cannot save the screenshot that `--screenshot` asked for.

### Rendering without a window

`Renderer::headless` draws to an image and needs no window or display. Turn off the default `viewer` feature to leave out egui, winit, and Moo. The example also uses the `bytemuck` and `pollster` crates:

```toml
khe = { git = "https://github.com/KheMoos/khe", default-features = false }
```

```rust
use khe::wgpu::{self, util::DeviceExt};
use khe::{AdapterChoice, InstanceInput, Renderer};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut renderer = pollster::block_on(Renderer::headless(&AdapterChoice::Auto, 800, 600))?;
    renderer.update_camera_ortho(800.0, 600.0);

    let particles = [InstanceInput {
        position: [0.0, 0.0, 0.0],
        radius: 50.0,
        color: [1.0; 3],
        padding: 0.0,
    }];
    let instances = renderer
        .device()
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&particles),
            usage: wgpu::BufferUsages::VERTEX,
        });

    renderer.render(&instances, particles.len() as u32);
    renderer.capture()?.save("particles.png")?;
    Ok(())
}
```

`AdapterChoice` also accepts `Software` and `Named`. To draw with a device that you opened yourself, use `Renderer::new`. wgpu's own environment variables, such as `WGPU_BACKEND`, limit which adapters Khe can find.

### Particle input

Khe reads two values per particle, both in world units: the position of the center and the radius. It accepts them in two ways:

- `Renderer::render` draws one vertex buffer of `InstanceInput`, which takes 32 bytes per particle: position (3 × `f32`), radius (`f32`), then 16 bytes that Khe ignores.
- `Renderer::render_with` draws vertex buffers in the caller's own layout, so a simulation's GPU buffer can be drawn without a copy. `Renderer::particle_pipeline` takes that layout once: the position as `Float32x3` at shader location 0 and the radius as `Float32` at location 1. They may come from different buffers, each with its own stride, and may be slices of larger buffers.

Every buffer needs `wgpu::BufferUsages::VERTEX`.

### Tests

The image tests run without a window. On a machine with no graphics adapter they are reported as ignored, with the reason. Set `KHE_REQUIRE_ADAPTER=1` to make them fail instead, for example in CI. An empty value or `0` leaves this off.

### Other notes

The `moo` dependency is pinned to a Git revision for reproducibility. No sibling checkout is required. Optional gRPC support is enabled with `--features grpc` and requires `protoc` during the build.

The `index.html` file is the existing WebAssembly viewer shell. Browser support remains experimental and needs separate validation.

## Development

Khe owns rendering and the current interactive viewer. Moo owns physical state, laws, materials, constraints, and solvers. Changes to the boundary between them should include integration validation and an explicit dependency revision update.

## History

This repository was extracted from the `khe/` directory of [Moo](https://github.com/KheMoos/moo), preserving that directory's Git history. The original shared history and release tags remain in Moo.

## Dependency boundary

This crate depends on Moo for its viewer and simulation backend, both behind the default `viewer` feature. The viewer window runs and draws Moo only through `src/moo_adapter.rs`, which knows Moo's buffer layout and starts, steps, and resets the simulation. Moo does not depend on Khe; this is a one-way dependency, not mutual engine coupling.

The rendering core builds and runs without Moo. A separate viewer/adapter crate that depends on both and translates simulation output into rendering inputs is planned, not yet implemented.

The immediate development priority is Moo correctness, physical validation, and reliable bulk execution. Khe receives necessary maintenance while advanced rendering follows the physics foundation. See the shared [architecture and development order](https://github.com/KheMoos/moo/blob/main/docs/ARCHITECTURE.md).
