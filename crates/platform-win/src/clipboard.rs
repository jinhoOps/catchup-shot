//! 클립보드에 이미지 넣기. 앱마다 읽는 형식이 달라서 PNG와 DIB를 함께 올립니다.
//!
//! 이 모듈이 올린 내용에는 빈 표식 형식 [`OWNED_FORMAT_NAME`]이 함께 붙습니다.
//! [`crate::clipboard_watch`]는 이 표식을 보고 앱이 직접 복사한 이미지를 다시 캡처하지 않습니다.

use std::path::Path;

use crate::{PlatformError, Result};

/// `DROPFILES` 헤더 크기(바이트: `pFiles` + `POINT` + `fNC` + `fWide`).
pub const DROPFILES_HEADER_LEN: usize = 20;

/// `BITMAPV5HEADER`의 크기(바이트).
pub const DIBV5_HEADER_LEN: usize = 124;

const BI_BITFIELDS: u32 = 3;
/// `LCS_sRGB` (`'sRGB'`).
const LCS_SRGB: u32 = 0x7352_4742;
/// `LCS_GM_IMAGES`.
const LCS_GM_IMAGES: u32 = 4;
/// 96 DPI를 미터당 픽셀로 바꾼 값.
const PELS_PER_METER_96DPI: i32 = 3780;

/// Catchup이 직접 클립보드에 올린 내용임을 표시하는 등록 클립보드 형식의 이름.
/// [`set_image`]가 1바이트짜리 빈 표식으로 올리고, [`crate::clipboard_watch`]는 이 형식이 있으면 건너뜁니다.
pub const OWNED_FORMAT_NAME: &str = "Catchup.Owned";

/// 이미지를 클립보드에 넣습니다. 기존 클립보드 내용은 지워집니다.
///
/// - `png`: 등록 형식 `"PNG"`로 그대로 올립니다(알파 보존). 오피스, 브라우저, 슬랙 등이 이 형식을 읽습니다.
/// - `rgba`: `width * height * 4` 바이트. `CF_DIBV5`(32bpp, `BI_BITFIELDS`, 알파 포함)로 변환해 올립니다.
///   `CF_DIB`/`CF_BITMAP`만 읽는 옛 앱에는 Windows가 `CF_DIBV5`에서 자동으로 변환해 줍니다.
/// - 표식 [`OWNED_FORMAT_NAME`]도 함께 올려 [`crate::clipboard_watch`]가 이 내용을 건너뛰게 합니다.
///
/// 다른 앱이 클립보드를 잡고 있으면 짧게 몇 번 다시 시도합니다. 아무 스레드에서나 불러도 됩니다.
/// Windows가 아니면 [`PlatformError::Unsupported`]를 돌려줍니다.
pub fn set_image(png: &[u8], width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    imp::set_image(png, width, height, rgba)
}

/// 파일 하나를 `CF_HDROP`으로 클립보드에 올립니다(메신저·탐색기 붙여넣기용).
///
/// [`OWNED_FORMAT_NAME`] 표식도 함께 올려 [`crate::clipboard_watch`]가 다시 저장하지 않게 막습니다.
pub fn set_file_drop(path: &Path) -> Result<()> {
    set_file_drops(&[path])
}

/// 여러 파일을 한 번에 `CF_HDROP`으로 클립보드에 올립니다. 탐색기에 붙여 넣으면 모두 복사됩니다.
pub fn set_file_drops(paths: &[&Path]) -> Result<()> {
    imp::set_file_drops(paths)
}

/// UTF-8 문자열을 NUL 종료 UTF-16LE(`CF_UNICODETEXT`) 바이트로 인코딩합니다.
pub fn utf16_clipboard_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// 유니코드 텍스트(`CF_UNICODETEXT`)를 클립보드에 넣습니다. 기존 클립보드 내용은 지워집니다.
pub fn set_text(text: &str) -> Result<()> {
    imp::set_text(text)
}

/// `DROPFILES` 헤더 + UTF-16 파일 경로 + 이중 NUL 종료 바이트를 만듭니다.
pub fn dropfiles_bytes(path: &Path) -> Result<Vec<u8>> {
    dropfiles_bytes_many(&[path])
}

