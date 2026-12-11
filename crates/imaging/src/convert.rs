//! 원본 PNG 스크린샷의 무손실 WebP 변환 (M5, 옵트인).
//!
//! 이 모듈은 원본 파일을 **읽기만** 합니다. 원본을 휴지통으로 보내는 일과 DB 갱신은 앱이
//! 자기 기록을 마친 뒤에 합니다. 절차는 CLAUDE.md §4-1을 그대로 따릅니다.
//!
//! 디코딩 → `<target>.tmp`에 인코딩 → `.tmp`를 다시 디코딩해 RGBA 바이트 비교 → fsync →
//! 덮어쓰지 않는 원자적 이름 변경 → (가능한 플랫폼에서) 폴더 fsync.

use std::fs::{self, File, FileTimes, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use image::{DynamicImage, ImageFormat, RgbaImage};

use crate::{ImagingError, Result, tmp_path};

/// libwebp가 인코딩할 수 있는 한 변의 최대 길이(px). `WEBP_MAX_DIMENSION`.
pub const WEBP_MAX_DIMENSION: u32 = 16_383;

/// [`convert_to_webp`]의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConvertOutcome {
    /// 변환 완료. `target`이 디스크에 확정됐고 원본은 손대지 않았습니다.
    Converted {
        /// 새로 만든 `.webp` 파일 경로(원본과 같은 폴더, 같은 이름, 확장자만 `.webp`).
        target: PathBuf,
        /// 원본 파일 크기(바이트).
        before_bytes: u64,
        /// 새 WebP 파일 크기(바이트). 항상 `before_bytes`보다 작습니다.
        after_bytes: u64,
    },
    /// 변환하지 않았습니다. 디스크에 남은 변경은 없습니다(원본·대상·`.tmp` 모두 그대로이거나 없음).
    Skipped(SkipReason),
}

/// 변환을 건너뛴 이유. 어느 경우든 오류가 아니라 정상적인 판단입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkipReason {
    /// 내용이 PNG가 아님(JPEG, WebP, 이미지가 아닌 파일). 확장자는 보지 않습니다.
    NotPng,
    /// 애니메이션 PNG(`acTL`). WebP 정지 이미지로 바꾸면 프레임을 잃습니다.
    Animated,
    /// WebP로 옮기면 잃는 색 정보가 있음: `iCCP`, HDR 청크(`cICP`, `mDCV`, `cLLI`),
    /// 또는 `sRGB` 없이 sRGB가 아닌 `gAMA`/`cHRM`.
    ColorProfile,
    /// 16비트 채널 PNG. WebP는 8비트라 정밀도를 잃으므로 변환하지 않습니다.
    HighBitDepth,
    /// 한 변이 [`WEBP_MAX_DIMENSION`]을 넘음.
    TooLarge,
    /// 대상 `.webp` 경로에 이미 무언가 있음. 절대 덮어쓰지 않습니다.
    TargetExists,
    /// 인코딩 결과가 원본보다 작지 않음.
    NotSmaller,
    /// 변환하는 동안 원본 내용이 바뀜. 나중에 다시 시도하면 됩니다.
    SourceChanged,
}

/// `src`의 변환 대상 경로: 같은 폴더, 같은 이름, 확장자 `.webp` (예: `a.png` → `a.webp`).
pub fn webp_target_path(src: &Path) -> PathBuf {
    src.with_extension("webp")
}

/// 변환 중에 쓰는 임시 파일 경로: `<대상>.tmp` (예: `a.png` → `a.webp.tmp`).
///
/// 대상은 항상 `.webp`로 끝나므로 이 경로는 `.webp.tmp`로 끝나며, 같은 `src`와는 절대 같지
/// 않습니다(`src`가 `x.tmp`여도 `x.webp.tmp`). 앱은 크래시 복구 때 **변환하려던 원본의**
/// 이 경로만 지우면 됩니다.
pub fn webp_tmp_path(src: &Path) -> PathBuf {
    tmp_path(&webp_target_path(src))
}

