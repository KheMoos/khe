use crate::error::Error;

/// Which graphics adapter to render with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AdapterChoice {
    /// The fastest adapter available, which is a software one if there is no GPU.
    #[default]
    Auto,
    /// Only an adapter that runs on the CPU.
    Software,
    /// The first adapter whose description, such as `llvmpipe (vulkan)`, contains this text in
    /// any letter case.
    Named(String),
}

/// Opens a device on the chosen adapter, which can present to `surface` if one is given.
///
/// `required_limits` states what the caller needs. Its texture and buffer sizes are replaced by
/// the adapter's own, so that they never rule an adapter out and images can be as large as the
/// adapter allows.
pub async fn request_device(
    instance: &wgpu::Instance,
    choice: &AdapterChoice,
    surface: Option<&wgpu::Surface<'_>>,
    required_limits: wgpu::Limits,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), Error> {
    let adapter = match choice {
        AdapterChoice::Named(name) => named_adapter(instance, name, surface).await,
        AdapterChoice::Auto | AdapterChoice::Software => instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface,
                force_fallback_adapter: *choice == AdapterChoice::Software,
                apply_limit_buckets: false,
            })
            .await
            .map_err(|e| e.to_string()),
    }
    .map_err(|details| Error::NoAdapter {
        choice: choice.clone(),
        details,
    })?;

    let adapter_limits = adapter.limits();
    let required_limits = wgpu::Limits {
        max_buffer_size: adapter_limits.max_buffer_size,
        ..required_limits.using_resolution(adapter_limits)
    };
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            required_limits,
            ..Default::default()
        })
        .await
        .map_err(|source| Error::RequestDevice {
            adapter: describe(&adapter),
            source,
        })?;
    Ok((adapter, device, queue))
}

async fn named_adapter(
    instance: &wgpu::Instance,
    name: &str,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<wgpu::Adapter, String> {
    let mut adapters = instance.enumerate_adapters(wgpu::Backends::all()).await;
    adapters.retain(|adapter| surface.is_none_or(|s| adapter.is_surface_supported(s)));

    let name = name.to_lowercase();
    match adapters
        .iter()
        .position(|adapter| describe(adapter).to_lowercase().contains(&name))
    {
        Some(index) => Ok(adapters.swap_remove(index)),
        None if adapters.is_empty() => Err("this machine has no usable adapter".to_string()),
        None => {
            let usable: Vec<String> = adapters.iter().map(describe).collect();
            Err(format!("usable adapters are {}", usable.join(", ")))
        }
    }
}

fn describe(adapter: &wgpu::Adapter) -> String {
    let info = adapter.get_info();
    format!("{} ({})", info.name, info.backend)
}