/// 여러 경로를 담은 `DROPFILES` 블록. 경로마다 NUL로 끝나고, 목록 끝에 NUL이 하나 더 붙습니다.
pub fn dropfiles_bytes_many(paths: &[&Path]) -> Result<Vec<u8>> {
    if paths.is_empty() {
        return Err(PlatformError::InvalidInput("올릴 파일이 없습니다"));
    }
    let mut wide: Vec<u16> = Vec::new();
    for path in paths {
        if path.as_os_str().is_empty() || !path.is_absolute() {
            return Err(PlatformError::InvalidInput("절대 경로가 아닙니다"));
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            wide.extend(path.as_os_str().encode_wide());
        }
        #[cfg(not(windows))]
        wide.extend(path.to_string_lossy().encode_utf16());
        wide.push(0);
    }

    let mut out = Vec::with_capacity(DROPFILES_HEADER_LEN + (wide.len() + 1) * 2);
    out.extend_from_slice(&(DROPFILES_HEADER_LEN as u32).to_le_bytes()); // pFiles
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    out.extend_from_slice(&0u32.to_le_bytes()); // fNC
    out.extend_from_slice(&1u32.to_le_bytes()); // fWide = TRUE
    debug_assert_eq!(out.len(), DROPFILES_HEADER_LEN);
    for unit in wide {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

/// RGBA 픽셀(위에서 아래로, 행 사이 패딩 없음)을 `CF_DIBV5` 클립보드 데이터로 만듭니다.
///
/// 결과는 `BITMAPV5HEADER`(124바이트) 바로 뒤에 픽셀이 오는 패킹된 DIB입니다.
/// - 32bpp, `BI_BITFIELDS`, 마스크 R=`0x00FF0000` G=`0x0000FF00` B=`0x000000FF` A=`0xFF000000`
///   (즉 메모리상 바이트 순서 B, G, R, A). 알파는 곱하지 않은 그대로(straight) 둡니다.
/// - 높이가 양수인 bottom-up DIB이므로 마지막 행이 먼저 옵니다.
/// - 색 공간은 sRGB.
///
/// 크기가 0이거나 `rgba` 길이가 `width * height * 4`와 다르거나 너무 크면 `InvalidInput`.
pub fn dibv5_bytes(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    if width == 0 || height == 0 {
        return Err(PlatformError::InvalidInput("이미지 크기가 0입니다"));
    }
    let w =
        i32::try_from(width).map_err(|_| PlatformError::InvalidInput("이미지가 너무 큽니다"))?;
    let h =
        i32::try_from(height).map_err(|_| PlatformError::InvalidInput("이미지가 너무 큽니다"))?;
    let size_image = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(4))
        .ok_or(PlatformError::InvalidInput("이미지가 너무 큽니다"))?;
    let size_image_usize = usize::try_from(size_image)
        .map_err(|_| PlatformError::InvalidInput("이미지가 너무 큽니다"))?;
    if rgba.len() != size_image_usize {
        return Err(PlatformError::InvalidInput(
            "RGBA 버퍼 길이가 width * height * 4와 다릅니다",
        ));
    }

    let mut out = Vec::with_capacity(DIBV5_HEADER_LEN + size_image_usize);
    let u32le = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    let i32le = |out: &mut Vec<u8>, v: i32| out.extend_from_slice(&v.to_le_bytes());

    u32le(&mut out, DIBV5_HEADER_LEN as u32); // bV5Size
    i32le(&mut out, w); // bV5Width
    i32le(&mut out, h); // bV5Height (양수 = bottom-up)
    out.extend_from_slice(&1u16.to_le_bytes()); // bV5Planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bV5BitCount
    u32le(&mut out, BI_BITFIELDS); // bV5Compression
    u32le(&mut out, size_image); // bV5SizeImage
    i32le(&mut out, PELS_PER_METER_96DPI); // bV5XPelsPerMeter
    i32le(&mut out, PELS_PER_METER_96DPI); // bV5YPelsPerMeter
    u32le(&mut out, 0); // bV5ClrUsed
    u32le(&mut out, 0); // bV5ClrImportant
    u32le(&mut out, 0x00FF_0000); // bV5RedMask
    u32le(&mut out, 0x0000_FF00); // bV5GreenMask
    u32le(&mut out, 0x0000_00FF); // bV5BlueMask
    u32le(&mut out, 0xFF00_0000); // bV5AlphaMask
    u32le(&mut out, LCS_SRGB); // bV5CSType
    out.extend_from_slice(&[0u8; 36]); // bV5Endpoints (CIEXYZTRIPLE, sRGB면 무시)
    u32le(&mut out, 0); // bV5GammaRed
    u32le(&mut out, 0); // bV5GammaGreen
    u32le(&mut out, 0); // bV5GammaBlue
    u32le(&mut out, LCS_GM_IMAGES); // bV5Intent
    u32le(&mut out, 0); // bV5ProfileData
    u32le(&mut out, 0); // bV5ProfileSize
    u32le(&mut out, 0); // bV5Reserved
    debug_assert_eq!(out.len(), DIBV5_HEADER_LEN);

    let stride = width as usize * 4;
    for row in rgba.chunks_exact(stride).rev() {
        for &[r, g, b, a] in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[b, g, r, a]);
        }
    }
    Ok(out)
}