/// PNG 원본을 같은 폴더의 무손실 WebP(`<이름>.webp`)로 변환합니다. 원본은 읽기만 합니다.
///
/// # 절차
/// 1. 원본을 메모리로 읽고 내용으로 형식을 판별합니다. PNG가 아니면 [`SkipReason::NotPng`].
/// 2. 청크를 훑어 애니메이션, 색 프로파일, 16비트, 크기 제한을 확인합니다.
/// 3. 대상 `.webp`가 이미 있으면 [`SkipReason::TargetExists`].
/// 4. RGBA8로 디코딩 → libwebp 무손실(`exact`, 프리셋 6)로 인코딩. 원본보다 작지 않으면
///    [`SkipReason::NotSmaller`] (`.tmp`를 만들기 전에 판단합니다).
/// 5. `<대상>.tmp`에 씁니다. 이전 크래시로 남은 `.tmp`는 지우고 새로 만듭니다(`.tmp`만 건드림).
/// 6. `.tmp`를 디스크에서 다시 읽어 `image` 디코더와 libwebp 디코더 **둘 다로** 디코딩하고,
///    너비·높이와 RGBA 바이트가 원본 디코딩과 모두 같은지 확인합니다.
/// 7. 원본의 수정 시각(Windows는 만든 시각도)을 `.tmp`에 복사하고 fsync합니다.
/// 8. 원본을 다시 읽어 1단계와 바이트가 같은지 확인합니다. 다르면 [`SkipReason::SourceChanged`].
/// 9. 대상이 없을 때만 `.tmp` → 대상으로 확정합니다(하드 링크 후 `.tmp` 삭제. 하드 링크를
///    지원하지 않는 파일 시스템에서는 존재 확인 직후 `rename`).
/// 10. Unix에서는 폴더를 fsync합니다. Windows(NTFS)는 이름 변경이 저널에 기록되므로 생략합니다.
///
/// # 실패 계약
/// - 원본 파일은 **어떤 경우에도** 쓰거나 지우거나 이름을 바꾸지 않습니다.
/// - `Ok(Skipped(_))`: 대상 `.webp`를 만들지 않았고 `.tmp`도 남기지 않았습니다.
///   [`SkipReason::TargetExists`]의 경우 이미 있던 파일은 그대로입니다.
/// - [`ImagingError::Committed`]를 뺀 모든 `Err`: 확정(9단계) 전에 실패했습니다. 대상 `.webp`는
///   만들어지지 않았고 `.tmp`는 지웠습니다. 단, `.tmp` 삭제마저 실패하면 `.tmp`가 남을 수
///   있으며, 이는 [`webp_tmp_path`]로 찾아 지워도 됩니다. 검증 불일치는
///   [`ImagingError::VerificationFailed`]입니다.
/// - `Err(ImagingError::Committed { target, .. })`: 대상 `.webp`는 **이미 확정되어 존재**하고
///   픽셀 검증도 통과했지만, 그 뒤 정리(`.tmp` 이름 삭제 또는 폴더 fsync)가 실패했습니다.
///   이 함수는 대상을 지우지 않습니다. 앱이 [`verify_same_pixels`]로 다시 확인한 뒤 계속할지,
///   대상을 지울지 결정합니다.
/// - `Ok(Converted { .. })`: 대상이 확정되어 있고 `.tmp`는 없습니다.
///
/// 확정 이후부터 앱이 원본을 휴지통으로 보내기 전까지 원본이 바뀔 수 있으므로, 앱은 원본을
/// 치우기 직전에 [`verify_same_pixels`]로 다시 확인하는 것이 안전합니다.
pub fn convert_to_webp(src: &Path) -> Result<ConvertOutcome> {
    convert_with(src, &encode_lossless_webp, &sync_parent_dir)
}

/// 두 이미지 파일을 디코딩해 너비·높이와 RGBA8 바이트가 모두 같은지 비교합니다.
///
/// - 형식은 내용으로 판별합니다(PNG, JPEG, WebP). 그 밖의 파일은 [`ImagingError::UnsupportedFormat`].
/// - WebP 파일은 `image` 디코더와 libwebp 디코더 결과가 서로 같아야 같은 것으로 봅니다.
/// - 한쪽이라도 8비트를 넘는 채널(16비트 PNG 등)이면 RGBA8 비교가 정밀도 손실을 숨길 수 있으므로
///   `false`를 돌려줍니다.
pub fn verify_same_pixels(a: &Path, b: &Path) -> Result<bool> {
    let Some(pa) = decode_for_compare(&fs::read(a)?)? else {
        return Ok(false);
    };
    let Some(pb) = decode_for_compare(&fs::read(b)?)? else {
        return Ok(false);
    };
    Ok(pa.dimensions() == pb.dimensions() && pa.as_raw() == pb.as_raw())
}

/// RGBA8 픽셀 → WebP 바이트 인코더. 테스트에서 실패를 주입하려고 함수로 받습니다.
type Encoder<'a> = &'a dyn Fn(&[u8], u32, u32) -> Result<Vec<u8>>;
/// 확정 직후에 대상 경로로 부르는 마무리 작업(폴더 fsync).
type AfterCommit<'a> = &'a dyn Fn(&Path) -> io::Result<()>;

