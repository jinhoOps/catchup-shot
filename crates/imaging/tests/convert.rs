//! 원본 PNG → 무손실 WebP 변환 테스트. 모든 파일은 tempdir 안에서 만듭니다.
//!
//! 실패 주입(검증 불일치, 인코더 오류, 확정 후 실패)은 내부 함수를 써야 하므로
//! `src/convert.rs`의 단위 테스트에 있습니다.

use std::fs;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use catchup_imaging::{
    ConvertOutcome, ImagingError, SkipReason, convert_to_webp, hash_file, verify_same_pixels,
    webp_target_path, webp_tmp_path,
};
use image::{ImageFormat, Rgba, RgbaImage};
use tempfile::TempDir;

/// 스크린샷처럼 단색 면과 글자 같은 무늬가 섞인 이미지.
fn screenshot_like(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        if y < 24 {
            Rgba([32, 32, 40, 255])
        } else if (x / 7 + y / 11) % 13 == 0 {
            Rgba([20, 20, 20, 255])
        } else if x < 120 {
            Rgba([240, 240, 245, 255])
        } else {
            Rgba([255, 255, 255, 255])
        }
    })
}

fn save(img: &RgbaImage, path: &Path) {
    img.save_with_format(path, ImageFormat::Png).unwrap();
}

/// `png` 크레이트로 원하는 색 형식·비트 깊이의 PNG를 씁니다.
fn write_png(
    path: &Path,
    (width, height): (u32, u32),
    color: png::ColorType,
    depth: png::BitDepth,
    data: &[u8],
    configure: impl FnOnce(&mut png::Encoder<'_, BufWriter<fs::File>>),
) {
    let file = BufWriter::new(fs::File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(color);
    encoder.set_depth(depth);
    configure(&mut encoder);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(data).unwrap();
    writer.finish().unwrap();
}

fn decode(path: &Path) -> RgbaImage {
    image::ImageReader::open(path)
        .unwrap()
        .with_guessed_format()
        .unwrap()
        .decode()
        .unwrap()
        .into_rgba8()
}

fn tmp_leftovers(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".tmp"))
        .collect()
}

/// 변환에 성공해야 하는 경우의 공통 검사. 대상 경로를 돌려줍니다.
fn assert_converted(src: &Path) -> PathBuf {
    let hash_before = hash_file(src).unwrap();
    let len_before = fs::metadata(src).unwrap().len();
    let expected = decode(src);

    let outcome = convert_to_webp(src).unwrap();
    let ConvertOutcome::Converted {
        target,
        before_bytes,
        after_bytes,
    } = outcome
    else {
        panic!("expected Converted, got {outcome:?}");
    };

    assert_eq!(target, webp_target_path(src));
    assert_eq!(before_bytes, len_before);
    assert_eq!(after_bytes, fs::metadata(&target).unwrap().len());
    assert!(
        after_bytes < before_bytes,
        "{after_bytes} >= {before_bytes}"
    );
    assert_eq!(hash_file(src).unwrap(), hash_before, "원본이 바뀜");

    let reader = image::ImageReader::open(&target)
        .unwrap()
        .with_guessed_format()
        .unwrap();
    assert_eq!(reader.format(), Some(ImageFormat::WebP));
    let actual = reader.decode().unwrap().into_rgba8();
    assert_eq!(actual.dimensions(), expected.dimensions());
    assert!(actual.as_raw() == expected.as_raw(), "픽셀이 다름");
    assert!(verify_same_pixels(src, &target).unwrap());

    let leftovers: Vec<_> = tmp_leftovers(src.parent().unwrap())
        .into_iter()
        .filter(|p| p != src)
        .collect();
    assert!(leftovers.is_empty(), ".tmp가 남음: {leftovers:?}");
    target
}

fn assert_skipped(src: &Path, reason: SkipReason) {
    let before = fs::read(src).unwrap();
    let target = webp_target_path(src);
    let target_before = fs::read(&target).ok();
    assert_eq!(
        convert_to_webp(src).unwrap(),
        ConvertOutcome::Skipped(reason)
    );
    assert_eq!(fs::read(src).unwrap(), before, "원본이 바뀜");
    assert_eq!(
        fs::read(&target).ok(),
        target_before,
        "대상이 생기거나 바뀜"
    );
    assert!(
        tmp_leftovers(src.parent().unwrap()).is_empty(),
        ".tmp가 남음"
    );
}