#[cfg(windows)]
pub(crate) mod imp {
    use std::path::Path;
    use std::time::Duration;

    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::{CF_DIBV5, CF_HDROP, CF_UNICODETEXT};
    use windows::core::{HSTRING, PCWSTR, w};

    use crate::{PlatformError, Result, os_err};

    /// 다른 앱이 클립보드를 잡고 있을 때 다시 시도하는 횟수와 간격(최대 약 0.2초).
    const OPEN_ATTEMPTS: u32 = 10;
    const OPEN_RETRY_DELAY: Duration = Duration::from_millis(20);

    pub fn set_image(png: &[u8], width: u32, height: u32, rgba: &[u8]) -> Result<()> {
        if png.is_empty() {
            return Err(PlatformError::InvalidInput("PNG 데이터가 비어 있습니다"));
        }
        let dib = super::dibv5_bytes(width, height, rgba)?;
        let png_format = registered_format(w!("PNG"))?;
        let owned_format = owned_format()?;

        let _clipboard = Clipboard::open()?;
        // SAFETY: 이 스레드가 바로 위에서 클립보드를 열었습니다.
        unsafe { EmptyClipboard() }.map_err(|e| os_err("EmptyClipboard", &e))?;
        // PNG를 먼저 올립니다. 형식 목록 순서대로 고르는 앱이 알파가 보존된 PNG를 먼저 보게 됩니다.
        put(png_format, png)?;
        put(u32::from(CF_DIBV5.0), &dib)?;
        // 내용은 의미가 없는 표식입니다. 0바이트 할당은 "버려진 블록"이 되므로 1바이트를 씁니다.
        put(owned_format, &[0])?;
        Ok(())
    }

    pub fn set_file_drops(paths: &[&Path]) -> Result<()> {
        let dropfiles = super::dropfiles_bytes_many(paths)?;
        let owned_format = owned_format()?;

        let _clipboard = Clipboard::open()?;
        // SAFETY: 이 스레드가 바로 위에서 클립보드를 열었습니다.
        unsafe { EmptyClipboard() }.map_err(|e| os_err("EmptyClipboard", &e))?;
        put(u32::from(CF_HDROP.0), &dropfiles)?;
        put(owned_format, &[0])?;
        Ok(())
    }

    pub fn set_text(text: &str) -> Result<()> {
        let bytes = super::utf16_clipboard_bytes(text);
        let _clipboard = Clipboard::open()?;
        // SAFETY: 이 스레드가 바로 위에서 클립보드를 열었습니다.
        unsafe { EmptyClipboard() }.map_err(|e| os_err("EmptyClipboard", &e))?;
        put(u32::from(CF_UNICODETEXT.0), &bytes)?;
        Ok(())
    }

    /// 이름(`"PNG"` 등)으로 등록 클립보드 형식 번호를 얻습니다. 같은 이름이면
    /// 시스템 전체에서 같은 번호입니다.
    pub(crate) fn registered_format(name: PCWSTR) -> Result<u32> {
        // SAFETY: 호출자가 이 호출 동안 살아 있는 NUL 종료 문자열을 넘깁니다.
        let id = unsafe { RegisterClipboardFormatW(name) };
        if id == 0 {
            return Err(os_err(
                "RegisterClipboardFormatW",
                &windows::core::Error::from_thread(),
            ));
        }
        Ok(id)
    }

