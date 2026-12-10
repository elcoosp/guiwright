//! Frame codecs (§10 "Output: PNG (lossless) or WebP-lossless for trace
//! frames"). Lossless in, lossless out — baselines and trace frames are
//! byte-stable across runs. PNG is the default everywhere (§10 baselines,
//! the archive's pre-webp shape); WebP-lossless is the trace-frame arm
//! behind the archive's `meta.frame_codec` tag, and the
//! [`FrameCodec::encode`]/[`FrameCodec::decode`] dispatch is the one seam
//! callers route through.

use crate::{Image, ShotError};

/// The trace-frame codec (§10): the archive's `meta.frame_codec` tag and
/// its `frames/<seq>.<extension>` naming ride this enum.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrameCodec {
    /// The default: PNG (lossless) — baselines and every pre-webp archive.
    #[default]
    Png,
    /// WebP-lossless — the §10 trace-frame alternative (pure-Rust codec,
    /// no libwebp).
    Webp,
}

impl FrameCodec {
    /// The `meta.frame_codec` tag (the viewer routes by it).
    pub fn tag(self) -> &'static str {
        match self {
            FrameCodec::Png => "png",
            FrameCodec::Webp => "webp",
        }
    }

    /// The archive member extension (`frames/<seq>.<extension>`).
    pub fn extension(self) -> &'static str {
        match self {
            FrameCodec::Png => "png",
            FrameCodec::Webp => "webp",
        }
    }

    /// Parse a `meta.frame_codec` tag. Unknown tags answer `None` — the
    /// caller names them, never guesses.
    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "png" => Some(FrameCodec::Png),
            "webp" => Some(FrameCodec::Webp),
            _ => None,
        }
    }

    /// Read the codec the `GUIWRIGHT_TRACE_CODEC` environment knob names
    /// (the `GUIWRIGHT_TRACE_DIR` rule: session-level trace config rides
    /// the environment). `webp` selects the lossless webp arm, `png` (or
    /// unset, or unparseable) keeps the default — a typo'd value never
    /// silently changes the archive's shape away from png.
    pub fn from_env() -> Self {
        std::env::var("GUIWRIGHT_TRACE_CODEC")
            .ok()
            .and_then(|v| FrameCodec::from_tag(v.trim()))
            .unwrap_or_default()
    }

    /// Encode one RGBA8 frame through this codec.
    pub fn encode(self, image: &Image) -> Result<Vec<u8>, ShotError> {
        match self {
            FrameCodec::Png => encode_png(image),
            FrameCodec::Webp => encode_webp(image),
        }
    }

    /// Decode frame bytes through this codec.
    pub fn decode(self, bytes: &[u8]) -> Result<Image, ShotError> {
        match self {
            FrameCodec::Png => decode_png(bytes),
            FrameCodec::Webp => decode_webp(bytes),
        }
    }
}

/// Encode RGBA8 → PNG bytes (8-bit RGBA, no interlace).
pub fn encode_png(image: &Image) -> Result<Vec<u8>, ShotError> {
    let mut out = Vec::new();
    {
        let mut sink = std::io::BufWriter::new(&mut out);
        let mut encoder = png::Encoder::new(&mut sink, image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| ShotError::Png(e.to_string()))?;
        writer
            .write_image_data(&image.rgba)
            .map_err(|e| ShotError::Png(e.to_string()))?;
    }
    Ok(out)
}

/// Encode RGBA8 → WebP-lossless bytes (§10's trace-frame alternative;
/// the pure-Rust `image` codec — no libwebp). Lossless in, lossless out.
pub fn encode_webp(image: &Image) -> Result<Vec<u8>, ShotError> {
    let mut out = Vec::new();
    let encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
    encoder
        .encode(
            &image.rgba,
            image.width,
            image.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| ShotError::Webp(e.to_string()))?;
    Ok(out)
}