#[test]
fn converts_png_and_keeps_original() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("스크린샷 2026-12-07 101010.png");
    save(&screenshot_like(800, 600), &src);
    // 원본 수정 시각을 과거로 돌려 두고 복사되는지 확인합니다.
    let past = SystemTime::now() - Duration::from_secs(3 * 24 * 3600);
    fs::File::options()
        .write(true)
        .open(&src)
        .unwrap()
        .set_modified(past)
        .unwrap();
    let src_meta = fs::metadata(&src).unwrap();

    let target = assert_converted(&src);
    assert_eq!(target, dir.path().join("스크린샷 2026-12-07 101010.webp"));

    let target_meta = fs::metadata(&target).unwrap();
    assert_eq!(
        target_meta.modified().unwrap(),
        src_meta.modified().unwrap()
    );
    #[cfg(windows)]
    assert_eq!(target_meta.created().unwrap(), src_meta.created().unwrap());
    // 원본은 그대로 남아 있습니다(휴지통으로 보내는 것은 앱의 일).
    assert!(src.exists());
    assert_eq!(fs::metadata(&src).unwrap().modified().unwrap(), past);
}

#[test]
fn format_is_detected_by_content_not_extension() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("misnamed.jpg");
    save(&screenshot_like(300, 200), &src);
    let target = assert_converted(&src);
    assert_eq!(target, dir.path().join("misnamed.webp"));
}

#[test]
fn jpeg_webp_and_non_images_are_not_png() {
    let dir = TempDir::new().unwrap();
    let img = image::DynamicImage::ImageRgba8(screenshot_like(64, 64));

    let jpeg = dir.path().join("photo.png");
    img.to_rgb8()
        .save_with_format(&jpeg, ImageFormat::Jpeg)
        .unwrap();
    assert_skipped(&jpeg, SkipReason::NotPng);

    let webp = dir.path().join("already.png");
    img.save_with_format(&webp, ImageFormat::WebP).unwrap();
    assert_skipped(&webp, SkipReason::NotPng);

    let text = dir.path().join("notes.png");
    fs::write(&text, "hello").unwrap();
    assert_skipped(&text, SkipReason::NotPng);
}

#[test]
fn existing_target_is_never_overwritten() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("a.png");
    save(&screenshot_like(300, 200), &src);
    let target = dir.path().join("a.webp");
    fs::write(&target, b"user file").unwrap();
    assert_skipped(&src, SkipReason::TargetExists);
    assert_eq!(fs::read(&target).unwrap(), b"user file");
}

#[test]
fn png_named_webp_is_its_own_target() {
    // 대상 경로가 원본 자신이 되는 경우: 원본을 덮어쓰면 안 됩니다.
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("odd.webp");
    save(&screenshot_like(300, 200), &src);
    assert_skipped(&src, SkipReason::TargetExists);
}

#[test]
fn source_named_like_a_tmp_file_is_never_deleted() {
    // 이전 크래시의 `.tmp`를 지우는 단계가 원본을 지우지 않는지 확인합니다.
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("x.webp.tmp");
    save(&screenshot_like(300, 200), &src);
    assert_ne!(webp_tmp_path(&src), src);
    let target = assert_converted(&src);
    assert_eq!(target, dir.path().join("x.webp.webp"));
    assert!(src.exists());
}

#[test]
fn noise_is_not_smaller() {
    // 작은 무작위 이미지는 libwebp 결과(396 B)가 PNG(332 B)보다 큽니다.
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("noise.png");
    let mut state = 0x2545_f491_u32;
    let img = RgbaImage::from_fn(8, 8, |_, _| {
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 24) as u8
        };
        Rgba([next(), next(), next(), next()])
    });
    save(&img, &src);
    assert_skipped(&src, SkipReason::NotSmaller);
}

#[test]
fn icc_profile_is_skipped() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("icc.png");
    let img = screenshot_like(300, 200);
    let file = BufWriter::new(fs::File::create(&src).unwrap());
    let mut info = png::Info::with_size(300, 200);
    info.color_type = png::ColorType::Rgba;
    info.bit_depth = png::BitDepth::Eight;
    info.icc_profile = Some(vec![0u8; 128].into());
    let mut writer = png::Encoder::with_info(file, info)
        .unwrap()
        .write_header()
        .unwrap();
    writer.write_image_data(img.as_raw()).unwrap();
    writer.finish().unwrap();
    assert_skipped(&src, SkipReason::ColorProfile);
}