pub(crate) fn convert_with(
    src: &Path,
    encode: Encoder<'_>,
    after_commit: AfterCommit<'_>,
) -> Result<ConvertOutcome> {
    // `target`은 `src`와 같을 수 있지만(내용이 PNG인 `x.webp`) 그때는 3단계에서 건너뜁니다.
    // `tmp`는 `<src의 stem>.webp.tmp`라 `src`와 같아질 수 없습니다.
    let target = webp_target_path(src);
    let tmp = tmp_path(&target);

    // 1. 원본 읽기 (읽기 전용 핸들).
    let (original, src_meta) = read_with_metadata(src)?;
    let before_bytes = original.len() as u64;
    if image::guess_format(&original).ok() != Some(ImageFormat::Png) {
        return Ok(ConvertOutcome::Skipped(SkipReason::NotPng));
    }

    // 2. 청크 검사.
    let facts = scan_png(&original).ok_or(ImagingError::MalformedPng)?;
    if let Some(reason) = facts.skip_reason() {
        return Ok(ConvertOutcome::Skipped(reason));
    }

    // 3. 대상이 이미 있으면 아무것도 하지 않습니다.
    if path_exists(&target)? {
        return Ok(ConvertOutcome::Skipped(SkipReason::TargetExists));
    }

    // 4. 디코딩 → 인코딩.
    let decoded = image::load_from_memory_with_format(&original, ImageFormat::Png)?;
    if is_high_bit_depth(&decoded) {
        return Ok(ConvertOutcome::Skipped(SkipReason::HighBitDepth));
    }
    let pixels = decoded.into_rgba8();
    if pixels.dimensions() != (facts.width, facts.height) {
        return Err(ImagingError::MalformedPng);
    }
    let encoded = encode(pixels.as_raw(), facts.width, facts.height)?;
    let after_bytes = encoded.len() as u64;
    if after_bytes >= before_bytes {
        return Ok(ConvertOutcome::Skipped(SkipReason::NotSmaller));
    }

    // 5~8. `.tmp`에 쓰고 검증하고 fsync. 실패하면 `.tmp`만 지웁니다.
    let staged = stage_tmp(src, &tmp, &encoded, &pixels, &original, &src_meta);
    match staged {
        Ok(true) => {}
        Ok(false) => {
            remove_tmp(&tmp)?;
            return Ok(ConvertOutcome::Skipped(SkipReason::SourceChanged));
        }
        Err(err) => {
            // 정리 실패보다 원래 오류가 더 중요합니다. 남은 `.tmp`는 계약대로 지워도 안전합니다.
            let _ = remove_tmp(&tmp);
            return Err(err);
        }
    }

    // 9. 덮어쓰지 않는 확정.
    match commit_no_clobber(&tmp, &target) {
        Ok(Commit::Done) => {}
        Ok(Commit::TargetExists) => {
            remove_tmp(&tmp)?;
            return Ok(ConvertOutcome::Skipped(SkipReason::TargetExists));
        }
        Ok(Commit::TmpLeft(source)) => {
            return Err(ImagingError::Committed { target, source });
        }
        Err(err) => {
            let _ = remove_tmp(&tmp);
            return Err(err.into());
        }
    }

    // 10. 폴더 fsync. 실패해도 대상은 지우지 않고 앱에 알립니다.
    if let Err(source) = after_commit(&target) {
        return Err(ImagingError::Committed { target, source });
    }

    Ok(ConvertOutcome::Converted {
        target,
        before_bytes,
        after_bytes,
    })
}

/// `.tmp`를 쓰고, 다시 읽어 검증하고, 시각을 복사하고, fsync합니다.
/// 원본이 그 사이에 바뀌었으면 `Ok(false)`.
fn stage_tmp(
    src: &Path,
    tmp: &Path,
    encoded: &[u8],
    expected: &RgbaImage,
    original: &[u8],
    src_meta: &fs::Metadata,
) -> Result<bool> {
    // 이전 크래시로 남은 `.tmp`는 지웁니다. 심볼릭 링크라도 링크만 지우므로 다른 파일을 덮어쓰지
    // 않고, 이어지는 `create_new`가 그 사이에 생긴 파일도 덮어쓰지 않게 막습니다.
    remove_tmp(tmp)?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(tmp)?;
    file.write_all(encoded)?;
    file.flush()?;

    // 6. 디스크에서 다시 읽어 검증.
    let written = fs::read(tmp)?;
    if !webp_matches(&written, expected)? {
        return Err(ImagingError::VerificationFailed);
    }

    // 7. 시각 복사 후 fsync. 시각을 먼저 바꿔야 fsync가 메타데이터까지 내려 씁니다.
    file.set_times(file_times(src_meta))?;
    file.sync_all()?;
    drop(file);

    // 8. 원본이 그대로인지 확인.
    let (now, now_meta) = read_with_metadata(src)?;
    Ok(now == original && now_meta.modified().ok() == src_meta.modified().ok())
}

enum Commit {
    /// 대상 확정, `.tmp` 없음.
    Done,
    /// 대상 자리에 이미 무언가 있음. 아무것도 바꾸지 않았습니다(`.tmp`는 남아 있음).
    TargetExists,
    /// 대상은 확정됐지만 `.tmp` 이름을 지우지 못함.
    TmpLeft(io::Error),
}

/// `tmp`를 `target`으로 확정하되 `target`이 이미 있으면 절대 덮어쓰지 않습니다.
///
/// 하드 링크는 대상이 있으면 실패하므로 원자적인 no-clobber가 됩니다. FAT/exFAT처럼 하드 링크가
/// 없는 파일 시스템에서는 존재 확인 후 `rename`으로 대신합니다(그 사이 아주 짧은 경합 창이 있음).
fn commit_no_clobber(tmp: &Path, target: &Path) -> io::Result<Commit> {
    match fs::hard_link(tmp, target) {
        Ok(()) => Ok(match fs::remove_file(tmp) {
            Ok(()) => Commit::Done,
            Err(err) => Commit::TmpLeft(err),
        }),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Ok(Commit::TargetExists),
        Err(_) => rename_if_absent(tmp, target),
    }
}