/// Decode WebP-lossless bytes → RGBA8 (the trace-frame reader's arm —
/// the `image` codec answers RGBA8 for lossless frames).
pub fn decode_webp(bytes: &[u8]) -> Result<Image, ShotError> {
    use image::ImageDecoder as _;

    let decoder = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(bytes))
        .map_err(|e| ShotError::Webp(e.to_string()))?;
    let width = decoder.dimensions().0;
    let height = decoder.dimensions().1;
    // The lossless frames this codec writes decode as RGBA8; anything
    // else names itself instead of decoding into a guessed buffer.
    if decoder.color_type() != image::ColorType::Rgba8 {
        return Err(ShotError::Webp(format!(
            "unsupported webp color type {:?} (expect Rgba8 lossless frames)",
            decoder.color_type()
        )));
    }
    let mut buf = vec![0; (width as usize) * (height as usize) * 4];
    decoder
        .read_image(&mut buf)
        .map_err(|e| ShotError::Webp(e.to_string()))?;
    Ok(Image {
        width,
        height,
        rgba: buf,
    })
}

/// Decode PNG bytes → RGBA8 (any source color type is normalized to RGBA8).
pub fn decode_png(bytes: &[u8]) -> Result<Image, ShotError> {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder
        .read_info()
        .map_err(|e| ShotError::Png(e.to_string()))?;
    let mut buf = vec![0; reader.output_buffer_size().expect("png header known")];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| ShotError::Png(e.to_string()))?;
    let width = info.width;
    let height = info.height;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => expand_rgb(&buf[..info.buffer_size()], width, height),
        other => {
            return Err(ShotError::Png(format!(
                "unsupported source color type {other:?} (expect RGBA/RGB baselines)"
            )));
        }
    };
    Ok(Image {
        width,
        height,
        rgba,
    })
}

fn expand_rgb(rgb: &[u8], width: u32, height: u32) -> Vec<u8> {
    let pixels = (width * height) as usize;
    let mut rgba = Vec::with_capacity(pixels * 4);
    for px in rgb.as_chunks::<3>().0 {
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_roundtrip_is_byte_stable() {
        let img = Image::solid(7, 5, [12, 200, 34, 255]);
        let bytes = encode_png(&img).expect("encode");
        let decoded = decode_png(&bytes).expect("decode");
        assert_eq!(decoded, img, "lossless round-trip");
        // Re-encode determinism (same libpng settings → same bytes).
        let bytes2 = encode_png(&img).expect("encode again");
        assert_eq!(bytes, bytes2, "byte-stable output");
    }

    #[test]
    fn rgb_source_normalizes_to_opaque_rgba() {
        // Hand-build an RGB PNG via the encoder.
        let w = 3u32;
        let h = 2u32;
        let mut rgb = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgb.extend_from_slice(&[(x * 80) as u8, (y * 100) as u8, 7]);
            }
        }
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().expect("header");
            wr.write_image_data(&rgb).expect("data");
        }
        let img = decode_png(&out).expect("decode");
        assert_eq!(img.width, w);
        assert_eq!(img.height, h);
        assert_eq!(img.pixel(2, 1), [160, 100, 7, 255]);
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        assert!(decode_png(b"not a png").is_err());
    }

    /// §10 "Output: PNG (lossless) or WebP-lossless for trace frames":
    /// the webp arm is lossless in, lossless out — the decoded bytes
    /// return exactly, and re-encoding is deterministic.
    #[test]
    fn webp_round_trip_is_lossless() {
        let img = Image::solid(9, 6, [180, 20, 240, 255]);
        let bytes = encode_webp(&img).expect("encode");
        assert_ne!(bytes, [] as [u8; 0], "the encoder produced bytes");
        let decoded = decode_webp(&bytes).expect("decode");
        assert_eq!(decoded, img, "lossless round-trip");
        let bytes2 = encode_webp(&img).expect("encode again");
        assert_eq!(bytes, bytes2, "byte-stable output");
    }

    #[test]
    fn webp_garbage_is_an_error_not_a_panic() {
        assert!(decode_webp(b"not a webp").is_err());
    }

    /// The codec tag the archive's `meta.frame_codec` stamps and the
    /// viewer routes by — every codec names its tag and its file
    /// extension, and the tag round-trips.
    #[test]
    fn frame_codec_names_its_tag_and_extension() {
        assert_eq!(FrameCodec::Png.tag(), "png");
        assert_eq!(FrameCodec::Png.extension(), "png");
        assert_eq!(FrameCodec::Webp.tag(), "webp");
        assert_eq!(FrameCodec::Webp.extension(), "webp");
        assert_eq!(FrameCodec::from_tag("png"), Some(FrameCodec::Png));
        assert_eq!(FrameCodec::from_tag("webp"), Some(FrameCodec::Webp));
        assert_eq!(FrameCodec::from_tag("jpeg"), None);
    }
}
