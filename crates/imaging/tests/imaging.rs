//! 테스트용 이미지는 tempdir 안에서 `image` 크레이트로 만듭니다(바이너리 픽스처 커밋 금지).

use std::fs;
use std::path::{Path, PathBuf};

use catchup_imaging::{
    ImageKind, ImagingError, THUMB_MAX_EDGE, clipboard_image, hash_file, make_thumbnail, probe,
};
use image::{GrayImage, ImageFormat, ImageReader, Luma, Rgb, RgbImage, Rgba, RgbaImage};
use tempfile::TempDir;

fn rgba(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        Rgba([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8, 200])
    })
}

fn rgb(width: u32, height: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, y| {
        Rgb([(x % 256) as u8, (y % 256) as u8, ((x * y) % 256) as u8])
    })
}

fn save_png(dir: &TempDir, name: &str, width: u32, height: u32) -> PathBuf {
    let path = dir.path().join(name);
    rgba(width, height)
        .save_with_format(&path, ImageFormat::Png)
        .unwrap();
    path
}

/// 썸네일이 WebP로 디코딩되고 크기가 맞으며 `.tmp`가 남지 않았는지 확인합니다.
fn assert_webp_thumb(dst: &Path, expected: (u32, u32)) {
    let reader = ImageReader::open(dst)
        .unwrap()
        .with_guessed_format()
        .unwrap();
    assert_eq!(reader.format(), Some(ImageFormat::WebP));
    let img = reader.decode().unwrap();
    assert_eq!((img.width(), img.height()), expected);

    let mut tmp = dst.as_os_str().to_owned();
    tmp.push(".tmp");
    assert!(!Path::new(&tmp).exists(), "임시 파일이 남아 있음");
    let leftovers: Vec<_> = fs::read_dir(dst.parent().unwrap())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "임시 파일이 남아 있음: {leftovers:?}");
}

fn thumb(src: &Path, dir: &TempDir) -> (PathBuf, (u32, u32)) {
    let dst = dir.path().join("thumbs").join("t.webp");
    let size = make_thumbnail(src, &dst, THUMB_MAX_EDGE).unwrap();
    (dst, size)
}

#[test]
fn landscape_is_downscaled_to_long_edge() {
    let dir = TempDir::new().unwrap();
    let src = save_png(&dir, "wide.png", 1920, 1080);
    let (dst, size) = thumb(&src, &dir);
    assert_eq!(size, (320, 180));
    assert_webp_thumb(&dst, size);
}

#[test]
fn portrait_is_downscaled_to_long_edge() {
    let dir = TempDir::new().unwrap();
    let src = save_png(&dir, "tall.png", 1080, 1920);
    let (dst, size) = thumb(&src, &dir);
    assert_eq!(size, (180, 320));
    assert_webp_thumb(&dst, size);
}

#[test]
fn small_image_is_not_upscaled() {
    let dir = TempDir::new().unwrap();
    let src = save_png(&dir, "small.png", 100, 50);
    let (dst, size) = thumb(&src, &dir);
    assert_eq!(size, (100, 50));
    assert_webp_thumb(&dst, size);

    // 무손실이므로 픽셀이 그대로여야 합니다.
    let decoded = image::open(&dst).unwrap().into_rgba8();
    assert_eq!(decoded, rgba(100, 50));
}

#[test]
fn existing_thumbnail_is_replaced() {
    let dir = TempDir::new().unwrap();
    let dst = dir.path().join("t.webp");
    fs::write(&dst, b"old").unwrap();
    let src = save_png(&dir, "a.png", 640, 480);
    assert_eq!(make_thumbnail(&src, &dst, 320).unwrap(), (320, 240));
    assert_webp_thumb(&dst, (320, 240));
}

#[test]
fn grayscale_input_works() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("gray.png");
    GrayImage::from_fn(800, 400, |x, _| Luma([(x % 256) as u8]))
        .save(&src)
        .unwrap();
    let (dst, size) = thumb(&src, &dir);
    assert_eq!(size, (320, 160));
    assert_webp_thumb(&dst, size);
}