fn rename_if_absent(tmp: &Path, target: &Path) -> io::Result<Commit> {
    if path_exists(target)? {
        return Ok(Commit::TargetExists);
    }
    fs::rename(tmp, target)?;
    Ok(Commit::Done)
}

/// `.tmp`를 지웁니다. 없으면 성공으로 봅니다.
fn remove_tmp(tmp: &Path) -> io::Result<()> {
    match fs::remove_file(tmp) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// 심볼릭 링크를 따라가지 않고 그 경로에 무언가 있는지. 확인 자체가 실패하면 오류.
fn path_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn read_with_metadata(path: &Path) -> io::Result<(Vec<u8>, fs::Metadata)> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    file.read_to_end(&mut bytes)?;
    Ok((bytes, meta))
}

/// 원본의 수정 시각(Windows는 만든 시각도)을 담은 [`FileTimes`].
fn file_times(meta: &fs::Metadata) -> FileTimes {
    let mut times = FileTimes::new();
    if let Ok(modified) = meta.modified() {
        times = times.set_modified(modified);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTimesExt;
        if let Ok(created) = meta.created() {
            times = times.set_created(created);
        }
    }
    times
}

/// 확정 뒤 폴더의 디렉터리 항목을 디스크에 내려 씁니다.
fn sync_parent_dir(target: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let parent = match target.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        File::open(parent)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        // Windows는 일반 권한으로 폴더 핸들을 fsync할 수 없고, NTFS 이름 변경은 저널링됩니다.
        let _ = target;
        Ok(())
    }
}

/// libwebp 무손실 인코딩.
///
/// 설정값은 `WebPConfigLosslessPreset(config, 6)`과 같습니다. libwebp-sys 0.9.6이 포함한
/// libwebp 소스 `vendor/src/enc/config_enc.c`의 `kLosslessPresets`:
/// `{ 0, 0 }, { 1, 20 }, { 2, 25 }, { 3, 30 }, { 3, 50 }, { 4, 50 }, { 4, 75 }, ...` (method, quality)
/// 에서 level 6 = `{ 4, 75 }`이고, 그 함수는 `lossless = 1`도 설정합니다. FFI 함수를 직접 부르면
/// `unsafe`가 필요하므로 같은 값을 필드에 직접 넣습니다.
/// `exact = 1`은 완전히 투명한 픽셀 아래의 RGB 값도 그대로 보존하게 합니다.
fn encode_lossless_webp(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let expected = u64::from(width) * u64::from(height) * 4;
    if rgba.len() as u64 != expected || width == 0 || height == 0 {
        // `webp::Encoder`는 버퍼가 짧으면 panic하므로 미리 막습니다.
        return Err(ImagingError::Encode("pixel buffer size mismatch".into()));
    }
    let mut config = webp::WebPConfig::new()
        .map_err(|()| ImagingError::Encode("WebPConfig init failed".into()))?;
    config.lossless = 1;
    config.exact = 1;
    config.method = 4;
    config.quality = 75.0;
    let memory = webp::Encoder::from_rgba(rgba, width, height)
        .encode_advanced(&config)
        .map_err(|err| ImagingError::Encode(format!("{err:?}")))?;
    Ok(memory.to_vec())
}

/// `bytes`가 WebP이고, `image` 디코더와 libwebp 디코더 모두 `expected`와 같은 픽셀을 내는지.
fn webp_matches(bytes: &[u8], expected: &RgbaImage) -> Result<bool> {
    if image::guess_format(bytes).ok() != Some(ImageFormat::WebP) {
        return Ok(false);
    }
    let Ok(decoded) = image::load_from_memory_with_format(bytes, ImageFormat::WebP) else {
        return Ok(false);
    };
    let decoded = decoded.into_rgba8();
    Ok(decoded.dimensions() == expected.dimensions()
        && decoded.as_raw() == expected.as_raw()
        && libwebp_matches(bytes, expected))
}

/// libwebp로 디코딩한 결과가 `expected`와 같은지. RGB로 나오면 알파를 255로 봅니다.
fn libwebp_matches(bytes: &[u8], expected: &RgbaImage) -> bool {
    let Some(features) = webp::BitstreamFeatures::new(bytes) else {
        return false;
    };
    // 디코더가 `width * height`를 u32로 계산하므로 범위를 먼저 확인합니다.
    if features.has_animation()
        || features.width() > WEBP_MAX_DIMENSION
        || features.height() > WEBP_MAX_DIMENSION
    {
        return false;
    }
    let Some(image) = webp::Decoder::new(bytes).decode() else {
        return false;
    };
    if (image.width(), image.height()) != expected.dimensions() {
        return false;
    }
    let raw = expected.as_raw();
    if image.is_alpha() {
        &*image == raw.as_slice()
    } else {
        image.len() / 3 == raw.len() / 4
            && image
                .as_chunks::<3>()
                .0
                .iter()
                .zip(raw.as_chunks::<4>().0)
                .all(|(rgb, rgba)| rgb == &rgba[..3] && rgba[3] == u8::MAX)
    }
}

