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
    /// The device cannot hold an image of this size.
    ImageSize { width: u32, height: u32, max: u32 },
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
            Self::ImageSize { width, height, max } => write!(
                f,
                "cannot render a {width}x{height} image: each side must be between 1 and {max} pixels"
            ),
            Self::Capture(reason) => write!(f, "cannot read the rendered image: {reason}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::RequestDevice { source, .. } => Some(source),
            _ => None,
        }
    }
}
