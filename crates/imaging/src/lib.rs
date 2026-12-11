//! 이미지 메타데이터 조회, 파일 해시, 갤러리 썸네일 생성, 원본 PNG의 무손실 WebP 변환.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Cursor};
use std::path::{Path, PathBuf};

use fast_image_resize::images::Image as FirImage;
use fast_image_resize::{PixelType, ResizeOptions, Resizer};
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageFormat, ImageReader};

mod convert;

pub use convert::{
    ConvertOutcome, SkipReason, WEBP_MAX_DIMENSION, convert_to_webp, has_color_profile,
    verify_same_pixels, webp_target_path, webp_tmp_path,
};

/// 갤러리 썸네일의 긴 변 기본 길이(px).
pub const THUMB_MAX_EDGE: u32 = 320;

/// 이 크레이트의 오류.
#[derive(Debug, thiserror::Error)]
pub enum ImagingError {
    /// 파일 읽기/쓰기 실패.
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    /// 디코딩 또는 인코딩 실패. 손상되거나 잘린 파일도 여기로 옵니다.
    #[error("image codec error: {0}")]
    Image(#[from] image::ImageError),
    /// PNG, JPEG, WebP가 아닌 파일.
    #[error("unsupported image format")]
    UnsupportedFormat,
    /// 리사이즈 실패.
    #[error("resize error: {0}")]
    Resize(#[from] fast_image_resize::ResizeError),
    /// 리사이즈용 픽셀 버퍼를 만들 수 없음.
    #[error("pixel buffer error: {0}")]
    Buffer(#[from] fast_image_resize::ImageBufferError),
    /// `max_edge`가 0.
    #[error("max_edge must be greater than zero")]
    InvalidMaxEdge,
    /// PNG 서명은 맞지만 청크 구조가 깨졌거나 IHDR과 디코딩 결과가 맞지 않음.
    #[error("malformed PNG")]
    MalformedPng,
    /// libwebp 인코딩 실패.
    #[error("WebP encoding failed: {0}")]
    Encode(String),
    /// 변환한 `.tmp`를 다시 디코딩한 픽셀이 원본과 다름. `.tmp`는 지웠고 원본은 그대로입니다.
    #[error("WebP verification failed: decoded pixels differ from the original")]
    VerificationFailed,
    /// 대상 `.webp`는 이미 확정되어 존재하지만 그 뒤 정리 단계가 실패함.
    /// 변환 함수는 대상을 지우지 않습니다. 앱이 확인 후 처리합니다.
    #[error("WebP target was created but finishing failed: {source}")]
    Committed {
        /// 이미 존재하는 대상 경로.
        target: PathBuf,
        /// 정리 단계의 오류.
        source: io::Error,
    },
}

pub type Result<T> = std::result::Result<T, ImagingError>;

/// 지원하는 이미지 형식. 확장자가 아니라 파일 내용으로 판별합니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageKind {
    Png,
    Jpeg,
    Webp,
}

impl ImageKind {
    /// DB의 `shots.format` 컬럼에 저장하는 문자열.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }

    fn from_format(format: ImageFormat) -> Option<Self> {
        match format {
            ImageFormat::Png => Some(Self::Png),
            ImageFormat::Jpeg => Some(Self::Jpeg),
            ImageFormat::WebP => Some(Self::Webp),
            _ => None,
        }
    }
}

/// [`probe`]가 돌려주는 이미지 정보.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageInfo {
    pub width: u32,
    pub height: u32,
    pub kind: ImageKind,
    /// 파일 크기(바이트).
    pub bytes: u64,
}

/// 헤더만 읽어 크기와 형식을 알아냅니다. 픽셀 데이터는 디코딩하지 않습니다.
pub fn probe(path: &Path) -> Result<ImageInfo> {
    let file = File::open(path)?;
    let bytes = file.metadata()?.len();
    let reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    let kind = reader
        .format()
        .and_then(ImageKind::from_format)
        .ok_or(ImagingError::UnsupportedFormat)?;
    let (width, height) = reader.into_dimensions()?;
    Ok(ImageInfo {
        width,
        height,
        kind,
        bytes,
    })
}

/// 파일 내용의 BLAKE3 해시. 파일 전체를 메모리에 올리지 않고 스트리밍으로 계산합니다.
pub fn hash_file(path: &Path) -> Result<[u8; 32]> {
    let file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(file)?;
    Ok(*hasher.finalize().as_bytes())
}

/// `src`를 디코딩해 긴 변이 `max_edge`가 되도록 줄인 무손실 WebP 썸네일을 `dst`에 씁니다.
///
/// - 비율을 유지하며, 원본이 더 작으면 확대하지 않고 원래 크기로 다시 인코딩합니다.
/// - `dst`와 같은 폴더의 `<dst>.tmp`에 쓴 뒤 `dst` 위로 이름을 바꿔 원자적으로 교체합니다.
/// - 상위 폴더가 없으면 만듭니다.
///
/// 썸네일의 (너비, 높이)를 돌려줍니다.
pub fn make_thumbnail(src: &Path, dst: &Path, max_edge: u32) -> Result<(u32, u32)> {
    if max_edge == 0 {
        return Err(ImagingError::InvalidMaxEdge);
    }

    let reader = ImageReader::new(BufReader::new(File::open(src)?)).with_guessed_format()?;
    if reader.format().and_then(ImageKind::from_format).is_none() {
        return Err(ImagingError::UnsupportedFormat);
    }
    let rgba = reader.decode()?.into_rgba8();
    let (src_w, src_h) = rgba.dimensions();
    let (dst_w, dst_h) = fit_within(src_w, src_h, max_edge);

    let pixels = if (dst_w, dst_h) == (src_w, src_h) {
        rgba.into_raw()
    } else {
        let src_img = FirImage::from_vec_u8(src_w, src_h, rgba.into_raw(), PixelType::U8x4)?;
        let mut dst_img = FirImage::new(dst_w, dst_h, PixelType::U8x4);
        Resizer::new().resize(&src_img, &mut dst_img, &ResizeOptions::new())?;
        dst_img.into_vec()
    };

    if let Some(parent) = dst.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let tmp = tmp_path(dst);
    let written = write_webp(&tmp, &pixels, dst_w, dst_h).and_then(|()| {
        fs::rename(&tmp, dst)?;
        Ok(())
    });
    if written.is_err() {
        // 실패하면 임시 파일을 남기지 않습니다. 정리 실패는 원래 오류보다 덜 중요합니다.
        let _ = fs::remove_file(&tmp);
    }
    written.map(|()| (dst_w, dst_h))
}

/// 클립보드에 올릴 이미지. [`clipboard_image`]가 만듭니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardImage {
    pub width: u32,
    pub height: u32,
    /// 위에서 아래로, 행 사이 패딩 없는 RGBA8 픽셀(`width * height * 4` 바이트).
    pub rgba: Vec<u8>,
    /// PNG 파일 바이트. 원본이 PNG면 원본 바이트를 그대로 씁니다.
    pub png: Vec<u8>,
}

