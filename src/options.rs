use crate::device::AdapterChoice;
use std::ffi::OsString;
use std::path::PathBuf;

pub const USAGE: &str = "\
Usage: khe [OPTIONS]

  --adapter=auto|software|NAME  Graphics adapter to use: the fastest one (default), only one that
                                runs on the CPU, or the first whose name contains NAME
  --screenshot=FRAME            Save a screenshot of this frame, counted from 1, and exit
  --screenshot-path=PATH        Where --screenshot and the Screenshot button save their PNG
                                image; must end in .png (default: khe-screenshot.png)
  --help                        Show this text";

#[derive(Debug, PartialEq)]
pub struct Options {
    pub adapter: AdapterChoice,
    pub screenshot_frame: Option<u64>,
    pub screenshot_path: PathBuf,
}

impl Options {
    /// Reads the arguments that follow the program name.
    pub fn parse(args: impl Iterator<Item = OsString>) -> Result<Self, String> {
        let mut options = Self {
            adapter: AdapterChoice::Auto,
            screenshot_frame: None,
            screenshot_path: PathBuf::from("khe-screenshot.png"),
        };
        for arg in args {
            let arg = arg
                .into_string()
                .map_err(|arg| format!("{} is not valid UTF-8", arg.to_string_lossy()))?;
            match arg.split_once('=') {
                Some((_, "")) => return Err(format!("{arg} needs a value")),
                Some(("--adapter", "auto")) => options.adapter = AdapterChoice::Auto,
                Some(("--adapter", "software")) => options.adapter = AdapterChoice::Software,
                Some(("--adapter", name)) => {
                    options.adapter = AdapterChoice::Named(name.to_string())
                }
                Some(("--screenshot", frame)) => match frame.parse() {
                    Ok(frame) if frame > 0 => options.screenshot_frame = Some(frame),
                    _ => return Err(format!("{arg} needs a frame number of 1 or more")),
                },
                Some(("--screenshot-path", path)) => {
                    options.screenshot_path = PathBuf::from(path);
                    let extension = options.screenshot_path.extension();
                    if !extension.is_some_and(|e| e.eq_ignore_ascii_case("png")) {
                        return Err(format!("{arg} must end in .png"));
                    }
                }
                _ => return Err(format!("unknown option {arg}")),
            }
        }
        Ok(options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, String> {
        Options::parse(args.iter().map(OsString::from))
    }

    #[test]
    fn defaults_need_no_arguments() {
        let options = parse(&[]).unwrap();
        assert_eq!(options.adapter, AdapterChoice::Auto);
        assert_eq!(options.screenshot_frame, None);
        assert_eq!(options.screenshot_path, PathBuf::from("khe-screenshot.png"));
    }

    #[test]
    fn every_option_is_read() {
        let options = parse(&[
            "--adapter=llvmpipe",
            "--screenshot=30",
            "--screenshot-path=out/a=b.png",
        ])
        .unwrap();
        assert_eq!(options.adapter, AdapterChoice::Named("llvmpipe".into()));
        assert_eq!(options.screenshot_frame, Some(30));
        assert_eq!(options.screenshot_path, PathBuf::from("out/a=b.png"));

        let software = parse(&["--adapter=software"]).unwrap();
        assert_eq!(software.adapter, AdapterChoice::Software);
    }

    #[test]
    fn mistakes_are_errors() {
        for arg in [
            "--screenshot=0",
            "--screenshot=soon",
            "--screenshot=",
            "--screenshot",
            "--adapter=",
            "--screenshots=3",
            "--screenshot-path=shot.jpg",
            "--screenshot-path=shot",
        ] {
            assert!(parse(&[arg]).is_err(), "{arg} was accepted");
        }
    }

    #[test]
    fn the_png_extension_may_be_in_capitals() {
        let options = parse(&["--screenshot-path=SHOT.PNG"]).unwrap();
        assert_eq!(options.screenshot_path, PathBuf::from("SHOT.PNG"));
    }

    #[cfg(unix)]
    #[test]
    fn invalid_utf8_is_an_error() {
        use std::os::unix::ffi::OsStringExt;
        for arg in [&b"--adapter=\xff"[..], b"--screenshot-path=\xff.png"] {
            let arg = OsString::from_vec(arg.to_vec());
            assert!(Options::parse([arg].into_iter()).is_err());
        }
    }
}