    /// 표식 형식 [`super::OWNED_FORMAT_NAME`]의 번호.
    pub(crate) fn owned_format() -> Result<u32> {
        let name = HSTRING::from(super::OWNED_FORMAT_NAME);
        // `name`은 이 호출 동안 살아 있는 NUL 종료 문자열입니다.
        registered_format(PCWSTR(name.as_ptr()))
    }

    /// 열린 클립보드. Drop에서 닫습니다.
    pub(crate) struct Clipboard;

    impl Clipboard {
        /// 클립보드를 엽니다. 다른 앱이 잡고 있으면 20ms 간격으로 10번까지 다시 시도합니다.
        pub(crate) fn open() -> Result<Self> {
            let mut last = None;
            for attempt in 0..OPEN_ATTEMPTS {
                if attempt > 0 {
                    std::thread::sleep(OPEN_RETRY_DELAY);
                }
                // SAFETY: 소유 창 없이 엽니다. 성공하면 Drop에서 CloseClipboard를 부릅니다.
                match unsafe { OpenClipboard(None) } {
                    Ok(()) => return Ok(Self),
                    Err(e) => last = Some(e),
                }
            }
            Err(match last {
                Some(e) => os_err("OpenClipboard", &e),
                None => PlatformError::Os("OpenClipboard 실패".into()),
            })
        }
    }

    impl Drop for Clipboard {
        fn drop(&mut self) {
            // SAFETY: `open`이 성공했을 때만 이 값이 존재하므로 짝이 맞습니다. 닫기 실패는 할 수 있는 게 없습니다.
            let _ = unsafe { CloseClipboard() };
        }
    }

    /// `bytes`를 GMEM_MOVEABLE 메모리에 복사해 `format`으로 올립니다.
    /// 성공하면 메모리 소유권은 시스템으로 넘어가고, 실패하면 여기서 해제합니다.
    pub(crate) fn put(format: u32, bytes: &[u8]) -> Result<()> {
        // SAFETY: 크기만 넘기는 할당이며 결과 핸들은 아래에서 소유권을 넘기거나 해제합니다.
        let mem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }
            .map_err(|e| os_err("GlobalAlloc", &e))?;

        // SAFETY: `mem`은 방금 할당한 유효한 이동 가능 메모리 핸들입니다.
        let ptr = unsafe { GlobalLock(mem) };
        if ptr.is_null() {
            let err = windows::core::Error::from_thread();
            // SAFETY: 아직 시스템에 넘기지 않은, 우리가 소유한 핸들입니다.
            let _ = unsafe { GlobalFree(Some(mem)) };
            return Err(os_err("GlobalLock", &err));
        }
        // SAFETY: `ptr`은 최소 `bytes.len()` 바이트짜리 잠긴 블록을 가리키고 `bytes`와 겹치지 않습니다.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len()) };
        // 잠금 횟수가 0이 되면 GlobalUnlock은 FALSE(+NO_ERROR)를 돌려주므로 결과를 무시합니다.
        // SAFETY: 위에서 한 번 잠근 핸들을 한 번 풉니다.
        let _ = unsafe { GlobalUnlock(mem) };

