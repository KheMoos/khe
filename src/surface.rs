use crate::window::ViewerError;

pub struct Frame {
    texture: wgpu::SurfaceTexture,
    suboptimal: bool,
}

/// The window's side of drawing: it shows the GUI, which contains the renderer's image.
pub struct WindowSurface {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    config: wgpu::SurfaceConfiguration,
}

impl WindowSurface {
    pub fn new(
        surface: wgpu::Surface<'static>,
        adapter: &wgpu::Adapter,
        device: wgpu::Device,
        width: u32,
        height: u32,
    ) -> Result<Self, ViewerError> {
        let config = wgpu::SurfaceConfiguration {
            present_mode: wgpu::PresentMode::Fifo,
            ..surface
                .get_default_config(adapter, width, height)
                .ok_or(ViewerError::UnsupportedSurface)?
        };
        surface.configure(&device, &config);
        Ok(Self {
            surface,
            device,
            config,
        })
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    pub fn size(&self) -> [u32; 2] {
        [self.config.width, self.config.height]
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    /// Returns `None` when nothing can be drawn yet and acquisition should be retried later.
    pub fn acquire_frame(&self) -> Result<Option<Frame>, ViewerError> {
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture) => Ok(Some(Frame {
                texture,
                suboptimal: false,
            })),
            wgpu::CurrentSurfaceTexture::Suboptimal(texture) => Ok(Some(Frame {
                texture,
                suboptimal: true,
            })),
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                Ok(None)
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                Ok(None)
            }
            // Recovering means recreating the surface from the instance and window, which are not
            // kept here.
            wgpu::CurrentSurfaceTexture::Lost => Err(ViewerError::SurfaceLost),
            wgpu::CurrentSurfaceTexture::Validation => Err(ViewerError::SurfaceValidation),
        }
    }

    pub fn present_gui(
        &self,
        queue: &wgpu::Queue,
        frame: Frame,
        gui_renderer: &mut egui_wgpu::Renderer,
        primitives: &[egui::ClippedPrimitive],
        screen_descriptor: &egui_wgpu::ScreenDescriptor,
    ) {
        let view = frame
            .texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("GUI Encoder"),
            });

        gui_renderer.update_buffers(
            &self.device,
            queue,
            &mut encoder,
            primitives,
            screen_descriptor,
        );
        {
            let mut gui_pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("GUI Render Pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    occlusion_query_set: None,
                    timestamp_writes: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            gui_renderer.render(&mut gui_pass, primitives, screen_descriptor);
        }

        queue.submit(std::iter::once(encoder.finish()));
        queue.present(frame.texture);

        // A suboptimal texture still presents; the surface can only be reconfigured once it is released.
        if frame.suboptimal {
            self.surface.configure(&self.device, &self.config);
        }
    }
}