#[test]
fn rgb_without_alpha_works() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("rgb.png");
    rgb(640, 640).save(&src).unwrap();
    let (dst, size) = thumb(&src, &dir);
    assert_eq!(size, (320, 320));
    assert_webp_thumb(&dst, size);
}

#[test]
fn jpeg_input_works() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("photo.jpg");
    rgb(1280, 720).save(&src).unwrap();
    let (dst, size) = thumb(&src, &dir);
    assert_eq!(size, (320, 180));
    assert_webp_thumb(&dst, size);
}

#[test]
fn zero_max_edge_is_rejected() {
    let dir = TempDir::new().unwrap();
    let src = save_png(&dir, "a.png", 10, 10);
    let err = make_thumbnail(&src, &dir.path().join("t.webp"), 0).unwrap_err();
    assert!(matches!(err, ImagingError::InvalidMaxEdge));
}

#[test]
fn probe_png() {
    let dir = TempDir::new().unwrap();
    let src = save_png(&dir, "a.png", 1920, 1080);
    let info = probe(&src).unwrap();
    assert_eq!((info.width, info.height), (1920, 1080));
    assert_eq!(info.kind, ImageKind::Png);
    assert_eq!(info.bytes, fs::metadata(&src).unwrap().len());
}

#[test]
fn probe_jpeg() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("a.jpeg");
    rgb(300, 200).save(&src).unwrap();
    let info = probe(&src).unwrap();
    assert_eq!((info.width, info.height), (300, 200));
    assert_eq!(info.kind, ImageKind::Jpeg);
    assert_eq!(info.kind.as_str(), "jpg");
    assert_eq!(info.bytes, fs::metadata(&src).unwrap().len());
}

#[test]
fn probe_webp() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("a.webp");
    rgba(64, 48).save(&src).unwrap();
    let info = probe(&src).unwrap();
    assert_eq!((info.width, info.height), (64, 48));
    assert_eq!(info.kind, ImageKind::Webp);
    assert_eq!(info.bytes, fs::metadata(&src).unwrap().len());
}

#[test]
fn probe_uses_content_not_extension() {
    let dir = TempDir::new().unwrap();
    let src = save_png(&dir, "lying.jpg", 120, 80);
    let info = probe(&src).unwrap();
    assert_eq!(info.kind, ImageKind::Png);
    assert_eq!((info.width, info.height), (120, 80));

    // 썸네일도 내용 기준으로 디코딩합니다.
    let (dst, size) = thumb(&src, &dir);
    assert_eq!(size, (120, 80));
    assert_webp_thumb(&dst, size);
}

#[test]
fn probe_rejects_non_image() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("notes.png");
    fs::write(&src, b"definitely not an image").unwrap();
    assert!(matches!(
        probe(&src).unwrap_err(),
        ImagingError::UnsupportedFormat
    ));
    assert!(make_thumbnail(&src, &dir.path().join("t.webp"), 320).is_err());
}

#[test]
fn hash_is_stable_and_content_sensitive() {
    let dir = TempDir::new().unwrap();
    let a = dir.path().join("a.bin");
    let b = dir.path().join("b.bin");
    let c = dir.path().join("c.bin");
    // 내부 버퍼보다 큰 내용으로 스트리밍 경로를 탑니다.
    let data: Vec<u8> = (0..1_000_000u32).map(|i| (i % 251) as u8).collect();
    fs::write(&a, &data).unwrap();
    fs::write(&b, &data).unwrap();
    let mut changed = data.clone();
    changed[999_999] ^= 1;
    fs::write(&c, &changed).unwrap();

    let ha = hash_file(&a).unwrap();
    assert_eq!(ha, hash_file(&a).unwrap());
    assert_eq!(ha, hash_file(&b).unwrap());
    assert_ne!(ha, hash_file(&c).unwrap());
    assert_eq!(ha, *blake3::hash(&data).as_bytes());
}

#[test]
fn hash_missing_file_is_io_error() {
    let dir = TempDir::new().unwrap();
    let err = hash_file(&dir.path().join("missing")).unwrap_err();
    assert!(matches!(err, ImagingError::Io(_)));
}

