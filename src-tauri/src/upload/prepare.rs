//! Snapshot inputs before networking so cached bytes always match the uploaded object.
use crate::models::Compression;
use image::{ImageDecoder, ImageEncoder, ImageFormat};
use std::path::{Path, PathBuf};
use tempfile::TempPath;

pub struct Prepared {
    pub name: String,
    pub content_type: String,
    pub source_path: PathBuf,
    pub temporary: Option<TempPath>,
    pub size_bytes: u64,
}

pub async fn prepare(path: &Path, config: &Compression) -> Result<Prepared, String> {
    prepare_with_format(path, config, false).await
}

pub(super) async fn prepare_with_format(
    path: &Path,
    config: &Compression,
    preserve_format: bool,
) -> Result<Prepared, String> {
    let path = path.to_owned();
    let config = config.clone();
    tokio::task::spawn_blocking(move || prepare_blocking(&path, &config, preserve_format))
        .await
        .map_err(|_| "文件准备任务失败".to_string())?
}

fn prepare_blocking(
    path: &Path,
    config: &Compression,
    preserve_format: bool,
) -> Result<Prepared, String> {
    let metadata = if preserve_format {
        std::fs::symlink_metadata(path)
    } else {
        std::fs::metadata(path)
    }
    .map_err(|_| "无法读取待上传文件，请确认文件仍存在且有读取权限".to_string())?;
    if !metadata.is_file() {
        return Err("只能上传普通文件，不能上传目录".into());
    }
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .filter(|n| !n.is_empty())
        .ok_or("文件名不是有效 UTF-8")?
        .to_string();
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut snapshot = tempfile::NamedTempFile::new().map_err(|_| "无法创建上传临时文件")?;
    // io::copy uses a bounded buffer even for multi-gigabyte arbitrary files.
    let size_bytes = std::io::copy(
        &mut std::fs::File::open(path).map_err(|_| "无法打开待上传文件")?,
        snapshot.as_file_mut(),
    )
    .map_err(|_| "无法创建文件快照，请检查临时目录空间")?;
    let snapshot = snapshot.into_temp_path();
    let mut result = Prepared {
        name,
        content_type: mime_guess::from_path(path)
            .first_or_octet_stream()
            .to_string(),
        source_path: snapshot.to_path_buf(),
        temporary: Some(snapshot),
        size_bytes,
    };
    if !config.enabled
        || size_bytes as f64 <= config.threshold.max(0.0) * 1024.0 * 1024.0
        || !["jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff"].contains(&ext.as_str())
    {
        return Ok(result);
    }
    // Decoding untrusted image files is bounded independently of upload file size.
    let mut reader =
        match image::ImageReader::open(&result.source_path).and_then(|r| r.with_guessed_format()) {
            Ok(r) => r,
            Err(_) => return Ok(result),
        };
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    // 目录内只重编码可安全保留格式的静态 JPEG/PNG，其他图片保持原始字节。
    let format = reader.format();
    if preserve_format
        && !matches!(
            (ext.as_str(), format),
            ("jpg" | "jpeg", Some(ImageFormat::Jpeg)) | ("png", Some(ImageFormat::Png))
        )
    {
        return Ok(result);
    }
    let mut output = match tempfile::NamedTempFile::new() {
        Ok(f) => f,
        Err(_) => return Ok(result),
    };
    let encoded = if preserve_format && format == Some(ImageFormat::Png) {
        // PNG 动画使用同一个扩展名，不能压成只有首帧的静态图。
        let Ok(file) = std::fs::File::open(&result.source_path) else {
            return Ok(result);
        };
        let Ok(mut png) = image::codecs::png::PngDecoder::with_limits(
            std::io::BufReader::new(file),
            limits.clone(),
        ) else {
            return Ok(result);
        };
        if !matches!(png.is_apng(), Ok(false)) || limits.reserve(png.total_bytes()).is_err() {
            return Ok(result);
        }
        let mut encoder = image::codecs::png::PngEncoder::new_with_quality(
            output.as_file_mut(),
            image::codecs::png::CompressionType::Best,
            image::codecs::png::FilterType::Adaptive,
        );
        if preserve_image_metadata(&mut png, &mut encoder).is_err() {
            return Ok(result);
        }
        let Ok(decoded) = image::DynamicImage::from_decoder(png) else {
            return Ok(result);
        };
        encoder.write_image(
            decoded.as_bytes(),
            decoded.width(),
            decoded.height(),
            decoded.color().into(),
        )
    } else if preserve_format {
        reader.limits(limits.clone());
        let Ok(mut decoder) = reader.into_decoder() else {
            return Ok(result);
        };
        if limits.reserve(decoder.total_bytes()).is_err() {
            return Ok(result);
        }
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(
            output.as_file_mut(),
            config.quality.clamp(1, 100),
        );
        if preserve_image_metadata(&mut decoder, &mut encoder).is_err() {
            return Ok(result);
        }
        let Ok(decoded) = image::DynamicImage::from_decoder(decoder) else {
            return Ok(result);
        };
        encoder.encode_image(&decoded)
    } else {
        reader.limits(limits);
        let decoded = match reader.decode() {
            Ok(image) => image,
            Err(_) => return Ok(result),
        };
        // JPEG has no alpha: composite transparent pixels onto white rather than black.
        let mut rgb = image::RgbImage::new(decoded.width(), decoded.height());
        for (x, y, p) in decoded.to_rgba8().enumerate_pixels() {
            let a = u16::from(p[3]);
            let blend = |v: u8| ((u16::from(v) * a + 255 * (255 - a)) / 255) as u8;
            rgb.put_pixel(x, y, image::Rgb([blend(p[0]), blend(p[1]), blend(p[2])]));
        }
        image::codecs::jpeg::JpegEncoder::new_with_quality(
            output.as_file_mut(),
            config.quality.clamp(1, 100),
        )
        .encode_image(&rgb)
    };
    if encoded.is_err() {
        return Ok(result);
    }
    let length = match output.as_file().metadata() {
        Ok(m) => m.len(),
        Err(_) => return Ok(result),
    };
    if length >= size_bytes {
        return Ok(result);
    }
    let output = output.into_temp_path();
    if !preserve_format {
        result.name = Path::new(&result.name)
            .with_extension("jpg")
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        result.content_type = "image/jpeg".into();
    }
    result.size_bytes = length;
    result.source_path = output.to_path_buf();
    result.temporary = Some(output);
    Ok(result)
}

/// 除了像素，还保留方向和色彩配置，避免同格式压缩改变照片的显示方向。
fn preserve_image_metadata(
    decoder: &mut impl ImageDecoder,
    encoder: &mut impl ImageEncoder,
) -> image::ImageResult<()> {
    if let Some(exif) = decoder.exif_metadata()? {
        encoder
            .set_exif_metadata(exif)
            .map_err(image::ImageError::Unsupported)?;
    }
    if let Some(icc) = decoder.icc_profile()? {
        encoder
            .set_icc_profile(icc)
            .map_err(image::ImageError::Unsupported)?;
    }
    Ok(())
}
