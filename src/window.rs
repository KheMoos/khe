use crate::device::{AdapterChoice, request_device};
use crate::error::Error;
use crate::moo_adapter::MooSimulation;
use crate::options::{Options, USAGE};
use crate::renderer::Renderer;
use crate::screenshot::save_png;
use crate::surface::WindowSurface;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use winit::{
    event::*,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy, OwnedDisplayHandle},
    window::Window,
};

#[cfg(target_arch = "wasm32")]
use winit::platform::web::WindowExtWebSys;

/// Why the viewer could not start, or stopped early.
#[derive(Debug)]
pub enum ViewerError {
    Usage(String),
    EventLoop(winit::error::EventLoopError),
    Window(winit::error::OsError),
    CreateSurface(wgpu::CreateSurfaceError),
    UnsupportedSurface,
    SurfaceLost,
    SurfaceValidation,
    Render(Error),
    SaveScreenshot {
        path: PathBuf,
        source: image::ImageError,
    },
    NeverVisible,
    ClosedBeforeScreenshot {
        frame: u64,
    },
}

impl std::fmt::Display for ViewerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Usage(mistake) => write!(f, "{mistake}\n\n{USAGE}"),
            Self::EventLoop(e) => write!(f, "cannot run the window event loop: {e}"),
            Self::Window(e) => write!(f, "cannot open a window: {e}"),
            Self::CreateSurface(e) => write!(f, "cannot draw to the window: {e}"),
            Self::UnsupportedSurface => {
                f.write_str("cannot draw to the window: the graphics adapter does not support it")
            }
            Self::SurfaceLost => f.write_str("cannot draw to the window: the surface was lost"),
            // wgpu reports a lost device as a validation failure here.
            Self::SurfaceValidation => f.write_str(
                "cannot draw to the window: surface validation failed; the GPU device may have been lost",
            ),
            Self::Render(e) => e.fmt(f),
            Self::SaveScreenshot { path, source } => {
                write!(f, "cannot save the screenshot to {}: {source}", path.display())
            }
            Self::NeverVisible => write!(
                f,
                "no screenshot was taken: the window was not visible for {} seconds",
                SCREENSHOT_TIMEOUT.as_secs()
            ),
            Self::ClosedBeforeScreenshot { frame } => write!(
                f,
                "no screenshot was taken: the window was closed before frame {frame}"
            ),
        }
    }
}

impl std::error::Error for ViewerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::EventLoop(e) => Some(e),
            Self::Window(e) => Some(e),
            Self::CreateSurface(e) => Some(e),
            Self::Render(e) => Some(e),
            Self::SaveScreenshot { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<Error> for ViewerError {
    fn from(e: Error) -> Self {
        Self::Render(e)
    }
}

struct AsyncInitData {
    renderer: Renderer,
    surface: WindowSurface,
    sim: MooSimulation,
    gui: Gui,
}

type InitResult = Result<AsyncInitData, ViewerError>;

async fn init(
    window: Arc<Window>,
    display: OwnedDisplayHandle,
    adapter: AdapterChoice,
) -> InitResult {
    // GLES cannot present on Wayland unless the instance knows the display connection.
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle_from_env(
        Box::new(display),
    ));
    let surface = instance
        .create_surface(window.clone())
        .map_err(ViewerError::CreateSurface)?;
    // The simulation's compute shaders run on this device too, and need more than drawing does.
    let limits = wgpu::Limits::default();
    let (adapter, device, queue) =
        request_device(&instance, &adapter, Some(&surface), limits).await?;

    // A window can start out without any area, which an image cannot.
    let size = window.inner_size();
    let (width, height) = (size.width.max(1), size.height.max(1));
    let mut renderer = Renderer::new(device.clone(), queue, width, height)?;
    let [world_width, world_height] = camera_size([width, height]);
    renderer.update_camera_ortho(world_width, world_height);
    let surface = WindowSurface::new(surface, &adapter, device, width, height)?;

    let sim = MooSimulation::start(&renderer, 4096).await;

    let egui_ctx = egui::Context::default();
    let egui_state = EguiState::new(
        egui_ctx.clone(),
        egui::ViewportId::ROOT,
        &window,
        Some(window.scale_factor() as f32),
        None,
        Some(2048),
    );
    let mut egui_renderer = EguiRenderer::new(
        renderer.device(),
        surface.format(),
        egui_wgpu::RendererOptions::default(),
    );
    let texture_id = egui_renderer.register_native_texture(
        renderer.device(),
        renderer.image_view(),
        wgpu::FilterMode::Linear,
    );
    let gui = Gui::new(
        egui_ctx,
        egui_state,
        egui_renderer,
        texture_id,
        sim.time_step(),
    );

    Ok(AsyncInitData {
        renderer,
        surface,
        sim,
        gui,
    })
}