#[test]
fn truncated_png_is_an_error_not_a_panic() {
    let dir = TempDir::new().unwrap();
    let full = save_png(&dir, "full.png", 640, 480);
    let bytes = fs::read(&full).unwrap();

    // 헤더 중간에서 잘린 파일: probe도 실패해야 합니다.
    let header_cut = dir.path().join("header_cut.png");
    fs::write(&header_cut, &bytes[..20]).unwrap();
    assert!(probe(&header_cut).is_err());
    assert!(make_thumbnail(&header_cut, &dir.path().join("h.webp"), 320).is_err());

    // 픽셀 데이터 중간에서 잘린 파일: 헤더는 멀쩡하므로 디코딩에서 실패해야 합니다.
    let data_cut = dir.path().join("data_cut.png");
    fs::write(&data_cut, &bytes[..bytes.len() / 2]).unwrap();
    let dst = dir.path().join("out").join("d.webp");
    assert!(make_thumbnail(&data_cut, &dst, 320).is_err());
    assert!(!dst.exists());

    let mut tmp = dst.as_os_str().to_owned();
    tmp.push(".tmp");
    assert!(!Path::new(&tmp).exists());
}

fn decode_png(bytes: &[u8]) -> image::DynamicImage {
    let reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .unwrap();
    assert_eq!(reader.format(), Some(ImageFormat::Png));
    reader.decode().unwrap()
}

#[test]
fn clipboard_image_reuses_png_bytes() {
    let dir = TempDir::new().unwrap();
    let src = save_png(&dir, "shot.png", 33, 17);
    let original = fs::read(&src).unwrap();

    let img = clipboard_image(&src).unwrap();
    assert_eq!((img.width, img.height), (33, 17));
    assert_eq!(img.png, original, "PNG 원본 바이트를 그대로 써야 함");
    assert_eq!(
        img.rgba,
        rgba(33, 17).into_raw(),
        "알파 포함 픽셀이 같아야 함"
    );
    // 원본은 읽기만 합니다.
    assert_eq!(fs::read(&src).unwrap(), original);
}

#[test]
fn clipboard_image_encodes_png_from_jpeg() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("photo.jpg");
    rgb(40, 30).save(&src).unwrap();

    let img = clipboard_image(&src).unwrap();
    assert_eq!((img.width, img.height), (40, 30));
    assert_eq!(img.rgba.len(), 40 * 30 * 4);
    assert!(img.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    // PNG는 무손실이므로 디코딩한 JPEG 픽셀과 정확히 같아야 합니다.
    let decoded = decode_png(&img.png).into_rgba8();
    assert_eq!(decoded.dimensions(), (40, 30));
    assert_eq!(decoded.into_raw(), img.rgba);
}

#[test]
fn clipboard_image_encodes_png_from_webp_with_alpha() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("a.webp");
    rgba(20, 10).save(&src).unwrap();

    let img = clipboard_image(&src).unwrap();
    assert_eq!((img.width, img.height), (20, 10));
    // 무손실 WebP라서 원래 픽셀이 그대로 나옵니다.
    assert_eq!(img.rgba, rgba(20, 10).into_raw());
    assert_eq!(decode_png(&img.png).into_rgba8().into_raw(), img.rgba);
}

#[test]
fn clipboard_image_uses_content_not_extension() {
    let dir = TempDir::new().unwrap();
    let src = save_png(&dir, "lying.jpg", 8, 8);
    let img = clipboard_image(&src).unwrap();
    assert_eq!(img.png, fs::read(&src).unwrap());
}

#[test]
fn clipboard_image_rejects_non_image_and_missing_file() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("notes.png");
    fs::write(&src, b"definitely not an image").unwrap();
    assert!(matches!(
        clipboard_image(&src).unwrap_err(),
        ImagingError::UnsupportedFormat
    ));
    assert!(matches!(
        clipboard_image(&dir.path().join("missing.png")).unwrap_err(),
        ImagingError::Io(_)
    ));
}