/// 비교용 디코딩. 8비트를 넘는 채널이면 `None`. WebP는 libwebp 결과와도 일치해야 합니다.
fn decode_for_compare(bytes: &[u8]) -> Result<Option<RgbaImage>> {
    let format = image::guess_format(bytes).map_err(|_| ImagingError::UnsupportedFormat)?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err(ImagingError::UnsupportedFormat);
    }
    let decoded = image::load_from_memory_with_format(bytes, format)?;
    if is_high_bit_depth(&decoded) {
        return Ok(None);
    }
    let rgba = decoded.into_rgba8();
    if format == ImageFormat::WebP && !libwebp_matches(bytes, &rgba) {
        return Ok(None);
    }
    Ok(Some(rgba))
}

fn is_high_bit_depth(image: &DynamicImage) -> bool {
    image.color().bytes_per_pixel() > image.color().channel_count()
}

/// [`scan_png`]가 청크에서 읽은 사실.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct PngFacts {
    width: u32,
    height: u32,
    bit_depth: u8,
    animated: bool,
    lossy_color: bool,
}

impl PngFacts {
    fn skip_reason(&self) -> Option<SkipReason> {
        if self.animated {
            Some(SkipReason::Animated)
        } else if self.lossy_color {
            Some(SkipReason::ColorProfile)
        } else if self.bit_depth > 8 {
            Some(SkipReason::HighBitDepth)
        } else if self.width > WEBP_MAX_DIMENSION || self.height > WEBP_MAX_DIMENSION {
            Some(SkipReason::TooLarge)
        } else {
            None
        }
    }
}

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// sRGB 원색과 백색점을 담은 `cHRM` 데이터(값 × 100000, 빅 엔디언):
/// 백색 (0.3127, 0.3290), R (0.64, 0.33), G (0.30, 0.60), B (0.15, 0.06).
const SRGB_CHRM: [u32; 8] = [
    31_270, 32_900, 64_000, 33_000, 30_000, 60_000, 15_000, 6_000,
];

/// sRGB와 같다고 볼 `gAMA` 값(1/2.2 × 100000 = 45455, 반올림 오차 허용).
const SRGB_GAMA: std::ops::RangeInclusive<u32> = 45_454..=45_456;

/// 색 정보 청크를 모아 "WebP로 옮기면 잃는 색 정보가 있는지"를 판정합니다.
/// 변환 건너뛰기([`SkipReason::ColorProfile`])와 갤러리의 색 프로필 표시가 같은 규칙을 씁니다.
#[derive(Debug, Default)]
struct ColorChunks {
    srgb: bool,
    iccp: bool,
    hdr: bool,
    gama: Option<u32>,
    chrm_is_srgb: Option<bool>,
}

impl ColorChunks {
    /// 색 관련 청크를 기록합니다. 구조가 깨졌으면 `None`.
    fn observe(&mut self, kind: &[u8], data: &[u8]) -> Option<()> {
        match kind {
            b"iCCP" => self.iccp = true,
            b"sRGB" => self.srgb = true,
            b"cICP" | b"mDCV" | b"mDCv" | b"cLLI" | b"cLLi" => self.hdr = true,
            b"gAMA" => self.gama = Some(be_u32(data)?),
            b"cHRM" => {
                if data.len() != 32 {
                    return None;
                }
                let is_srgb = data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(SRGB_CHRM)
                    .all(|(v, want)| be_u32(v) == Some(want));
                self.chrm_is_srgb = Some(is_srgb);
            }
            _ => {}
        }
        Some(())
    }

    /// 데이터를 읽어야 판정할 수 있는 청크인지(나머지는 이름만 보면 됩니다).
    fn needs_data(kind: &[u8]) -> bool {
        matches!(kind, b"gAMA" | b"cHRM")
    }

    fn lossy(&self) -> bool {
        // `sRGB`가 있으면 PNG 명세상 `gAMA`/`cHRM`은 무시되는 대체값입니다.
        let non_srgb_fallback = !self.srgb
            && (self.chrm_is_srgb == Some(false)
                || self.gama.is_some_and(|g| !SRGB_GAMA.contains(&g)));
        self.iccp || self.hdr || non_srgb_fallback
    }
}

/// PNG 청크를 `IEND`까지 훑습니다. 구조가 깨졌으면 `None`. CRC는 디코더가 검사합니다.
fn scan_png(bytes: &[u8]) -> Option<PngFacts> {
    let mut rest = bytes.strip_prefix(&PNG_SIGNATURE)?;
    let mut facts = PngFacts::default();
    let mut seen_ihdr = false;
    let mut color = ColorChunks::default();

    loop {
        let len = usize::try_from(be_u32(rest.get(0..4)?)?).ok()?;
        let kind = rest.get(4..8)?;
        let data_end = len.checked_add(8)?;
        let data = rest.get(8..data_end)?;
        let chunk_end = data_end.checked_add(4)?;
        let next = rest.get(chunk_end..)?;

        if !seen_ihdr && kind != b"IHDR" {
            return None;
        }
        match kind {
            b"IHDR" => {
                if seen_ihdr || data.len() != 13 {
                    return None;
                }
                seen_ihdr = true;
                facts.width = be_u32(data.get(0..4)?)?;
                facts.height = be_u32(data.get(4..8)?)?;
                facts.bit_depth = *data.get(8)?;
                if facts.width == 0 || facts.height == 0 {
                    return None;
                }
            }
            b"acTL" => facts.animated = true,
            b"IEND" => break,
            _ => color.observe(kind, data)?,
        }
        rest = next;
    }

    facts.lossy_color = color.lossy();
    Some(facts)
}

