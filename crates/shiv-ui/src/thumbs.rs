//! Slint zero-copy pixel adapter over [`shiv_app::thumbs`].

use slint::{Rgba8Pixel, SharedPixelBuffer};

#[cfg(test)]
pub(crate) use shiv_app::thumbs::{DISPLAY_H, DISPLAY_W, OBSCURED_H, OBSCURED_W};
pub(crate) use shiv_app::thumbs::{Shape, obscured, obscured_any, small_variant, thumb_url};

/// A decoded thumbnail: tightly packed RGBA8 pixels backed by Slint's
/// shared pixel buffer so converting to `slint::Image` is O(1).
#[derive(Clone)]
pub struct SlintImage(SharedPixelBuffer<Rgba8Pixel>);

impl std::fmt::Debug for SlintImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SlintImage")
            .field("width", &self.0.width())
            .field("height", &self.0.height())
            .finish()
    }
}

impl shiv_app::thumbs::PixelBuffer for SlintImage {
    fn from_rgba(width: u32, height: u32, raw: &[u8]) -> Self {
        let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
        buf.make_mut_bytes().copy_from_slice(raw);
        Self(buf)
    }

    fn width(&self) -> u32 {
        self.0.width()
    }

    fn height(&self) -> u32 {
        self.0.height()
    }

    fn rgba(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

impl SlintImage {
    pub(crate) fn to_slint(&self) -> slint::Image {
        slint::Image::from_rgba8(self.0.clone())
    }
}

pub(crate) type Image = SlintImage;
pub(crate) type Cache = shiv_app::thumbs::Cache<SlintImage>;
