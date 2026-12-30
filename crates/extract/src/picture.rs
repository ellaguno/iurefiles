//! Imagen de un archivo: miniatura o vista previa. Corre en el proceso lector, como todo lo que abre
//! archivos del usuario.

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, Rgb, RgbImage};
use pdfcraft_render::{PageRenderer, RenderConfig, RenderRequest};
use serde::{Deserialize, Serialize};

/// Lado más grande que se puede pedir.
pub const MAX_PX: u32 = 4096;
/// Memoria de una imagen ya abierta (unos 170 megapixeles).
const MAX_ALLOC: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureRequest {
    /// Desde 0; solo cuenta en los PDF.
    pub page: usize,
    /// Lado mayor, en pixeles.
    pub px: u32,
    /// JPEG para guardar miniaturas; si no, PNG, que no ensucia las letras.
    pub jpeg: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Picture {
    /// JPEG o PNG.
    #[serde(with = "b64")]
    pub data: Vec<u8>,
    pub pages: usize,
}

mod b64 {
    use super::STANDARD;
    use base64::Engine as _;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        STANDARD.decode(String::deserialize(d)?).map_err(D::Error::custom)
    }
}

/// ¿Se puede hacer una imagen de un archivo con esta extensión?
pub fn can_picture(ext: &str) -> bool {
    matches!(ext, "pdf" | "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "heif")
}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

pub(crate) fn picture(path: &Path, ext: &str, r: PictureRequest) -> Res<Picture> {
    let bytes = crate::read_all(path)?;
    let px = r.px.clamp(16, MAX_PX);
    let (img, pages) = match ext {
        "pdf" => pdf(bytes, r.page, px)?,
        "heic" | "heif" => (heif(&bytes, px)?, 1),
        _ => (bitmap(bytes)?, 1),
    };
    let img = flatten(&shrink(img, px, r.jpeg));
    let mut data = Vec::new();
    if r.jpeg {
        img.write_with_encoder(JpegEncoder::new_with_quality(&mut data, 82))?;
    } else {
        img.write_with_encoder(PngEncoder::new_with_quality(&mut data, CompressionType::Fast, FilterType::Adaptive))?;
    }
    Ok(Picture { data, pages })
}

fn bitmap(bytes: Vec<u8>) -> Res<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(turn);
    Ok(img)
}

fn heif(bytes: &[u8], px: u32) -> Res<DynamicImage> {
    let op = craft_heif::Options::default();
    // La miniatura que ya trae la foto evita decodificarla entera.
    let d = match craft_heif::decode_thumbnail(bytes, px, &op) {
        Ok(Some(d)) => d,
        _ => craft_heif::decode(bytes, &op)?,
    };
    let img = if d.has_alpha {
        image::ImageBuffer::from_raw(d.width, d.height, d.data).map(DynamicImage::ImageRgba16)
    } else {
        image::ImageBuffer::from_raw(d.width, d.height, d.data).map(DynamicImage::ImageRgb16)
    };
    img.ok_or_else(|| "HEIC incompleto".into())
}

fn pdf(bytes: Vec<u8>, page: usize, px: u32) -> Res<(DynamicImage, usize)> {
    let mut pdf = PageRenderer::new(Arc::new(bytes), RenderConfig::default().on_screen());
    let pages = pdf.page_count();
    if pages == 0 {
        return Err("PDF protegido o dañado".into());
    }
    let page = page.min(pages - 1);
    // Un primer dibujo diminuto dice cuánto mide la página.
    const PROBE: f32 = 0.1;
    let mut draw = |scale, preview| pdf.render(RenderRequest { page, scale, preview, ..RenderRequest::default() });
    let small = draw(PROBE, true);
    let side = small.width.max(small.height).max(1) as f32 / PROBE;
    let p = draw((px as f32 / side).clamp(0.01, 20.0), false);
    if let Some(e) = p.error {
        return Err(e.into());
    }
    // Viene premultiplicado; sobre papel blanco basta sumar lo que falta.
    let rgba: &[u8] = &p.rgba;
    let rgb = rgba.chunks_exact(4).flat_map(|c| match c {
        [r, g, b, a] => [r, g, b].map(|v| v.saturating_add(255 - a)),
        _ => [255; 3],
    });
    let img = RgbImage::from_raw(p.width, p.height, rgb.collect()).ok_or("página incompleta")?;
    Ok((DynamicImage::ImageRgb8(img), pages))
}

fn shrink(img: DynamicImage, px: u32, fast: bool) -> DynamicImage {
    if img.width().max(img.height()) <= px {
        img
    } else if fast {
        img.thumbnail(px, px)
    } else {
        img.resize(px, px, image::imageops::FilterType::Triangle)
    }
}

/// Lo transparente, sobre blanco.
fn flatten(img: &DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    let mix = |v: u8, a: u8| {
        let (v, a) = (u32::from(v), u32::from(a));
        u8::try_from((v * a + 255 * (255 - a)) / 255).unwrap_or(255)
    };
    let mut out = RgbImage::new(rgba.width(), rgba.height());
    for (o, p) in out.pixels_mut().zip(rgba.pixels()) {
        let [r, g, b, a] = p.0;
        *o = Rgb([mix(r, a), mix(g, a), mix(b, a)]);
    }
    out
}