/// PNG 파일에 WebP로 옮기면 잃는 색 정보(ICC 프로필, HDR, sRGB가 아닌 감마·원색)가 있는지.
///
/// 색 정보 청크는 명세상 이미지 데이터(`IDAT`) 앞에 오므로, 파일 앞부분의 청크 머리만 읽고 멈춥니다.
/// PNG가 아니면 `false`. 구조가 깨진 PNG는 [`ImagingError::MalformedPng`].
pub fn has_color_profile(path: &Path) -> Result<bool> {
    /// 색 청크 데이터로 읽을 최대 크기. `gAMA`(4)와 `cHRM`(32)만 읽으므로 넉넉합니다.
    const MAX_COLOR_DATA: u32 = 64;
    let mut file = io::BufReader::new(File::open(path)?);
    let mut signature = [0u8; 8];
    match file.read_exact(&mut signature) {
        Ok(()) if signature == PNG_SIGNATURE => {}
        Ok(()) => return Ok(false),
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(false),
        Err(err) => return Err(err.into()),
    }
    let mut color = ColorChunks::default();
    loop {
        let mut head = [0u8; 8];
        file.read_exact(&mut head)
            .map_err(|_| ImagingError::MalformedPng)?;
        let len = be_u32(&head[0..4]).ok_or(ImagingError::MalformedPng)?;
        let kind = &head[4..8];
        if kind == b"IDAT" || kind == b"IEND" {
            break;
        }
        if ColorChunks::needs_data(kind) {
            if len > MAX_COLOR_DATA {
                return Err(ImagingError::MalformedPng);
            }
            let mut data = vec![0u8; len as usize];
            file.read_exact(&mut data)
                .map_err(|_| ImagingError::MalformedPng)?;
            color
                .observe(kind, &data)
                .ok_or(ImagingError::MalformedPng)?;
            file.seek_relative(4)?; // CRC
        } else {
            color.observe(kind, &[]).ok_or(ImagingError::MalformedPng)?;
            file.seek_relative(i64::from(len) + 4)?;
        }
    }
    Ok(color.lossy())
}

