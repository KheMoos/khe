use crate::device::{AdapterChoice, request_device};
use crate::error::Error;
use glam::Mat4;
use wgpu::util::DeviceExt;

// The byte order of an RGBA image file, and renderable on every backend.
const IMAGE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const BYTES_PER_PIXEL: u32 = 4;

/// One particle in the buffer given to [`Renderer::render`].
///
/// Particles that are laid out differently can be drawn with [`Renderer::particle_pipeline`].
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct InstanceInput {
    pub position: [f32; 3],
    /// In world units, like the position.
    pub radius: f32,
    /// The shader gives every particle the same tint and ignores this.
    pub color: [f32; 3],
    pub padding: f32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct LineVertex {
    pub position: [f32; 3],
    pub color: [f32; 3],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct ViewUniform {
    view_proj: [[f32; 4]; 4],
}

/// Draws particles to an image that it owns. It needs no window.
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,

    shader: wgpu::ShaderModule,
    pipeline_layout: wgpu::PipelineLayout,
    pipeline: wgpu::RenderPipeline,
    view_buffer: wgpu::Buffer,
    view_bind_group: wgpu::BindGroup,

    image: wgpu::Texture,
    image_view: wgpu::TextureView,
}

impl Renderer {
    /// Creates a renderer with a device of its own.
    ///
    /// The device offers only what drawing needs. To share one with other work, such as compute
    /// shaders, open it with [`request_device`] and pass it to [`Renderer::new`].
    pub async fn headless(choice: &AdapterChoice, width: u32, height: u32) -> Result<Self, Error> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let limits = wgpu::Limits::downlevel_webgl2_defaults();
        let (_, device, queue) = request_device(&instance, choice, None, limits).await?;
        Self::new(device, queue, width, height)
    }

    pub fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        width: u32,
        height: u32,
    ) -> Result<Self, Error> {
        let image = create_image(&device, width, height)?;
        let image_view = image.create_view(&wgpu::TextureViewDescriptor::default());

        let view_uniform = ViewUniform {
            view_proj: Mat4::IDENTITY.to_cols_array_2d(),
        };
        let view_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("View Buffer"),
            contents: bytemuck::cast_slice(&[view_uniform]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let shader = device.create_shader_module(wgpu::include_wgsl!("shaders/refraction.wgsl"));

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
            label: Some("view_bind_group_layout"),
        });

        let view_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: view_buffer.as_entire_binding(),
            }],
            label: Some("view_bind_group"),
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Render Pipeline Layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = create_pipeline(
            &device,
            &shader,
            &pipeline_layout,
            &[wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<InstanceInput>() as wgpu::BufferAddress,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32],
            }],
        );

        Ok(Self {
            device,
            queue,
            shader,
            pipeline_layout,
            pipeline,
            view_buffer,
            view_bind_group,
            image,
            image_view,
        })
    }

    /// Replaces the image with an empty one, so views from [`Renderer::image_view`] go stale.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), Error> {
        self.image = create_image(&self.device, width, height)?;
        self.image_view = self
            .image
            .create_view(&wgpu::TextureViewDescriptor::default());
        Ok(())
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    pub fn image_view(&self) -> &wgpu::TextureView {
        &self.image_view
    }

    pub fn update_camera_ortho(&mut self, width: f32, height: f32) {
        // Simple Orthographic projection centered at 0,0
        // Width/Height = World Units visible
        let half_w = width * 0.5;
        let half_h = height * 0.5;

        let proj = Mat4::orthographic_rh(-half_w, half_w, -half_h, half_h, -1000.0, 1000.0);
        let view = Mat4::look_at_rh(
            glam::Vec3::new(0.0, 0.0, 100.0), // Camera at +Z
            glam::Vec3::ZERO,
            glam::Vec3::Y,
        );

        let view_proj = proj * view;
        let uniform = ViewUniform {
            view_proj: view_proj.to_cols_array_2d(),
        };

        self.queue
            .write_buffer(&self.view_buffer, 0, bytemuck::cast_slice(&[uniform]));
    }

    /// Prepares to draw particles from buffers that the caller lays out, for
    /// [`Renderer::render_with`].
    ///
    /// `buffers` says where each particle keeps the two values that Khe reads. Both are in world
    /// units, and they may share a buffer or come from different ones:
    ///
    /// | Shader location | Value | Format |
    /// | --- | --- | --- |
    /// | 0 | position of the center | `Float32x3` |
    /// | 1 | radius | `Float32` |
    ///
    /// Each buffer needs [`wgpu::VertexStepMode::Instance`], so that it advances once per
    /// particle, and the stride from one particle to the next. The stride may skip over values
    /// that Khe does not read.
    ///
    /// # Panics
    ///
    /// If `buffers` lacks one of these values, does not advance with every particle, or describes
    /// a layout that the device cannot read.
    pub fn particle_pipeline(
        &self,
        buffers: &[wgpu::VertexBufferLayout<'_>],
    ) -> wgpu::RenderPipeline {
        // wgpu accepts both, but would draw wrong particles and miss buffers that are too short.
        for (slot, buffer) in buffers.iter().enumerate() {
            assert!(
                buffer.step_mode == wgpu::VertexStepMode::Instance,
                "particle buffer {slot} must use VertexStepMode::Instance"
            );
            assert!(
                buffer.array_stride > 0,
                "particle buffer {slot} must have a stride above 0"
            );
        }
        create_pipeline(&self.device, &self.shader, &self.pipeline_layout, buffers)
    }

    /// Draws the first `count` particles of `instances`, a vertex buffer of [`InstanceInput`].
    /// The buffer may be empty if `count` is 0.
    ///
    /// # Panics
    ///
    /// If `instances` holds fewer than `count` particles.
    pub fn render(&self, instances: &wgpu::Buffer, count: u32) {
        self.render_with(&self.pipeline, &[instances.slice(..)], count);
    }

    /// Draws the first `count` particles of `buffers`, which are all or part of vertex buffers, in
    /// the order that `pipeline` was given their layouts by [`Renderer::particle_pipeline`]. They
    /// may be empty if `count` is 0.
    ///
    /// # Panics
    ///
    /// If a buffer is missing or its slice holds fewer than `count` particles.
    pub fn render_with(
        &self,
        pipeline: &wgpu::RenderPipeline,
        buffers: &[wgpu::BufferSlice<'_>],
        count: u32,
    ) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Render Encoder"),
            });

        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Render Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.image_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.05,
                            g: 0.05,
                            b: 0.08,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });

            // wgpu cannot bind an empty slice.
            if count > 0 {
                render_pass.set_pipeline(pipeline);
                render_pass.set_bind_group(0, &self.view_bind_group, &[]);
                for (slot, &buffer) in (0..).zip(buffers) {
                    render_pass.set_vertex_buffer(slot, buffer);
                }
                render_pass.draw(0..4, 0..count);
            }
        }

        self.queue.submit(std::iter::once(encoder.finish()));
    }

    /// Reads back the image drawn last, waiting for the device to finish it.
    ///
    /// This does not work with WebGPU in a browser, where waiting is not possible: it returns
    /// [`Error::Capture`].
    pub fn capture(&self) -> Result<image::RgbaImage, Error> {
        let size = self.image.size();
        let bytes_per_row = size.width * BYTES_PER_PIXEL;
        let padded_bytes_per_row = padded_bytes_per_row(size.width);

        let (sender, receiver) = std::sync::mpsc::channel();
        let buffer = catch_errors(&self.device, || {
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Capture Buffer"),
                size: u64::from(padded_bytes_per_row) * u64::from(size.height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });

            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("Capture Encoder"),
                });
            encoder.copy_texture_to_buffer(
                self.image.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded_bytes_per_row),
                        rows_per_image: None,
                    },
                },
                size,
            );
            self.queue.submit(std::iter::once(encoder.finish()));

            buffer.map_async(wgpu::MapMode::Read, .., move |result| {
                // The receiver is gone if the capture has already failed.
                let _ = sender.send(result);
            });
            buffer
        })
        .map_err(|e| Error::Capture(e.to_string()))?;
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| Error::Capture(e.to_string()))?;
        receiver
            .try_recv()
            .map_err(|_| Error::Capture("the device did not finish the copy".to_string()))?
            .map_err(|e| Error::Capture(e.to_string()))?;
        let data = buffer
            .get_mapped_range(..)
            .map_err(|e| Error::Capture(e.to_string()))?;

        let mut pixels = Vec::with_capacity(bytes_per_row as usize * size.height as usize);
        for row in data.chunks_exact(padded_bytes_per_row as usize) {
            pixels.extend_from_slice(&row[..bytes_per_row as usize]);
        }
        Ok(image::RgbaImage::from_raw(size.width, size.height, pixels)
            .expect("one row of pixels was copied per image row"))
    }
}