        // SAFETY: 클립보드는 열려 있고 비워져 있으며, `mem`은 GMEM_MOVEABLE로 할당한 잠기지 않은 핸들입니다.
        match unsafe { SetClipboardData(format, Some(HANDLE(mem.0))) } {
            Ok(_) => Ok(()),
            Err(e) => {
                // SAFETY: SetClipboardData가 실패하면 소유권이 넘어가지 않으므로 우리가 해제해야 합니다.
                let _ = unsafe { GlobalFree(Some(mem)) };
                Err(os_err("SetClipboardData", &e))
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    use crate::{PlatformError, Result};

    pub fn set_image(_png: &[u8], _width: u32, _height: u32, _rgba: &[u8]) -> Result<()> {
        Err(PlatformError::Unsupported)
    }

    pub fn set_file_drops(_paths: &[&Path]) -> Result<()> {
        Err(PlatformError::Unsupported)
    }

    pub fn set_text(_text: &str) -> Result<()> {
        Err(PlatformError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(b: &[u8], off: usize) -> u32 {
        u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
    }
    fn i32_at(b: &[u8], off: usize) -> i32 {
        i32::from_le_bytes(b[off..off + 4].try_into().unwrap())
    }
    fn u16_at(b: &[u8], off: usize) -> u16 {
        u16::from_le_bytes(b[off..off + 2].try_into().unwrap())
    }

    /// 2x2: 위 행 (빨강, 초록), 아래 행 (파랑, 반투명 흰색).
    fn sample() -> Vec<u8> {
        vec![
            255, 0, 0, 255, /**/ 0, 255, 0, 255, //
            0, 0, 255, 255, /**/ 255, 255, 255, 128,
        ]
    }

    #[test]
    fn header_fields() {
        let b = dibv5_bytes(2, 2, &sample()).unwrap();
        assert_eq!(b.len(), DIBV5_HEADER_LEN + 16);
        assert_eq!(u32_at(&b, 0), 124); // bV5Size
        assert_eq!(i32_at(&b, 4), 2); // width
        assert_eq!(i32_at(&b, 8), 2); // height > 0 → bottom-up
        assert_eq!(u16_at(&b, 12), 1); // planes
        assert_eq!(u16_at(&b, 14), 32); // bpp
        assert_eq!(u32_at(&b, 16), 3); // BI_BITFIELDS
        assert_eq!(u32_at(&b, 20), 16); // SizeImage
        assert_eq!(u32_at(&b, 32), 0); // ClrUsed
        assert_eq!(u32_at(&b, 40), 0x00FF_0000); // R
        assert_eq!(u32_at(&b, 44), 0x0000_FF00); // G
        assert_eq!(u32_at(&b, 48), 0x0000_00FF); // B
        assert_eq!(u32_at(&b, 52), 0xFF00_0000); // A
        assert_eq!(u32_at(&b, 56), 0x7352_4742); // LCS_sRGB
        assert_eq!(u32_at(&b, 108), 4); // Intent = LCS_GM_IMAGES
        assert_eq!(u32_at(&b, 112), 0); // ProfileData
        assert_eq!(u32_at(&b, 116), 0); // ProfileSize
    }

    #[test]
    fn rows_are_bottom_up_and_pixels_bgra_with_alpha() {
        let b = dibv5_bytes(2, 2, &sample()).unwrap();
        let px = &b[DIBV5_HEADER_LEN..];
        // 첫 행 = 원본의 아래 행: 파랑, 반투명 흰색
        assert_eq!(&px[0..4], &[255, 0, 0, 255]); // 파랑 → B=255
        assert_eq!(&px[4..8], &[255, 255, 255, 128]); // 알파 보존
        // 두 번째 행 = 원본의 위 행: 빨강, 초록
        assert_eq!(&px[8..12], &[0, 0, 255, 255]); // 빨강 → R은 세 번째 바이트
        assert_eq!(&px[12..16], &[0, 255, 0, 255]);
    }

    #[test]
    fn non_square_row_order() {
        // 3x2, 각 픽셀 R 값 = 행 번호 * 10 + 열 번호
        let rgba: Vec<u8> = (0..2u8)
            .flat_map(|y| (0..3u8).flat_map(move |x| [y * 10 + x, 0, 0, 255]))
            .collect();
        let b = dibv5_bytes(3, 2, &rgba).unwrap();
        let px = &b[DIBV5_HEADER_LEN..];
        let reds: Vec<u8> = px.as_chunks::<4>().0.iter().map(|p| p[2]).collect();
        assert_eq!(reds, vec![10, 11, 12, 0, 1, 2]);
    }

    #[test]
    fn length_mismatch_is_invalid_input() {
        assert!(matches!(
            dibv5_bytes(2, 2, &[0; 15]),
            Err(PlatformError::InvalidInput(_))
        ));
        assert!(matches!(
            dibv5_bytes(2, 2, &[0; 17]),
            Err(PlatformError::InvalidInput(_))
        ));
    }

    #[test]
    fn zero_or_huge_size_is_invalid_input() {
        assert!(matches!(
            dibv5_bytes(0, 2, &[]),
            Err(PlatformError::InvalidInput(_))
        ));
        assert!(matches!(
            dibv5_bytes(2, 0, &[]),
            Err(PlatformError::InvalidInput(_))
        ));
        assert!(matches!(
            dibv5_bytes(u32::MAX, 1, &[]),
            Err(PlatformError::InvalidInput(_))
        ));
        assert!(matches!(
            dibv5_bytes(65_536, 65_536, &[]),
            Err(PlatformError::InvalidInput(_))
        ));
    }

    #[cfg(not(windows))]
    #[test]
    fn set_image_is_unsupported_off_windows() {
        assert!(matches!(
            set_image(&[1], 1, 1, &[0; 4]),
            Err(PlatformError::Unsupported)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn set_image_rejects_bad_input_without_touching_the_clipboard() {
        assert!(matches!(
            set_image(&[], 1, 1, &[0; 4]),
            Err(PlatformError::InvalidInput(_))
        ));
        assert!(matches!(
            set_image(&[1], 2, 2, &[0; 4]),
            Err(PlatformError::InvalidInput(_))
        ));
    }

    #[test]
    fn dropfiles_bytes_encodes_header_and_double_nul_utf16_path() {
        assert!(matches!(
            dropfiles_bytes(Path::new("relative.png")),
            Err(PlatformError::InvalidInput(_))
        ));
        #[cfg(windows)]
        let sample_path = Path::new(r"C:\shots\a.webp");
        #[cfg(not(windows))]
        let sample_path = Path::new("/shots/a.webp");

        let b = dropfiles_bytes(sample_path).unwrap();
        #[cfg(windows)]
        assert_eq!(
            std::mem::size_of::<windows::Win32::UI::Shell::DROPFILES>(),
            DROPFILES_HEADER_LEN
        );
        assert_eq!(u32_at(&b, 0), DROPFILES_HEADER_LEN as u32);
        assert_eq!(u32_at(&b, 16), 1); // fWide
        let units: Vec<u16> = b[DROPFILES_HEADER_LEN..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        let expected_str = sample_path.to_string_lossy();
        let mut expected: Vec<u16> = expected_str.encode_utf16().collect();
        expected.push(0);
        expected.push(0);
        assert_eq!(units, expected);
    }

    #[test]
    fn utf16_clipboard_bytes_encodes_korean_ascii_and_nul() {
        assert_eq!(utf16_clipboard_bytes(""), vec![0, 0]);
        let bytes = utf16_clipboard_bytes("가A\nB");
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        assert_eq!(
            units,
            vec!['가' as u16, 'A' as u16, '\n' as u16, 'B' as u16, 0]
        );
    }

    /// 실제 시스템 클립보드를 덮어쓰므로 기본으로는 돌리지 않습니다. 직접 돌리려면:
    /// `cargo test -p catchup-platform-win -- --ignored clipboard`
    #[cfg(windows)]
    #[test]
    #[ignore = "시스템 클립보드를 덮어씁니다"]
    fn set_image_round_trips_png_and_dibv5() {
        use windows::Win32::Foundation::HGLOBAL;
        use windows::Win32::System::DataExchange::GetClipboardData;
        use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
        use windows::Win32::System::Ole::CF_DIBV5;

        // 내용 확인용이므로 진짜 PNG일 필요는 없습니다.
        let png: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
        let rgba = sample();
        set_image(&png, 2, 2, &rgba).unwrap();

        let read = |format: u32| -> Vec<u8> {
            let _cb = imp::Clipboard::open().unwrap();
            unsafe {
                let h = GetClipboardData(format).unwrap();
                let mem = HGLOBAL(h.0);
                let size = GlobalSize(mem);
                let ptr = GlobalLock(mem).cast::<u8>();
                assert!(!ptr.is_null());
                let v = std::slice::from_raw_parts(ptr, size).to_vec();
                let _ = GlobalUnlock(mem);
                v
            }
        };

        let got_png = read(imp::registered_format(windows::core::w!("PNG")).unwrap());
        // GlobalSize는 할당 단위로 올림될 수 있으므로 앞부분을 비교합니다.
        assert!(got_png.len() >= png.len());
        assert_eq!(&got_png[..png.len()], &png[..]);

        let dib = dibv5_bytes(2, 2, &rgba).unwrap();
        let got_dib = read(u32::from(CF_DIBV5.0));
        assert!(got_dib.len() >= dib.len());
        assert_eq!(&got_dib[..dib.len()], &dib[..]);
    }
}