fn save_screenshot(renderer: &Renderer, path: &Path) -> Result<(), ViewerError> {
    let image = renderer.capture()?;
    save_png(&image, path).map_err(|source| ViewerError::SaveScreenshot {
        path: path.to_path_buf(),
        source,
    })
}

use egui_wgpu::Renderer as EguiRenderer;
use egui_winit::State as EguiState;

pub struct Gui {
    ctx: egui::Context,
    state: EguiState,
    renderer: EguiRenderer,

    // UI State
    steps_per_frame: usize,
    time_step: f32,
    frame_rate: FrameRate,

    // Interaction
    cursor_pos: Option<[f32; 2]>,
    mouse_pressed: bool,

    // Viewport
    texture_id: egui::TextureId,

    // Screenshot button
    screenshot_requested: bool,
    screenshot_status: String,
}

impl Gui {
    fn new(
        ctx: egui::Context,
        state: EguiState,
        renderer: EguiRenderer,
        texture_id: egui::TextureId,
        time_step: f32,
    ) -> Self {
        Self {
            ctx,
            state,
            renderer,
            steps_per_frame: 1,
            time_step,
            frame_rate: FrameRate::default(),
            cursor_pos: None,
            mouse_pressed: false,
            texture_id,
            screenshot_requested: false,
            screenshot_status: String::new(),
        }
    }
}

/// The part of the world that the camera shows in an image of this many pixels.
fn camera_size([width, height]: [u32; 2]) -> [f32; 2] {
    const WORLD_WIDTH: f32 = 800.0;
    [WORLD_WIDTH, WORLD_WIDTH * height as f32 / width as f32]
}

/// The world position under the mouse. The viewport shows the whole camera image, stretched to
/// fit, so its own shape does not matter.
fn world_position(mouse: egui::Pos2, viewport: egui::Rect, camera_size: [f32; 2]) -> [f32; 2] {
    let from_center = (mouse - viewport.center()) / viewport.size();
    // The mouse's y axis points down.
    [
        from_center.x * camera_size[0],
        -from_center.y * camera_size[1],
    ]
}

/// The average frame rate, renewed often enough to follow changes and rarely enough to read.
#[derive(Default)]
struct FrameRate {
    /// When the current average began, in seconds.
    since: Option<f64>,
    frames: u32,
    fps: Option<f64>,
}

impl FrameRate {
    const PERIOD: f64 = 0.5;

    /// Counts a frame that starts at `time`, in seconds, and returns the last finished average.
    fn update(&mut self, time: f64) -> Option<f64> {
        let since = *self.since.get_or_insert(time);
        let elapsed = time - since;
        if elapsed >= Self::PERIOD {
            self.fps = Some(f64::from(self.frames) / elapsed);
            self.since = Some(time);
            self.frames = 0;
        }
        self.frames += 1;
        self.fps
    }
}

fn time_step_slider(ui: &mut egui::Ui, time_step: &mut f32) {
    ui.add(
        egui::Slider::new(time_step, 1e-4..=1e-1)
            .logarithmic(true)
            .text("Time step"),
    );
}

use winit::application::ApplicationHandler;
use winit::window::WindowId;

// Roughly one frame at 60 Hz.
const SURFACE_RETRY: std::time::Duration = std::time::Duration::from_millis(16);

// Longer than the covered frames that macOS reports while a new window is appearing.
const SCREENSHOT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

struct App {
    #[allow(unused)]
    proxy: EventLoopProxy<InitResult>,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    surface: Option<WindowSurface>,
    sim: Option<MooSimulation>,
    gui: Option<Gui>,

    // UI State for initialization
    init_width: f64,
    init_height: f64,