fn create_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    buffers: &[wgpu::VertexBufferLayout<'_>],
) -> wgpu::RenderPipeline {
    let buffers: Vec<_> = buffers.iter().cloned().map(Some).collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Render Pipeline"),
        layout: Some(layout),
        cache: None,
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &buffers,
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: IMAGE_FORMAT,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
    })
}

fn padded_bytes_per_row(width: u32) -> u32 {
    (width * BYTES_PER_PIXEL).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

/// Runs `work` and returns the first error it causes, on which wgpu would otherwise panic.
fn catch_errors<T>(device: &wgpu::Device, work: impl FnOnce() -> T) -> Result<T, wgpu::Error> {
    // A browser reports errors only after control returns to it, and blocking until then panics.
    // Errors go to wgpu's handler for uncaught ones there.
    if cfg!(target_arch = "wasm32") {
        return Ok(work());
    }

    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let value = work();
    let memory = pollster::block_on(memory.pop());
    let validation = pollster::block_on(validation.pop());
    // Running out of memory makes later steps fail validation, so it is the cause.
    match memory.or(validation) {
        Some(e) => Err(e),
        None => Ok(value),
    }
}

fn create_image(device: &wgpu::Device, width: u32, height: u32) -> Result<wgpu::Texture, Error> {
    let limits = device.limits();
    let (max_side, max_bytes) = (limits.max_texture_dimension_2d, limits.max_buffer_size);
    let sides = 1..=max_side;
    if !sides.contains(&width)
        || !sides.contains(&height)
        // Capturing copies the image to a buffer.
        || u64::from(padded_bytes_per_row(width)) * u64::from(height) > max_bytes
    {
        return Err(Error::ImageSize {
            width,
            height,
            max_side,
            max_bytes,
        });
    }
    catch_errors(device, || {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Image"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: IMAGE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    })
    .map_err(|source| Error::CreateImage {
        width,
        height,
        source,
    })
}