#[test]
fn non_srgb_gamma_is_skipped_but_srgb_converts() {
    let dir = TempDir::new().unwrap();
    let img = screenshot_like(300, 200);
    let rgba = png::ColorType::Rgba;
    let eight = png::BitDepth::Eight;

    let gamma = dir.path().join("gamma.png");
    write_png(&gamma, (300, 200), rgba, eight, img.as_raw(), |e| {
        e.set_source_gamma(png::ScaledFloat::new(1.0));
    });
    assert_skipped(&gamma, SkipReason::ColorProfile);

    // sRGB 청크(+ 대체 gAMA/cHRM)는 WebP 기본 색 공간과 같습니다.
    let srgb = dir.path().join("srgb.png");
    write_png(&srgb, (300, 200), rgba, eight, img.as_raw(), |e| {
        e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    });
    assert_converted(&srgb);
}

#[test]
fn hidden_rgb_under_transparency_is_preserved() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("alpha.png");
    let mut img = screenshot_like(300, 200);
    for (x, y, px) in img.enumerate_pixels_mut() {
        if x < 60 {
            // 완전히 투명하지만 RGB 값이 제각각인 픽셀.
            *px = Rgba([(x * 3) as u8, (y % 256) as u8, 99, 0]);
        } else if x < 80 {
            *px = Rgba([10, 200, 30, 128]);
        }
    }
    save(&img, &src);
    let target = assert_converted(&src);
    assert!(decode(&target).as_raw() == img.as_raw());
}

#[test]
fn sixteen_bit_png_is_skipped() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("deep.png");
    let img = image::ImageBuffer::<Rgba<u16>, _>::from_fn(200, 100, |x, _| {
        Rgba([x as u16 * 300, 1, 65_535, 65_535])
    });
    img.save_with_format(&src, ImageFormat::Png).unwrap();
    assert_skipped(&src, SkipReason::HighBitDepth);
}

#[test]
fn palette_png_with_transparency_converts_exactly() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("palette.png");
    let palette = [255, 255, 255, 20, 20, 20, 240, 240, 245, 200, 0, 0];
    let trns = [255, 255, 255, 0];
    let (w, h) = (300u32, 200u32);
    let indices: Vec<u8> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            if y < 10 {
                3
            } else if (x / 7 + y / 11) % 13 == 0 {
                1
            } else if x < 120 {
                2
            } else {
                0
            }
        })
        .collect();
    write_png(
        &src,
        (w, h),
        png::ColorType::Indexed,
        png::BitDepth::Eight,
        &indices,
        |e| {
            e.set_palette(palette.to_vec());
            e.set_trns(trns.to_vec());
        },
    );
    let target = assert_converted(&src);

    // 디코더 해석과 별개로 팔레트에서 직접 계산한 값과도 같아야 합니다.
    let decoded = decode(&target);
    for (i, px) in decoded.pixels().enumerate() {
        let idx = usize::from(indices[i]);
        let want = [
            palette[idx * 3],
            palette[idx * 3 + 1],
            palette[idx * 3 + 2],
            trns[idx],
        ];
        assert_eq!(px.0, want, "pixel {i}");
    }
}

#[test]
fn grayscale_pngs_convert_exactly() {
    let dir = TempDir::new().unwrap();
    let (w, h) = (320u32, 200u32);
    let gray: Vec<u8> = (0..w * h)
        .map(|i| {
            if (i % w / 9 + i / w / 13) % 5 == 0 {
                30
            } else {
                250
            }
        })
        .collect();

    let l8 = dir.path().join("gray8.png");
    write_png(
        &l8,
        (w, h),
        png::ColorType::Grayscale,
        png::BitDepth::Eight,
        &gray,
        |_| {},
    );
    let decoded = decode(&assert_converted(&l8));
    for (px, g) in decoded.pixels().zip(&gray) {
        assert_eq!(px.0, [*g, *g, *g, 255]);
    }

    let la: Vec<u8> = gray
        .iter()
        .flat_map(|&g| [g, if g == 30 { 255 } else { 0 }])
        .collect();
    let la8 = dir.path().join("gray_alpha.png");
    write_png(
        &la8,
        (w, h),
        png::ColorType::GrayscaleAlpha,
        png::BitDepth::Eight,
        &la,
        |_| {},
    );
    assert_converted(&la8);

    // 1비트 그레이(행마다 바이트 경계로 패딩).
    let row_bytes = w.div_ceil(8) as usize;
    let bits: Vec<u8> = (0..h as usize)
        .flat_map(|y| (0..row_bytes).map(move |b| if (y / 5 + b) % 3 == 0 { 0xF0 } else { 0x00 }))
        .collect();
    let l1 = dir.path().join("gray1.png");
    write_png(
        &l1,
        (w, h),
        png::ColorType::Grayscale,
        png::BitDepth::One,
        &bits,
        |_| {},
    );
    assert_converted(&l1);
}

