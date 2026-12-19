use crate::device::AdapterChoice;

#[derive(Debug)]
pub enum Error {
    /// No adapter on this machine fits the choice.
    NoAdapter {
        choice: AdapterChoice,
        details: String,
    },
    /// The adapter exists but cannot provide what was asked of it.
    RequestDevice {
        adapter: String,
        source: wgpu::RequestDeviceError,
    },
    /// The device can never hold an image of this size, or never read one back.
    ImageSize {
        width: u32,
        height: u32,
        max_side: u32,
        max_bytes: u64,
    },
    /// The image is within the device's limits, but the device could not create it.
    CreateImage {
        width: u32,
        height: u32,
        source: wgpu::Error,
    },
    /// The rendered image could not be read back from the device.
    Capture(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoAdapter { choice, details } => {
                match choice {
                    AdapterChoice::Auto => write!(f, "no graphics adapter found")?,
                    AdapterChoice::Software => write!(f, "no software graphics adapter found")?,
                    AdapterChoice::Named(name) => {
                        write!(f, "no usable graphics adapter matches \"{name}\"")?
                    }
                }
                write!(f, ": {details}")
            }
            Self::RequestDevice { adapter, source } => {
                write!(f, "graphics adapter {adapter} cannot be used: {source}")
            }
            Self::ImageSize {
                width,
                height,
                max_side,
                max_bytes,
            } => write!(
                f,
                "cannot render a {width}x{height} image: this device allows 1 to {max_side} pixels \
                 per side and {max_bytes} bytes in total"
            ),
            Self::CreateImage {
                width,
                height,
                source,
            } => write!(f, "cannot create a {width}x{height} image: {source}"),
            Self::Capture(reason) => write!(f, "cannot read the rendered image: {reason}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::RequestDevice { source, .. } => Some(source),
            Self::CreateImage { source, .. } => Some(source),
            _ => None,
        }
    }
}