fn be_u32(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, Rgba};
    use tempfile::TempDir;

    /// 스크린샷처럼 단색 면이 많은 이미지.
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

    fn png_bytes(img: &RgbaImage) -> Vec<u8> {
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        out
    }

    fn setup() -> (TempDir, PathBuf, Vec<u8>) {
        let dir = TempDir::new().unwrap();
        let src = dir.path().join("shot.png");
        let bytes = png_bytes(&screenshot_like(400, 300));
        fs::write(&src, &bytes).unwrap();
        (dir, src, bytes)
    }

    fn no_after(_: &Path) -> io::Result<()> {
        Ok(())
    }

    /// 실패한 뒤 원본이 그대로이고 대상과 `.tmp`가 없는지.
    fn assert_untouched(src: &Path, original: &[u8]) {
        assert_eq!(fs::read(src).unwrap(), original, "원본이 바뀜");
        assert!(!webp_target_path(src).exists(), "대상이 생김");
        assert!(!webp_tmp_path(src).exists(), ".tmp가 남음");
    }

    #[test]
    fn verification_failure_keeps_original_and_cleans_tmp() {
        let (_dir, src, original) = setup();
        // 실제로 디코딩 가능한 WebP지만 픽셀 하나가 다른 결과를 내는 인코더.
        let corrupting = |rgba: &[u8], w: u32, h: u32| {
            let mut changed = rgba.to_vec();
            changed[0] ^= 1;
            encode_lossless_webp(&changed, w, h)
        };
        let err = convert_with(&src, &corrupting, &no_after).unwrap_err();
        assert!(matches!(err, ImagingError::VerificationFailed), "{err:?}");
        assert_untouched(&src, &original);
    }

    #[test]
    fn hidden_rgb_loss_is_caught_by_verification() {
        let dir = TempDir::new().unwrap();
        let src = dir.path().join("alpha.png");
        let mut img = screenshot_like(200, 200);
        for (x, y, px) in img.enumerate_pixels_mut() {
            if x < 50 {
                *px = Rgba([(x * 5) as u8, (y % 256) as u8, 7, 0]);
            }
        }
        let original = png_bytes(&img);
        fs::write(&src, &original).unwrap();
        // `exact = 0`이면 libwebp가 투명 픽셀 아래 RGB를 바꿉니다. 검증이 이를 잡아야 합니다.
        let inexact = |rgba: &[u8], w: u32, h: u32| {
            let mut config = webp::WebPConfig::new().unwrap();
            config.lossless = 1;
            config.exact = 0;
            config.method = 4;
            config.quality = 75.0;
            let mem = webp::Encoder::from_rgba(rgba, w, h)
                .encode_advanced(&config)
                .unwrap();
            Ok(mem.to_vec())
        };
        let err = convert_with(&src, &inexact, &no_after).unwrap_err();
        assert!(matches!(err, ImagingError::VerificationFailed), "{err:?}");
        assert_untouched(&src, &original);
    }

    #[test]
    fn undecodable_encoder_output_is_a_verification_failure() {
        let (_dir, src, original) = setup();
        let garbage = |_: &[u8], _: u32, _: u32| Ok(b"RIFF\0\0\0\0WEBPjunk".to_vec());
        let err = convert_with(&src, &garbage, &no_after).unwrap_err();
        assert!(matches!(err, ImagingError::VerificationFailed), "{err:?}");
        assert_untouched(&src, &original);
    }

    #[test]
    fn encoder_error_keeps_original() {
        let (_dir, src, original) = setup();
        let failing = |_: &[u8], _: u32, _: u32| Err(ImagingError::Encode("injected".into()));
        let err = convert_with(&src, &failing, &no_after).unwrap_err();
        assert!(matches!(err, ImagingError::Encode(_)), "{err:?}");
        assert_untouched(&src, &original);
    }

    #[test]
    fn larger_output_is_not_smaller() {
        let (_dir, src, original) = setup();
        let len = original.len();
        let bloated = move |_: &[u8], _: u32, _: u32| Ok(vec![0; len]);
        let outcome = convert_with(&src, &bloated, &no_after).unwrap();
        assert_eq!(outcome, ConvertOutcome::Skipped(SkipReason::NotSmaller));
        assert_untouched(&src, &original);
    }

    #[test]
    fn source_changed_during_conversion_is_skipped() {
        let (_dir, src, _) = setup();
        let edited = png_bytes(&screenshot_like(401, 300));
        let src_for_encoder = src.clone();
        let edited_for_encoder = edited.clone();
        // 인코딩하는 동안 사용자가 원본을 편집해 저장한 상황.
        let editing = move |rgba: &[u8], w: u32, h: u32| {
            fs::write(&src_for_encoder, &edited_for_encoder).unwrap();
            encode_lossless_webp(rgba, w, h)
        };
        let outcome = convert_with(&src, &editing, &no_after).unwrap();
        assert_eq!(outcome, ConvertOutcome::Skipped(SkipReason::SourceChanged));
        assert_untouched(&src, &edited);
    }

    #[test]
    fn failure_after_commit_reports_existing_target() {
        let (_dir, src, original) = setup();
        let failing_sync = |_: &Path| Err(io::Error::other("injected fsync failure"));
        let err = convert_with(&src, &encode_lossless_webp, &failing_sync).unwrap_err();
        let ImagingError::Committed { target, .. } = err else {
            panic!("expected Committed, got {err:?}");
        };
        assert_eq!(target, webp_target_path(&src));
        assert!(target.exists(), "확정된 대상을 지우면 안 됨");
        assert!(!webp_tmp_path(&src).exists());
        assert_eq!(fs::read(&src).unwrap(), original);
        assert!(verify_same_pixels(&src, &target).unwrap());
    }

    #[test]
    fn rename_fallback_never_clobbers() {
        let dir = TempDir::new().unwrap();
        let tmp = dir.path().join("a.webp.tmp");
        let target = dir.path().join("a.webp");
        fs::write(&tmp, b"new").unwrap();
        fs::write(&target, b"existing").unwrap();
        assert!(matches!(
            rename_if_absent(&tmp, &target).unwrap(),
            Commit::TargetExists
        ));
        assert_eq!(fs::read(&target).unwrap(), b"existing");

        fs::remove_file(&target).unwrap();
        assert!(matches!(
            rename_if_absent(&tmp, &target).unwrap(),
            Commit::Done
        ));
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert!(!tmp.exists());
    }

    #[test]
    fn hard_link_commit_never_clobbers() {
        let dir = TempDir::new().unwrap();
        let tmp = dir.path().join("a.webp.tmp");
        let target = dir.path().join("a.webp");
        fs::write(&tmp, b"new").unwrap();
        fs::write(&target, b"existing").unwrap();
        assert!(matches!(
            commit_no_clobber(&tmp, &target).unwrap(),
            Commit::TargetExists
        ));
        assert_eq!(fs::read(&target).unwrap(), b"existing");
        assert_eq!(fs::read(&tmp).unwrap(), b"new");
    }

    #[test]
    fn encoder_rejects_wrong_buffer_size_without_panicking() {
        assert!(encode_lossless_webp(&[0; 15], 2, 2).is_err());
        assert!(encode_lossless_webp(&[], 0, 0).is_err());
    }

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&[0; 4]); // scan_png는 CRC를 보지 않습니다.
        out
    }

    fn png_with(extra: &[Vec<u8>]) -> Vec<u8> {
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&3u32.to_be_bytes());
        ihdr.extend_from_slice(&2u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut out = PNG_SIGNATURE.to_vec();
        out.extend(chunk(b"IHDR", &ihdr));
        for c in extra {
            out.extend_from_slice(c);
        }
        out.extend(chunk(b"IDAT", &[]));
        out.extend(chunk(b"IEND", &[]));
        out
    }

    fn chrm(values: [u32; 8]) -> Vec<u8> {
        chunk(
            b"cHRM",
            &values
                .iter()
                .flat_map(|v| v.to_be_bytes())
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn color_profile_is_read_from_the_header_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, extra: &[Vec<u8>]| {
            let path = dir.path().join(name);
            fs::write(&path, png_with(extra)).unwrap();
            path
        };
        let plain = write("plain.png", &[]);
        let icc = write("icc.png", &[chunk(b"iCCP", b"x\0\0z")]);
        let srgb = write(
            "srgb.png",
            &[
                chunk(b"sRGB", &[0]),
                chunk(b"gAMA", &45_455u32.to_be_bytes()),
            ],
        );
        let gamma = write("gamma.png", &[chunk(b"gAMA", &100_000u32.to_be_bytes())]);
        assert!(!has_color_profile(&plain).unwrap());
        assert!(has_color_profile(&icc).unwrap());
        assert!(!has_color_profile(&srgb).unwrap());
        assert!(has_color_profile(&gamma).unwrap());

        let jpeg = dir.path().join("a.jpg");
        fs::write(&jpeg, [0xFF, 0xD8, 0xFF, 0xE0]).unwrap();
        assert!(!has_color_profile(&jpeg).unwrap());
        let broken = dir.path().join("broken.png");
        fs::write(&broken, PNG_SIGNATURE).unwrap();
        assert!(matches!(
            has_color_profile(&broken),
            Err(ImagingError::MalformedPng)
        ));
    }

    #[test]
    fn scan_reads_ihdr() {
        let facts = scan_png(&png_with(&[])).unwrap();
        assert_eq!((facts.width, facts.height, facts.bit_depth), (3, 2, 8));
        assert_eq!(facts.skip_reason(), None);
    }

    #[test]
    fn scan_color_rules() {
        let gama = |g: u32| chunk(b"gAMA", &g.to_be_bytes());
        let reason = |extra: &[Vec<u8>]| scan_png(&png_with(extra)).unwrap().skip_reason();
        let color = Some(SkipReason::ColorProfile);

        assert_eq!(reason(&[chunk(b"iCCP", b"x\0\0z")]), color);
        assert_eq!(
            reason(&[chunk(b"sRGB", &[0]), chunk(b"iCCP", b"x\0\0z")]),
            color
        );
        assert_eq!(reason(&[chunk(b"cICP", &[9, 16, 0, 1])]), color);
        assert_eq!(reason(&[chunk(b"mDCV", &[0; 24])]), color);
        assert_eq!(reason(&[gama(100_000)]), color);
        assert_eq!(reason(&[chrm([1; 8])]), color);

        assert_eq!(reason(&[chunk(b"sRGB", &[0])]), None);
        assert_eq!(reason(&[chunk(b"sRGB", &[0]), gama(45_455)]), None);
        // sRGB가 있으면 gAMA/cHRM은 무시되는 대체값.
        assert_eq!(
            reason(&[chunk(b"sRGB", &[0]), gama(100_000), chrm([1; 8])]),
            None
        );
        assert_eq!(reason(&[gama(45_455)]), None);
        assert_eq!(reason(&[gama(45_455), chrm(SRGB_CHRM)]), None);
        assert_eq!(
            reason(&[chunk(b"pHYs", &[0; 9]), chunk(b"tEXt", b"a\0b")]),
            None
        );
    }

    #[test]
    fn scan_detects_animation_and_depth() {
        let facts = scan_png(&png_with(&[chunk(b"acTL", &[0; 8])])).unwrap();
        assert_eq!(facts.skip_reason(), Some(SkipReason::Animated));

        let mut bytes = png_with(&[]);
        bytes[8 + 8 + 8] = 16; // IHDR bit depth
        let facts = scan_png(&bytes).unwrap();
        assert_eq!(facts.skip_reason(), Some(SkipReason::HighBitDepth));
    }

    #[test]
    fn scan_rejects_malformed() {
        let good = png_with(&[]);
        assert!(scan_png(&good[..good.len() - 3]).is_none(), "IEND 잘림");
        assert!(scan_png(&good[..20]).is_none());
        assert!(scan_png(b"not a png").is_none());
        // IHDR이 첫 청크가 아님.
        let mut bad = PNG_SIGNATURE.to_vec();
        bad.extend(chunk(b"sRGB", &[0]));
        bad.extend_from_slice(&good[8..]);
        assert!(scan_png(&bad).is_none());
        // 길이 필드가 파일보다 큼.
        let mut huge = good.clone();
        huge[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(scan_png(&huge).is_none());
    }

    #[test]
    fn tmp_path_never_equals_source() {
        for name in [
            "a.png",
            "a",
            "a.tmp",
            "a.webp.tmp",
            "a.webp.webp.tmp",
            "a.WEBP.TMP",
            ".tmp",
        ] {
            let src = Path::new("d").join(name);
            let tmp = webp_tmp_path(&src);
            assert!(
                !tmp.to_string_lossy()
                    .eq_ignore_ascii_case(&src.to_string_lossy()),
                "{name}"
            );
        }
    }
}