#[test]
fn rgb_without_alpha_converts_exactly() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("rgb.png");
    image::DynamicImage::ImageRgba8(screenshot_like(400, 300))
        .to_rgb8()
        .save_with_format(&src, ImageFormat::Png)
        .unwrap();
    assert_converted(&src);
}

#[test]
fn truncated_and_corrupt_pngs_are_errors_and_untouched() {
    let dir = TempDir::new().unwrap();
    let good = dir.path().join("good.png");
    save(&screenshot_like(300, 200), &good);
    let bytes = fs::read(&good).unwrap();

    let truncated = dir.path().join("truncated.png");
    fs::write(&truncated, &bytes[..bytes.len() / 2]).unwrap();
    // 마지막 IDAT 안의 바이트 하나를 바꿔 CRC가 맞지 않게 합니다.
    let corrupt = dir.path().join("corrupt.png");
    let mut flipped = bytes.clone();
    let at = flipped.len() - 20;
    flipped[at] ^= 0xFF;
    fs::write(&corrupt, &flipped).unwrap();

    for src in [&truncated, &corrupt] {
        let before = fs::read(src).unwrap();
        let result = convert_to_webp(src);
        assert!(
            matches!(
                result,
                Err(ImagingError::MalformedPng | ImagingError::Image(_))
            ),
            "{result:?}"
        );
        assert_eq!(fs::read(src).unwrap(), before);
        assert!(!webp_target_path(src).exists());
    }
    assert!(tmp_leftovers(dir.path()).is_empty());
}

#[test]
fn missing_source_is_io_error() {
    let dir = TempDir::new().unwrap();
    let result = convert_to_webp(&dir.path().join("gone.png"));
    assert!(matches!(result, Err(ImagingError::Io(_))), "{result:?}");
}

#[test]
fn stale_tmp_from_a_crash_is_replaced() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("b.png");
    save(&screenshot_like(300, 200), &src);
    fs::write(webp_tmp_path(&src), b"half-written junk").unwrap();
    assert_converted(&src);
}

#[test]
fn unwritable_tmp_path_fails_without_side_effects() {
    // `.tmp` 자리에 폴더가 있으면 임시 파일을 만들 수 없습니다(모든 OS에서 재현 가능).
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("c.png");
    save(&screenshot_like(300, 200), &src);
    let before = fs::read(&src).unwrap();
    let tmp = webp_tmp_path(&src);
    fs::create_dir(&tmp).unwrap();

    let result = convert_to_webp(&src);
    assert!(matches!(result, Err(ImagingError::Io(_))), "{result:?}");
    assert_eq!(fs::read(&src).unwrap(), before);
    assert!(!webp_target_path(&src).exists());
    assert!(tmp.is_dir(), "남의 폴더를 지우면 안 됨");
}

#[cfg(unix)]
#[test]
fn read_only_folder_fails_without_side_effects() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let src = dir.path().join("d.png");
    save(&screenshot_like(300, 200), &src);
    let before = fs::read(&src).unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
    // root는 권한을 무시하므로 이 경우 검사할 수 없습니다.
    let probe = dir.path().join("probe");
    if fs::write(&probe, b"x").is_ok() {
        let _ = fs::remove_file(&probe);
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }

    let result = convert_to_webp(&src);
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(result, Err(ImagingError::Io(_))), "{result:?}");
    assert_eq!(fs::read(&src).unwrap(), before);
    assert!(!webp_target_path(&src).exists());
    assert!(tmp_leftovers(dir.path()).is_empty());
}