    // Automation
    frame_count: u64,
    /// Cleared once the frame is saved.
    screenshot_frame: Option<u64>,
    screenshot_path: PathBuf,
    undrawable_since: Option<std::time::Instant>,

    adapter: AdapterChoice,
    failure: Option<ViewerError>,
}

impl App {
    fn new(proxy: EventLoopProxy<InitResult>, options: Options) -> Self {
        Self {
            proxy,
            window: None,
            renderer: None,
            surface: None,
            sim: None,
            gui: None,
            init_width: 800.0,
            init_height: 600.0,
            frame_count: 0,
            screenshot_frame: options.screenshot_frame,
            screenshot_path: options.screenshot_path,
            undrawable_since: None,
            adapter: options.adapter,
            failure: None,
        }
    }

    fn start(&mut self, event_loop: &ActiveEventLoop, init: InitResult) {
        match init {
            Ok(data) => {
                self.renderer = Some(data.renderer);
                self.surface = Some(data.surface);
                self.sim = Some(data.sim);
                self.gui = Some(data.gui);
            }
            Err(e) => self.fail(event_loop, e),
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: ViewerError) {
        self.failure = Some(error);
        event_loop.exit();
    }
}

impl ApplicationHandler<InitResult> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            let window_attrs = Window::default_attributes()
                .with_title("Khe (version 0.0.4)")
                .with_inner_size(winit::dpi::LogicalSize::new(
                    self.init_width,
                    self.init_height,
                ));

            let window = match event_loop.create_window(window_attrs) {
                Ok(window) => Arc::new(window),
                Err(e) => return self.fail(event_loop, ViewerError::Window(e)),
            };
            self.window = Some(window.clone());

            // WASM: Append Canvas
            #[cfg(target_arch = "wasm32")]
            {
                use winit::platform::web::WindowExtWebSys;
                web_sys::window()
                    .and_then(|win| win.document())
                    .and_then(|doc| {
                        let dst = doc.get_element_by_id("khe-canvas")?;
                        let canvas = window.canvas()?;
                        dst.append_child(&canvas).ok()?;
                        Some(())
                    })
                    .expect("Failed to append canvas to document");
            }

            let init = init(
                window,
                event_loop.owned_display_handle(),
                self.adapter.clone(),
            );

            #[cfg(not(target_arch = "wasm32"))]
            self.start(event_loop, pollster::block_on(init));

