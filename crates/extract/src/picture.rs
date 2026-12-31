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

use crate::{ExtractError, card, graphic, slides, thumb, web};

/// Lado más grande que se puede pedir.
pub const MAX_PX: u32 = 4096;
/// Memoria de una imagen ya abierta (unos 170 megapixeles).
const MAX_ALLOC: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureRequest {
    /// Desde 0; solo cuenta en lo que tiene páginas.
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

pub(crate) mod b64 {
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
    matches!(
        ext,
        "pdf"
            | "jpg"
            | "jpeg"
            | "jfif"
            | "png"
            | "gif"
            | "webp"
            | "bmp"
            | "tif"
            | "tiff"
            | "heic"
            | "heif"
            | "ico"
            | "tga"
            | "qoi"
            | "hdr"
            | "ppm"
            | "pgm"
            | "pbm"
            | "pnm"
            | "svg"
            | "svgz"
            | "ai"
            | "icns"
            | "psd"
            | "psb"
            | "ttf"
            | "otf"
            | "ttc"
    ) || is_raw(ext)
        || slides::is_slides(ext)
        || iurefiles_media::is_video(ext)
}

/// Fotos sin revelar.
fn is_raw(ext: &str) -> bool {
    matches!(ext, "dng" | "cr2" | "cr3" | "nef" | "arw" | "orf" | "rw2" | "raf" | "srw" | "pef")
}

/// ¿Y una miniatura? También de lo que se lee: su primera página, dibujada.
pub fn can_thumb(ext: &str) -> bool {
    can_picture(ext) || crate::can_read(ext) || card::has_image(ext)
}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

pub(crate) fn picture(path: &Path, ext: &str, r: PictureRequest) -> Res<Picture> {
    let px = r.px.clamp(16, MAX_PX);
    let (img, pages) = match ext {
        // Los de Illustrator llevan dentro un PDF.
        "pdf" | "ai" => pdf(crate::read_all(path)?, r.page, px)?,
        "svg" | "svgz" => (graphic::svg(&crate::read_all(path)?, px).map_err(why)?, 1),
        "psd" | "psb" => (graphic::psd(&crate::read_all(path)?).map_err(why)?, 1),
        "ttf" | "otf" | "ttc" => (graphic::font(&crate::read_all(path)?, px).map_err(why)?, 1),
        "icns" => (graphic::biggest_png(&crate::read_all(path)?).ok_or("sin imagen")?, 1),
        e if is_raw(e) => (graphic::raw(&crate::read_all(path)?).map_err(why)?, 1),
        // Su formato no tiene una marca al principio.
        "tga" => (image::load_from_memory_with_format(&crate::read_all(path)?, image::ImageFormat::Tga)?, 1),
        e if card::has_image(e) => (card::image(path, e, px).map_err(why)?, 1),
        "heic" | "heif" => (heif(&crate::read_all(path)?, px)?, 1),
        // La miniatura de una página que no se deja dibujar es su texto.
        e if web::is_web(e) => match web::draw(path, r.page, px) {
            Err(_) if r.jpeg => (thumb::draw(path, e, px).map_err(why)?, 1),
            r => r.map_err(why)?,
        },
        e if slides::is_slides(e) => slides::draw(path, r.page, px).map_err(why)?,
        e if iurefiles_media::is_video(e) => (video(path, px)?, 1),
        e if can_thumb(e) && !can_picture(e) => (thumb::draw(path, e, px).map_err(why)?, 1),
        _ => (bitmap(crate::read_all(path)?)?, 1),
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

fn why(e: ExtractError) -> String {
    match e {
        ExtractError::Protected => "pide contraseña".into(),
        ExtractError::Other(e) => e,
    }
}

/// Una foto de dentro de un documento, reducida.
pub(crate) fn small_jpeg(bytes: Vec<u8>, px: u32) -> Res<Vec<u8>> {
    let mut data = Vec::new();
    flatten(&shrink(bitmap(bytes)?, px, false)).write_with_encoder(JpegEncoder::new_with_quality(&mut data, 85))?;
    Ok(data)
}

/// Un cuadro del video. Solo se lee ese pedazo del archivo, mida lo que mida.
fn video(path: &Path, px: u32) -> Res<DynamicImage> {
    let p = iurefiles_media::still(path, px)?;
    let img = image::RgbaImage::from_raw(p.width as u32, p.height as u32, p.rgba);
    Ok(DynamicImage::ImageRgba8(img.ok_or("cuadro incompleto")?))
}

pub(crate) fn bitmap(bytes: Vec<u8>) -> Res<DynamicImage> {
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn make(name: &str, data: &[u8], r: PictureRequest) -> Res<(RgbImage, usize)> {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(name);
        std::fs::write(&p, data).unwrap();
        let ext = name.rsplit('.').next().unwrap();
        let out = picture(&p, ext, r)?;
        Ok((image::load_from_memory(&out.data).unwrap().to_rgb8(), out.pages))
    }

    const PAGE: PictureRequest = PictureRequest { page: 0, px: 400, jpeg: false };

    fn near(a: &Rgb<u8>, b: [u8; 3]) -> bool {
        a.0.iter().zip(b).all(|(x, y)| x.abs_diff(y) < 40)
    }

    /// Izquierda roja, derecha azul, en 120 × 80.
    fn halves() -> RgbImage {
        RgbImage::from_fn(120, 80, |x, _| if x < 60 { Rgb([200, 30, 30]) } else { Rgb([30, 30, 200]) })
    }

    #[test]
    fn reduce_y_no_agranda() {
        let mut png = Cursor::new(Vec::new());
        halves().write_to(&mut png, image::ImageFormat::Png).unwrap();
        let small = PictureRequest { page: 0, px: 60, jpeg: true };
        assert_eq!(make("a.png", png.get_ref(), small).unwrap().0.dimensions(), (60, 40));
        assert_eq!(make("a.png", png.get_ref(), PAGE).unwrap().0.dimensions(), (120, 80));
        // Con la extensión equivocada también se abre.
        assert!(make("a.jpg", png.get_ref(), PAGE).is_ok());
    }

    #[test]
    fn lo_transparente_queda_blanco() {
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 0, 0, 0]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        assert_eq!(make("a.png", png.get_ref(), PAGE).unwrap().0.get_pixel(4, 4).0, [255; 3]);
    }

    /// Las fotos de teléfono vienen acostadas y con la orden de girarlas.
    #[test]
    fn respeta_el_giro_de_la_foto() {
        let mut jpg = Vec::new();
        halves().write_with_encoder(JpegEncoder::new_with_quality(&mut jpg, 95)).unwrap();
        // EXIF con orientación 6: un cuarto de vuelta a la derecha.
        let exif = b"\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        jpg.splice(2..2, exif.iter().copied());
        let (img, _) = make("a.jpg", &jpg, PAGE).unwrap();
        assert_eq!(img.dimensions(), (80, 120));
        assert!(near(img.get_pixel(40, 20), [200, 30, 30]) && near(img.get_pixel(40, 100), [30, 30, 200]));
    }

    #[test]
    fn heic() {
        let (img, _) = make("a.heic", include_bytes!("../tests/data/mitades.heic"), PAGE).unwrap();
        assert_eq!(img.dimensions(), (120, 80));
        assert!(near(img.get_pixel(20, 40), [200, 30, 30]) && near(img.get_pixel(100, 40), [30, 30, 200]));
        let (img, _) = make("a.heic", include_bytes!("../tests/data/mitades-girada.heic"), PAGE).unwrap();
        assert_eq!(img.dimensions(), (80, 120));
        assert!(near(img.get_pixel(40, 20), [200, 30, 30]));
    }

    #[test]
    fn pagina_de_pdf() {
        // Dos páginas de 200 × 100; la segunda, con un cuadro rojo a la izquierda.
        let pdf = b"%PDF-1.4
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj
2 0 obj<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2/MediaBox[0 0 200 100]>>endobj
3 0 obj<</Type/Page/Parent 2 0 R>>endobj
4 0 obj<</Type/Page/Parent 2 0 R/Contents 5 0 R>>endobj
5 0 obj<</Length 24>>stream
1 0 0 rg 0 0 100 100 re f
endstream endobj
trailer<</Root 1 0 R>>
%%EOF";
        let (img, pages) = make("a.pdf", pdf, PAGE).unwrap();
        assert_eq!((img.dimensions(), pages), ((400, 200), 2));
        assert_eq!(img.get_pixel(100, 100).0, [255; 3]);
        // Una página de más muestra la última.
        for page in [1, 9] {
            let (img, _) = make("a.pdf", pdf, PictureRequest { page, ..PAGE }).unwrap();
            assert!(near(img.get_pixel(100, 100), [255, 0, 0]) && near(img.get_pixel(300, 100), [255; 3]));
        }
    }

    #[test]
    fn basura_es_error() {
        for name in ["a.pdf", "a.jpg", "a.heic", "a.webp"] {
            for data in [&b""[..], b"no soy una imagen", &[0xff; 300]] {
                assert!(make(name, data, PAGE).is_err(), "{name}");
            }
        }
    }
}