#[test]
fn too_wide_for_webp_is_skipped() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("panorama.png");
    save(&RgbaImage::new(16_384, 1), &src);
    assert_skipped(&src, SkipReason::TooLarge);
}

#[test]
fn verify_same_pixels_detects_differences() {
    let dir = TempDir::new().unwrap();
    let img = screenshot_like(200, 100);
    let a = dir.path().join("a.png");
    save(&img, &a);

    let same_rgb = dir.path().join("same.png");
    image::DynamicImage::ImageRgba8(img.clone())
        .to_rgb8()
        .save_with_format(&same_rgb, ImageFormat::Png)
        .unwrap();
    assert!(verify_same_pixels(&a, &same_rgb).unwrap());

    let mut changed = img.clone();
    changed.get_pixel_mut(199, 99).0[3] = 254;
    let b = dir.path().join("b.png");
    save(&changed, &b);
    assert!(!verify_same_pixels(&a, &b).unwrap());

    let smaller = dir.path().join("smaller.png");
    save(&screenshot_like(200, 99), &smaller);
    assert!(!verify_same_pixels(&a, &smaller).unwrap());

    let lossy = dir.path().join("lossy.jpg");
    image::DynamicImage::ImageRgba8(img)
        .to_rgb8()
        .save_with_format(&lossy, ImageFormat::Jpeg)
        .unwrap();
    assert!(!verify_same_pixels(&a, &lossy).unwrap());

    let text = dir.path().join("text.png");
    fs::write(&text, "hi").unwrap();
    assert!(matches!(
        verify_same_pixels(&a, &text),
        Err(ImagingError::UnsupportedFormat)
    ));
}

#[test]
fn verify_same_pixels_rejects_sixteen_bit() {
    let dir = TempDir::new().unwrap();
    let deep = dir.path().join("deep.png");
    image::ImageBuffer::<Rgba<u16>, _>::from_pixel(4, 4, Rgba([257, 514, 771, 65_535]))
        .save_with_format(&deep, ImageFormat::Png)
        .unwrap();
    let shallow = dir.path().join("shallow.png");
    save(&RgbaImage::from_pixel(4, 4, Rgba([1, 2, 3, 255])), &shallow);
    assert!(!verify_same_pixels(&deep, &shallow).unwrap());
}

/// 실제 스크린샷 측정. `CATCHUP_SAMPLE_DIR`의 PNG를 tempdir로 **복사한 뒤** 변환합니다.
/// 원본 폴더에는 아무것도 쓰지 않습니다. 파일 이름과 내용은 출력하지 않습니다.
///
/// `CATCHUP_SAMPLE_DIR=... cargo test --release -p catchup-imaging --test convert -- --ignored --nocapture`
#[test]
#[ignore = "실제 스크린샷 폴더가 필요한 측정"]
fn measure_real_screenshots() {
    let Some(sample_dir) = std::env::var_os("CATCHUP_SAMPLE_DIR") else {
        eprintln!("CATCHUP_SAMPLE_DIR not set");
        return;
    };
    let limit: usize = std::env::var("CATCHUP_SAMPLE_LIMIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(12);
    let work = TempDir::new().unwrap();
    let mut sources: Vec<PathBuf> = fs::read_dir(sample_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")))
        .collect();
    sources.sort();
    sources.truncate(limit);

    let (mut total_before, mut total_after) = (0u64, 0u64);
    for (i, original) in sources.iter().enumerate() {
        let copy = work.path().join(format!("{i:03}.png"));
        fs::copy(original, &copy).unwrap();
        let (w, h) = image::image_dimensions(&copy).unwrap();
        let started = std::time::Instant::now();
        let outcome = convert_to_webp(&copy);
        let ms = started.elapsed().as_millis();
        match outcome {
            Ok(ConvertOutcome::Converted {
                before_bytes,
                after_bytes,
                ..
            }) => {
                total_before += before_bytes;
                total_after += after_bytes;
                println!(
                    "#{i:02} {w}x{h} {before_bytes} -> {after_bytes} bytes ({:.1}%) {ms} ms",
                    100.0 * after_bytes as f64 / before_bytes as f64
                );
            }
            other => println!("#{i:02} {w}x{h} {other:?} {ms} ms"),
        }
    }
    if total_before > 0 {
        println!(
            "total {total_before} -> {total_after} bytes, saved {:.1}%",
            100.0 - 100.0 * total_after as f64 / total_before as f64
        );
    }
}