            #[cfg(target_arch = "wasm32")]
            {
                let proxy = self.proxy.clone();
                wasm_bindgen_futures::spawn_local(async move {
                    let sent = proxy.send_event(init.await);
                    assert!(sent.is_ok(), "Failed to send init event");
                });
            }
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        if let StartCause::ResumeTimeReached { .. } = cause {
            event_loop.set_control_flow(ControlFlow::Poll);
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, init: InitResult) {
        self.start(event_loop, init);
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let window = match self.window.as_ref() {
            Some(w) => w,
            None => return,
        };

        let gui = match self.gui.as_mut() {
            Some(g) => g,
            None => return,
        };

        // Pass to egui
        let _ = gui.state.on_window_event(window, &event);

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(physical_size) => {
                // A minimized window has no area to draw.
                if physical_size.width == 0 || physical_size.height == 0 {
                    return;
                }
                if let (Some(renderer), Some(surface)) =
                    (self.renderer.as_mut(), self.surface.as_mut())
                {
                    if let Err(e) = renderer.resize(physical_size.width, physical_size.height) {
                        return self.fail(event_loop, e.into());
                    }
                    surface.resize(physical_size.width, physical_size.height);
                    gui.renderer.update_egui_texture_from_wgpu_texture(
                        renderer.device(),
                        renderer.image_view(),
                        wgpu::FilterMode::Linear,
                        gui.texture_id,
                    );
                    let [world_width, world_height] = camera_size(surface.size());
                    renderer.update_camera_ortho(world_width, world_height);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                gui.cursor_pos = Some([position.x as f32, position.y as f32]);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if button == MouseButton::Left {
                    gui.mouse_pressed = state == ElementState::Pressed;
                }
            }
            WindowEvent::RedrawRequested => {
                let (Some(renderer), Some(surface), Some(sim)) = (
                    self.renderer.as_ref(),
                    self.surface.as_ref(),
                    self.sim.as_mut(),
                ) else {
                    return;
                };

                // Acquired before any simulation work so that a frame that cannot be shown does
                // not advance the simulation.
                let frame = match surface.acquire_frame() {
                    Ok(Some(frame)) => frame,
                    Ok(None) => {
                        // Nobody may be there to uncover the window during an automated capture.
                        if self.screenshot_frame.is_some() {
                            let since = *self
                                .undrawable_since
                                .get_or_insert_with(std::time::Instant::now);
                            if since.elapsed() >= SCREENSHOT_TIMEOUT {
                                return self.fail(event_loop, ViewerError::NeverVisible);
                            }
                        }
                        // Metal reports a covered window without blocking, so retrying on every
                        // loop iteration would spin.
                        event_loop.set_control_flow(ControlFlow::wait_duration(SURFACE_RETRY));
                        return;
                    }
                    Err(e) => return self.fail(event_loop, e),
                };
                event_loop.set_control_flow(ControlFlow::Poll);
                self.undrawable_since = None;

                let mut world_mouse = [0.0, 0.0];
                let mut is_interacting = false;

                // Egui Frame
                let raw_input = gui.state.take_egui_input(window);
                // Not in the closure below, which egui may run more than once per frame.
                let fps = raw_input.time.and_then(|time| gui.frame_rate.update(time));
                let mut full_output = gui.ctx.run_ui(raw_input, |ui| {
                    // 1. Side Panel (Settings)
                    egui::Panel::left("settings_panel")
                        .resizable(true)
                        .default_size(200.0)
                        .show(ui, |ui| {
                            ui.heading("Configuration");
                            ui.separator();

                            if ui
                                .button(if sim.is_running() {
                                    "⏸ Pause"
                                } else {
                                    "▶ Resume"
                                })
                                .clicked()
                            {
                                sim.set_running(!sim.is_running());
                            }
                            if ui.button("⟲ Reset").clicked() {
                                sim.reset(renderer.queue());
                            }

                            if ui.button("📷 Screenshot").clicked() {
                                gui.screenshot_requested = true;
                            }
                            ui.label(&gui.screenshot_status);

                            ui.separator();
                            ui.label("Simulation Parameters");
                            ui.add(
                                egui::Slider::new(&mut gui.steps_per_frame, 1..=20)
                                    .text("Steps/Frame"),
                            );
                            time_step_slider(ui, &mut gui.time_step);

                            ui.separator();
                            ui.label("Stats");
                            ui.label(format!("Particles: {}", sim.particle_count()));
                            ui.label(match fps {
                                Some(fps) => format!("FPS: {fps:.1}"),
                                None => "FPS: measuring".to_string(),
                            });
                        });

                    // 2. Central Panel (Viewport)
                    egui::CentralPanel::default().show(ui, |ui| {
                        // Draw Offscreen Texture
                        let available_size = ui.available_size();
                        let img = egui::Image::new(egui::load::SizedTexture::new(
                            gui.texture_id,
                            available_size,
                        ));
                        let response = ui.add(img);

                        // Input Translation: Viewport(UI) -> World
                        let rect = response.rect;
                        #[allow(clippy::collapsible_if)]
                        if let Some(mouse_pos) = ui.input(|i| i.pointer.hover_pos()) {
                            if rect.contains(mouse_pos) {
                                world_mouse =
                                    world_position(mouse_pos, rect, camera_size(surface.size()));

                                // Only interact if hovering viewport
                                if ui.input(|i| i.pointer.primary_down()) {
                                    is_interacting = true;
                                }
                            }
                        }
                    });
                });

                sim.set_input(gui.time_step, world_mouse, is_interacting);
                for _ in 0..gui.steps_per_frame {
                    sim.step(renderer.device(), renderer.queue());
                }

                gui.state
                    .handle_platform_output(window, full_output.platform_output);
                let clipped_primitives = gui
                    .ctx
                    .tessellate(full_output.shapes, full_output.pixels_per_point);

                let screen_descriptor = egui_wgpu::ScreenDescriptor {
                    size_in_pixels: surface.size(),
                    pixels_per_point: window.scale_factor() as f32,
                };

                // Handle Texture Deltas (Fonts, User Images)
                // Drained because egui asserts the deltas are empty when the frame output drops.
                for (id, image_deltas) in full_output.textures_delta.set.drain() {
                    for image_delta in &image_deltas {
                        gui.renderer.update_texture(
                            renderer.device(),
                            renderer.queue(),
                            id,
                            image_delta,
                        );
                    }
                }

                sim.render(renderer);
                surface.present_gui(
                    renderer.queue(),
                    frame,
                    &mut gui.renderer,
                    &clipped_primitives,
                    &screen_descriptor,
                );

                // The primitives painted above may still use these textures.
                for id in full_output.textures_delta.free.drain() {
                    gui.renderer.free_texture(&id);
                }

                self.frame_count += 1;
                let scheduled = self.screenshot_frame == Some(self.frame_count);
                if scheduled || gui.screenshot_requested {
                    gui.screenshot_requested = false;
                    let saved = save_screenshot(renderer, &self.screenshot_path);
                    if scheduled {
                        self.screenshot_frame = None;
                        match saved {
                            Ok(()) => {
                                println!("Screenshot saved to {}", self.screenshot_path.display());
                                event_loop.exit();
                            }
                            Err(e) => self.fail(event_loop, e),
                        }
                    } else {
                        gui.screenshot_status = match saved {
                            Ok(()) => format!("Saved to {}", self.screenshot_path.display()),
                            Err(e) => e.to_string(),
                        };
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // While a surface retry is pending, the wait deadline schedules the next redraw.
        if event_loop.control_flow() == ControlFlow::Poll
            && let Some(window) = self.window.as_ref()
        {
            window.request_redraw();
        }
    }
}

/// Opens the viewer, configured by the command line, and returns when it closes.
pub fn run() -> Result<(), ViewerError> {
    if std::env::args_os().any(|arg| arg == "--help") {
        println!("{USAGE}");
        return Ok(());
    }
    let options = Options::parse(std::env::args_os().skip(1)).map_err(ViewerError::Usage)?;

    let event_loop = EventLoop::<InitResult>::with_user_event()
        .build()
        .map_err(ViewerError::EventLoop)?;
    event_loop.set_control_flow(ControlFlow::Poll);

    let proxy = event_loop.create_proxy();
    let mut app = App::new(proxy, options);
    event_loop
        .run_app(&mut app)
        .map_err(ViewerError::EventLoop)?;
    match (app.failure, app.screenshot_frame) {
        (Some(e), _) => Err(e),
        (None, Some(frame)) => Err(ViewerError::ClosedBeforeScreenshot { frame }),
        (None, None) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mouse_is_where_the_stretched_image_shows_it() {
        let camera = camera_size([1600, 1200]);
        assert_eq!(camera, [800.0, 600.0]);
        // Beside the settings panel, the viewport is narrower than the window.
        let viewport = egui::Rect::from_min_size(egui::pos2(200.0, 0.0), egui::vec2(600.0, 600.0));
        for (mouse, world) in [
            ([500.0, 300.0], [0.0, 0.0]),
            ([500.0, 500.0], [0.0, -200.0]),
            ([200.0, 0.0], [-400.0, 300.0]),
            ([800.0, 600.0], [400.0, -300.0]),
        ] {
            let actual = world_position(mouse.into(), viewport, camera);
            for (actual, world) in actual.iter().zip(world) {
                assert!(
                    (actual - world).abs() < 0.01,
                    "{mouse:?} gave {actual}, not {world}"
                );
            }
        }
    }

    #[test]
    fn the_frame_rate_is_measured() {
        let mut frame_rate = FrameRate::default();
        assert_eq!(frame_rate.update(5.0), None);
        for (frame_time, fps) in [(0.125, 8.0), (0.0625, 16.0), (2.0, 0.5)] {
            let mut time = frame_rate.since.unwrap();
            let mut shown = None;
            for _ in 0..16 {
                time += frame_time;
                shown = frame_rate.update(time);
            }
            assert_eq!(shown, Some(fps));
        }
    }

    #[test]
    fn an_untouched_slider_keeps_the_exact_time_step() {
        let mut time_step = 0.005;
        egui::__run_test_ui(|ui| time_step_slider(ui, &mut time_step));
        assert_eq!(time_step, 0.005);
    }
}
