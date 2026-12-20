use image::{ImageError, ImageFormat, ImageResult, RgbaImage};
use std::fs::{self, File};
use std::io::{self, Cursor, Write};
use std::path::{Path, PathBuf};

pub fn save_png(image: &RgbaImage, path: &Path) -> ImageResult<()> {
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png)?;
    replace(path, png.get_ref()).map_err(ImageError::IoError)
}

/// Writes beside the target first, so that a failure leaves an existing file as it was.
fn replace(path: &Path, contents: &[u8]) -> io::Result<()> {
    let partial = partial_path(path);
    let mut file = File::create_new(&partial)?;
    let written = file.write_all(contents);
    // Windows cannot rename an open file.
    drop(file);
    let saved = written.and_then(|()| fs::rename(&partial, path));
    if saved.is_err() {
        let _ = fs::remove_file(&partial);
    }
    saved
}

fn partial_path(path: &Path) -> PathBuf {
    let mut partial = path.as_os_str().to_owned();
    partial.push(format!(".{}.partial", std::process::id()));
    partial.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deleted when the test ends, even if it fails.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("khe-{name}-{}", std::process::id()));
            fs::create_dir(&folder).unwrap();
            Self(folder)
        }

        fn file(&self, name: &str, contents: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, contents).unwrap();
            path
        }

        fn len(&self) -> usize {
            fs::read_dir(&self.0).unwrap().count()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_saved_screenshot_replaces_only_its_own_file() {
        let folder = Folder::new("replace");
        let path = folder.file("shot.png", "old");
        let other = folder.file("shot.png.partial", "mine");
        let image = RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 255]));
        save_png(&image, &path).unwrap();
        assert_eq!(image::open(&path).unwrap().into_rgba8(), image);
        assert_eq!(fs::read(&other).unwrap(), b"mine");
        assert_eq!(folder.len(), 2);
    }

    #[test]
    fn a_failed_write_keeps_every_existing_file() {
        let folder = Folder::new("write");
        let path = folder.file("shot.png", "old");
        let other = folder.file("shot.png.partial", "mine");
        let taken = partial_path(&path);
        fs::write(&taken, "also mine").unwrap();
        assert!(save_png(&RgbaImage::new(3, 2), &path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(fs::read(&other).unwrap(), b"mine");
        assert_eq!(fs::read(&taken).unwrap(), b"also mine");
    }

    #[test]
    fn a_failed_rename_removes_only_the_partial_file() {
        let folder = Folder::new("rename");
        let other = folder.file("shot.png.partial", "mine");
        // A file cannot take the place of a folder.
        let path = folder.0.join("shot.png");
        fs::create_dir(&path).unwrap();
        assert!(save_png(&RgbaImage::new(3, 2), &path).is_err());
        assert_eq!(fs::read(&other).unwrap(), b"mine");
        assert_eq!(folder.len(), 2);
    }
}