/// `path` 이미지를 클립보드용으로 읽습니다. 원본 파일은 읽기만 합니다.
///
/// - 형식은 확장자가 아니라 내용으로 판별합니다(PNG, JPEG, WebP).
/// - 원본이 PNG면 `png`에 원본 바이트를 그대로 담고, 아니면 디코딩한 이미지를 PNG로 인코딩합니다.
pub fn clipboard_image(path: &Path) -> Result<ClipboardImage> {
    let bytes = fs::read(path)?;
    let reader = ImageReader::new(Cursor::new(bytes.as_slice())).with_guessed_format()?;
    let kind = reader
        .format()
        .and_then(ImageKind::from_format)
        .ok_or(ImagingError::UnsupportedFormat)?;
    let image = reader.decode()?;

    let png = if kind == ImageKind::Png {
        bytes
    } else {
        let mut out = Cursor::new(Vec::new());
        // 원래 색 형식(JPEG면 RGB)을 유지해 PNG 크기를 줄입니다.
        image.write_to(&mut out, ImageFormat::Png)?;
        out.into_inner()
    };

    let rgba = image.into_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(ClipboardImage {
        width,
        height,
        rgba: rgba.into_raw(),
        png,
    })
}

/// 긴 변이 `max_edge`를 넘지 않도록 비율을 유지한 크기. 확대는 하지 않습니다.
fn fit_within(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    let long = width.max(height);
    if long <= max_edge {
        return (width, height);
    }
    let scale = |v: u32| -> u32 {
        let scaled = (u64::from(v) * u64::from(max_edge) + u64::from(long) / 2) / u64::from(long);
        // scaled <= max_edge 이므로 u32에 들어갑니다.
        u32::try_from(scaled).unwrap_or(max_edge).max(1)
    };
    (scale(width), scale(height))
}

/// `dst`에 `.tmp`를 덧붙인 경로 (예: `a.webp` → `a.webp.tmp`).
pub(crate) fn tmp_path(dst: &Path) -> PathBuf {
    let mut name = dst.as_os_str().to_owned();
    name.push(".tmp");
    PathBuf::from(name)
}

fn write_webp(path: &Path, rgba: &[u8], width: u32, height: u32) -> Result<()> {
    let mut out = BufWriter::new(File::create(path)?);
    WebPEncoder::new_lossless(&mut out).encode(rgba, width, height, ExtendedColorType::Rgba8)?;
    let file = out.into_inner().map_err(io::IntoInnerError::into_error)?;
    file.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_within_keeps_aspect_and_never_upscales() {
        assert_eq!(fit_within(1920, 1080, 320), (320, 180));
        assert_eq!(fit_within(1080, 1920, 320), (180, 320));
        assert_eq!(fit_within(100, 50, 320), (100, 50));
        assert_eq!(fit_within(320, 320, 320), (320, 320));
        assert_eq!(fit_within(10_000, 1, 320), (320, 1));
    }

    #[test]
    fn tmp_path_appends_suffix() {
        assert_eq!(
            tmp_path(Path::new("dir/a.webp")),
            PathBuf::from("dir/a.webp.tmp")
        );
    }

    #[test]
    fn kind_strings_match_db_column() {
        assert_eq!(ImageKind::Png.as_str(), "png");
        assert_eq!(ImageKind::Jpeg.as_str(), "jpg");
        assert_eq!(ImageKind::Webp.as_str(), "webp");
    }
}
