//! Runs Moo's simulation for the viewer and draws it, so that the window and the renderer need
//! not know Moo.

use crate::renderer::Renderer;
use moo::simulation::Simulation;
use wgpu::util::DeviceExt;

/// Moo stores `[x, y, z, mass]` and `[vx, vy, vz, 0]` as `f32` for each particle.
const PARTICLE_STRIDE: wgpu::BufferAddress = 32;

/// A Moo simulation on the renderer's device.
pub struct MooSimulation {
    simulation: Simulation,
    pipeline: wgpu::RenderPipeline,
    /// Moo keeps radii on the CPU only and never changes them while running.
    radii: wgpu::Buffer,
}

impl MooSimulation {
    /// Creates a running simulation that holds Moo's start state.
    pub async fn start(renderer: &Renderer, particle_count: u32) -> Self {
        let device = renderer.device();
        let mut simulation = Simulation::new(device, particle_count).await;
        // Moo uploads its start state only here. Uploading it twice would change nothing.
        simulation.reset(renderer.queue());
        simulation.running = true;

        let pipeline = renderer.particle_pipeline(&[
            wgpu::VertexBufferLayout {
                array_stride: PARTICLE_STRIDE,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3],
            },
            wgpu::VertexBufferLayout {
                array_stride: size_of::<f32>() as wgpu::BufferAddress,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![1 => Float32],
            },
        ]);
        let radii: Vec<f32> = simulation.state.radius.iter().map(|&r| r as f32).collect();
        let radii = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Particle Radii"),
            contents: bytemuck::cast_slice(&radii),
            usage: wgpu::BufferUsages::VERTEX,
        });

        Self {
            simulation,
            pipeline,
            radii,
        }
    }

    /// Moo's own simulation, for inspection.
    pub fn simulation(&self) -> &Simulation {
        &self.simulation
    }

    pub fn particle_count(&self) -> u32 {
        self.simulation.n_particles
    }

    pub fn is_running(&self) -> bool {
        self.simulation.running
    }

    pub fn set_running(&mut self, running: bool) {
        self.simulation.running = running;
    }

    pub fn time_step(&self) -> f32 {
        self.simulation.config.dt
    }

    /// Returns to the start state, and stays running or paused.
    pub fn reset(&mut self, queue: &wgpu::Queue) {
        let running = self.simulation.running;
        self.simulation.reset(queue);
        self.simulation.running = running;
    }

    /// Sets the time step and the mouse, in world units, for the next steps.
    pub fn set_input(&mut self, dt: f32, mouse_pos: [f32; 2], mouse_pressed: bool) {
        // Every step of Moo uploads this, replacing parameters written to the GPU directly.
        let config = &mut self.simulation.config;
        config.dt = dt;
        config.mouse_pos = mouse_pos;
        config.mouse_pressed = mouse_pressed;
    }

    /// Advances the simulation unless it is paused.
    pub fn step(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.simulation.step(device, queue);
    }

    pub fn render(&self, renderer: &Renderer) {
        renderer.render_with(
            &self.pipeline,
            &[
                self.simulation.compute.current_buffer().slice(..),
                self.radii.slice(..),
            ],
            self.particle_count(),
        );
    }
}
