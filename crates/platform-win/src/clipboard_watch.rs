//! 클립보드 이미지 감시(M6 클립보드 캡처).
//!
//! [`watch`]는 전용 스레드에 메시지 전용 창을 만들고 `AddClipboardFormatListener`로 클립보드 변경 알림
//! (`WM_CLIPBOARDUPDATE`)을 받습니다. 폴링하지 않습니다. 변경마다:
//!
//! 1. `GetClipboardSequenceNumber`로 같은 변경을 한 번만 처리합니다(앱이 한 번 복사에 알림을 여러 번 보냄).
//! 2. 이미지 형식(`CF_DIBV5`, 없으면 `CF_DIB`)이 없으면 클립보드를 열지 않고 넘어갑니다.
//! 3. 다음 경우는 건너뜁니다.
//!    - Catchup이 직접 올린 내용([`crate::clipboard::OWNED_FORMAT_NAME`] 표식).
//!    - 앱이 "기록하지 말라"고 표시한 내용: `ExcludeClipboardContentFromMonitorProcessing`,
//!      `Clipboard Viewer Ignore` 형식이 있거나, `CanIncludeInClipboardHistory` 값이 0(암호 관리자 등).
//! 4. DIB를 복사해 클립보드를 바로 닫고, [`decode_dib`]로 RGBA8로 바꿔 콜백에 넘깁니다. 지원하지 않는
//!    형식이면 조용히 넘어갑니다.
//!
//! 다른 앱이 클립보드를 잡고 있으면 짧게 몇 번 다시 시도하고, 그래도 안 되면 그 변경은 포기합니다.
//! 로그에는 클립보드 내용을 남기지 않습니다.

use std::fmt;

use crate::{PlatformError, Result};

/// 클립보드에서 읽은 이미지. 픽셀은 위에서 아래로, 행 사이 패딩 없는 RGBA8(곱하지 않은 알파)입니다.
#[derive(Clone, PartialEq, Eq)]
pub struct ClipboardImage {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` 바이트.
    pub rgba: Vec<u8>,
}

/// 픽셀 내용은 개인정보일 수 있어서 크기만 보여 줍니다.
impl fmt::Debug for ClipboardImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClipboardImage")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("rgba_len", &self.rgba.len())
            .finish()
    }
}

/// 클립보드에 새 이미지가 올라올 때마다 `on_image`를 부릅니다.
///
/// 시작 시점에 이미 있던 내용은 보내지 않고, 그 뒤의 변경만 보냅니다. Catchup이 [`crate::clipboard::set_image`]로
/// 올린 내용과 암호 관리자처럼 기록 제외를 표시한 내용은 건너뜁니다(모듈 문서 참고).
///
/// `on_image`는 감시 전용 스레드에서 불리므로 오래 걸리는 일(인코딩, 저장)은 다른 스레드로 넘기세요.
/// 패닉하면 그 호출만 버리고 감시는 계속됩니다. 돌려받은 [`ClipboardWatchGuard`]를 드롭하면 감시가 멈춥니다.
/// Windows가 아니면 [`PlatformError::Unsupported`]를 돌려줍니다.
pub fn watch(
    on_image: Box<dyn Fn(ClipboardImage) + Send + 'static>,
) -> Result<ClipboardWatchGuard> {
    imp::watch(on_image).map(|inner| ClipboardWatchGuard { _inner: inner })
}

/// [`watch`]의 감시 핸들. 드롭하면 리스너를 해제하고 전용 스레드를 정리합니다.
#[derive(Debug)]
pub struct ClipboardWatchGuard {
    /// 드롭될 때 스레드를 멈추려고만 들고 있습니다.
    _inner: imp::Watch,
}

const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;
const BI_ALPHABITFIELDS: u32 = 6;
/// `BITMAPINFOHEADER`의 크기. 이보다 큰 헤더(V2 52, V3 56, V4 108, V5 124)는 헤더 안에 색 마스크가 있습니다.
const INFO_HEADER_LEN: usize = 40;

/// 클립보드 DIB(`CF_DIB`/`CF_DIBV5` 데이터: 헤더 + 선택적 색 마스크/색 표 + 픽셀)를 RGBA8로 바꿉니다.
///
/// - 헤더: `BITMAPINFOHEADER`(40), V2(52), V3(56), `BITMAPV4HEADER`(108), `BITMAPV5HEADER`(124).
/// - 높이가 양수면 bottom-up, 음수면 top-down.
/// - 24bpp `BI_RGB`(행은 4바이트 단위로 패딩), 32bpp `BI_RGB`/`BI_BITFIELDS`/`BI_ALPHABITFIELDS`.
///   40바이트 헤더의 `BI_BITFIELDS`는 헤더 뒤의 마스크 3개(`BI_ALPHABITFIELDS`는 4개)를 읽습니다.
/// - 32bpp의 알파: 알파 마스크가 없거나(`BI_RGB`는 네 번째 바이트를 알파로 봄) 모든 픽셀의 알파가 0이면
///   불투명(255)으로 봅니다. 알파는 곱하지 않은 값으로 봅니다.
/// - `biClrUsed`만큼의 색 표는 건너뜁니다. 버퍼 끝의 남는 바이트(할당 단위 올림, ICC 프로필)는 무시합니다.
///
/// 그 밖의 형식(8bpp 이하 팔레트, 16bpp, RLE, JPEG/PNG 압축)이나 잘린 버퍼는 [`PlatformError::InvalidInput`].
pub fn decode_dib(dib: &[u8]) -> Result<ClipboardImage> {
    let header_len = read_u32(dib, 0)? as usize;
    if !matches!(header_len, 40 | 52 | 56 | 108 | 124) {
        return Err(PlatformError::InvalidInput("지원하지 않는 DIB 헤더입니다"));
    }
    if dib.len() < header_len {
        return Err(PlatformError::InvalidInput("DIB가 잘렸습니다"));
    }
    let width = read_i32(dib, 4)?;
    let height = read_i32(dib, 8)?;
    let bit_count = read_u16(dib, 14)?;
    let compression = read_u32(dib, 16)?;
    let clr_used = read_u32(dib, 32)?;

    if width <= 0 || height == 0 || height == i32::MIN {
        return Err(PlatformError::InvalidInput("DIB 크기가 잘못됐습니다"));
    }
    let top_down = height < 0;
    let w = width.unsigned_abs() as usize;
    let h = height.unsigned_abs() as usize;

    // (R, G, B, A) 마스크와 헤더 뒤에 붙은 마스크 바이트 수.
    let (masks, mask_bytes) = match (compression, bit_count) {
        (BI_RGB, 24) => ([0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0], 0),
        (BI_RGB, 32) => ([0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000], 0),
        (BI_BITFIELDS | BI_ALPHABITFIELDS, 32) if header_len == INFO_HEADER_LEN => {
            let count = if compression == BI_ALPHABITFIELDS {
                4
            } else {
                3
            };
            let mut m = [0u32; 4];
            for (i, slot) in m.iter_mut().take(count).enumerate() {
                *slot = read_u32(dib, header_len + i * 4)?;
            }
            (m, count * 4)
        }
        (BI_BITFIELDS | BI_ALPHABITFIELDS, 32) => {
            let alpha = if header_len >= 56 {
                read_u32(dib, 52)?
            } else {
                0
            };
            (
                [
                    read_u32(dib, 40)?,
                    read_u32(dib, 44)?,
                    read_u32(dib, 48)?,
                    alpha,
                ],
                0,
            )
        }
        _ => return Err(PlatformError::InvalidInput("지원하지 않는 DIB 형식입니다")),
    };

    let too_big = || PlatformError::InvalidInput("DIB가 너무 큽니다");
    let bytes_per_px = usize::from(bit_count / 8);
    let stride = w
        .checked_mul(usize::from(bit_count))
        .and_then(|bits| bits.checked_add(31))
        .map(|bits| bits / 32 * 4)
        .ok_or_else(too_big)?;
    let pixel_offset = (clr_used as usize)
        .checked_mul(4)
        .and_then(|table| table.checked_add(header_len + mask_bytes))
        .ok_or_else(too_big)?;
    let pixels_end = stride
        .checked_mul(h)
        .and_then(|len| len.checked_add(pixel_offset))
        .ok_or_else(too_big)?;
    if dib.len() < pixels_end {
        return Err(PlatformError::InvalidInput("DIB가 잘렸습니다"));
    }
    let pixels = &dib[pixel_offset..pixels_end];
    let width_u32 = u32::try_from(w).map_err(|_| too_big())?;
    let height_u32 = u32::try_from(h).map_err(|_| too_big())?;

    let mut rgba = Vec::with_capacity(
        w.checked_mul(h)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(too_big)?,
    );
    let [r_mask, g_mask, b_mask, a_mask] = masks;
    let mut any_alpha = false;
    for y in 0..h {
        let src_row = if top_down { y } else { h - 1 - y };
        let row = &pixels[src_row * stride..src_row * stride + w * bytes_per_px];
        if bit_count == 24 {
            for &[b, g, r] in row.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        } else {
            for &px in row.as_chunks::<4>().0 {
                let v = u32::from_le_bytes(px);
                let a = if a_mask == 0 { 255 } else { channel(v, a_mask) };
                any_alpha |= a != 0;
                rgba.extend_from_slice(&[
                    channel(v, r_mask),
                    channel(v, g_mask),
                    channel(v, b_mask),
                    a,
                ]);
            }
        }
    }
    // 알파를 쓰지 않는 앱은 그 바이트를 0으로 채웁니다. 전부 0이면 투명 이미지가 아니라 불투명으로 봅니다.
    if bit_count == 32 && a_mask != 0 && !any_alpha {
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
    }
    Ok(ClipboardImage {
        width: width_u32,
        height: height_u32,
        rgba,
    })
}

/// `mask`가 가리키는 비트를 꺼내 0–255로 맞춥니다. 마스크가 0이면 0.
fn channel(value: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max = u64::from(mask >> shift);
    let v = u64::from((value & mask) >> shift);
    if max == 255 {
        v as u8
    } else {
        ((v * 255 + max / 2) / max) as u8
    }
}

fn read_bytes<const N: usize>(b: &[u8], off: usize) -> Result<[u8; N]> {
    b.get(off..off + N)
        .and_then(|s| s.try_into().ok())
        .ok_or(PlatformError::InvalidInput("DIB가 잘렸습니다"))
}
fn read_u32(b: &[u8], off: usize) -> Result<u32> {
    read_bytes(b, off).map(u32::from_le_bytes)
}
fn read_i32(b: &[u8], off: usize) -> Result<i32> {
    read_bytes(b, off).map(i32::from_le_bytes)
}
fn read_u16(b: &[u8], off: usize) -> Result<u16> {
    read_bytes(b, off).map(u16::from_le_bytes)
}

/// 클립보드에 붙은 표식만 보고 이 변경을 건너뛸지 정합니다.
///
/// - `owned`: Catchup 표식이 있음.
/// - `excluded`: `ExcludeClipboardContentFromMonitorProcessing` 또는 `Clipboard Viewer Ignore`가 있음.
/// - `history`: `CanIncludeInClipboardHistory`의 DWORD 값(형식이 없으면 `None`). 0이면 기록 금지.
#[cfg_attr(not(windows), allow(dead_code))]
fn should_skip(owned: bool, excluded: bool, history: Option<u32>) -> bool {
    owned || excluded || history == Some(0)
}

#[cfg(windows)]
mod imp {
    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use windows::Win32::Foundation::{HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::DataExchange::{
        AddClipboardFormatListener, GetClipboardData, GetClipboardSequenceNumber,
        IsClipboardFormatAvailable, RemoveClipboardFormatListener,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5};
    use windows::Win32::UI::WindowsAndMessaging::WM_CLIPBOARDUPDATE;
    use windows::core::w;

    use super::ClipboardImage;
    use crate::clipboard::imp::{Clipboard, owned_format, registered_format};
    use crate::msg_window::{self, Handler, MessageThread};
    use crate::{PlatformError, Result, os_err};

    /// 이보다 큰 클립보드 데이터는 읽지 않습니다(약 8K x 8K 32bpp).
    const MAX_DIB_BYTES: usize = 256 * 1024 * 1024;

    pub type Watch = MessageThread;

    /// 건너뛰기 판단에 쓰는 등록 형식 번호들. 등록에 실패한 형식은 `None`(그 검사만 빠짐).
    struct Formats {
        owned: u32,
        exclude: Option<u32>,
        viewer_ignore: Option<u32>,
        history: Option<u32>,
    }

    struct WatchHandler {
        on_image: Box<dyn Fn(ClipboardImage) + Send>,
        formats: Formats,
        /// 마지막으로 처리한 클립보드 순번.
        last_seq: Cell<u32>,
    }

    impl Handler for WatchHandler {
        fn handle(&self, _hwnd: HWND, msg: u32, _: WPARAM, _: LPARAM) -> Option<LRESULT> {
            if msg != WM_CLIPBOARDUPDATE {
                return None;
            }
            self.on_update();
            Some(LRESULT(0))
        }

        fn teardown(&self, hwnd: HWND) {
            // SAFETY: setup에서 이 창으로 등록한 리스너를 같은 스레드에서 해제합니다.
            let _ = unsafe { RemoveClipboardFormatListener(hwnd) };
        }
    }

    impl WatchHandler {
        fn on_update(&self) {
            // SAFETY: 인자가 없는 단순 조회입니다.
            if unsafe { GetClipboardSequenceNumber() } == self.last_seq.get() {
                return;
            }
            let Some(format) = image_format() else {
                return;
            };
            let dib = match self.read_dib(format) {
                Ok(Some(dib)) => dib,
                Ok(None) => return,
                Err(err) => {
                    tracing::debug!(error = %err, "클립보드를 읽지 못해 이번 변경을 건너뜁니다");
                    return;
                }
            };
            match super::decode_dib(&dib) {
                Ok(image) => {
                    // 창 프로시저(extern "system") 밖으로 패닉이 풀려 나가면 프로세스가 중단되므로 여기서 막습니다.
                    let _ = catch_unwind(AssertUnwindSafe(|| (self.on_image)(image)));
                }
                Err(err) => {
                    tracing::debug!(error = %err, "지원하지 않는 클립보드 이미지라 건너뜁니다")
                }
            }
        }

        /// 클립보드를 열고, 아직 처리하지 않은 변경이며 건너뛸 대상이 아니면 DIB 바이트를 복사해 옵니다.
        fn read_dib(&self, format: u32) -> Result<Option<Vec<u8>>> {
            let _clipboard = Clipboard::open()?;
            // 열려 있는 동안은 내용이 바뀌지 않으므로 여기서 읽은 순번이 지금 읽는 내용의 순번입니다.
            // SAFETY: 인자가 없는 단순 조회입니다.
            let seq = unsafe { GetClipboardSequenceNumber() };
            if seq == self.last_seq.get() {
                return Ok(None);
            }
            self.last_seq.set(seq);

            let f = &self.formats;
            let excluded = [f.exclude, f.viewer_ignore]
                .into_iter()
                .flatten()
                .any(available);
            let history = f.history.filter(|&h| available(h)).and_then(read_dword);
            if super::should_skip(available(f.owned), excluded, history) {
                return Ok(None);
            }
            // 확인 뒤에 형식이 사라졌을 수 있으니 다시 봅니다(열기 전에 고른 형식).
            if !available(format) {
                return Ok(None);
            }
            read_global(format).map(Some)
        }
    }

    /// 지금 클립보드에 있는 이미지 형식. `CF_DIBV5`를 먼저, 없으면 `CF_DIB`.
    fn image_format() -> Option<u32> {
        [u32::from(CF_DIBV5.0), u32::from(CF_DIB.0)]
            .into_iter()
            .find(|&f| available(f))
    }

    fn available(format: u32) -> bool {
        // SAFETY: 형식 번호만 넘기는 조회입니다. 클립보드를 열지 않아도 됩니다.
        unsafe { IsClipboardFormatAvailable(format) }.is_ok()
    }

    /// 열린 클립보드에서 `format` 데이터를 복사합니다. [`MAX_DIB_BYTES`]보다 크면 에러.
    fn read_global(format: u32) -> Result<Vec<u8>> {
        // SAFETY: 이 스레드가 클립보드를 열고 있습니다. 반환 핸들은 시스템 소유라 해제하지 않습니다.
        let handle =
            unsafe { GetClipboardData(format) }.map_err(|e| os_err("GetClipboardData", &e))?;
        let mem = HGLOBAL(handle.0);
        // SAFETY: 클립보드가 열려 있는 동안 유효한 전역 메모리 핸들입니다.
        let size = unsafe { GlobalSize(mem) };
        if size == 0 {
            return Err(PlatformError::Os("클립보드 데이터가 비어 있습니다".into()));
        }
        if size > MAX_DIB_BYTES {
            return Err(PlatformError::InvalidInput("클립보드 이미지가 너무 큽니다"));
        }
        // SAFETY: 위와 같은 핸들을 잠급니다. 아래에서 한 번 풉니다.
        let ptr = unsafe { GlobalLock(mem) };
        if ptr.is_null() {
            return Err(os_err("GlobalLock", &windows::core::Error::from_thread()));
        }
        // SAFETY: `ptr`은 `size` 바이트짜리 잠긴 블록을 가리키며 복사하는 동안 잠겨 있습니다.
        let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), size) }.to_vec();
        // SAFETY: 위에서 한 번 잠근 핸들을 한 번 풉니다. 잠금 횟수가 0이 되면 FALSE라 결과는 무시합니다.
        let _ = unsafe { GlobalUnlock(mem) };
        Ok(bytes)
    }

    /// 열린 클립보드에서 `format`의 앞 4바이트를 DWORD로 읽습니다. 읽을 수 없으면 `None`.
    fn read_dword(format: u32) -> Option<u32> {
        let bytes = read_global(format).ok()?;
        bytes.first_chunk::<4>().map(|b| u32::from_le_bytes(*b))
    }

    pub fn watch(on_image: Box<dyn Fn(ClipboardImage) + Send + 'static>) -> Result<Watch> {
        let formats = Formats {
            owned: owned_format()?,
            exclude: registered_format(w!("ExcludeClipboardContentFromMonitorProcessing")).ok(),
            viewer_ignore: registered_format(w!("Clipboard Viewer Ignore")).ok(),
            history: registered_format(w!("CanIncludeInClipboardHistory")).ok(),
        };
        msg_window::spawn(
            "catchup-clipboard-watch",
            w!("CatchupClipboardWatch"),
            move |hwnd| {
                // SAFETY: `hwnd`는 이 스레드가 만든 살아 있는 창이고, 리스너는 teardown에서 해제합니다.
                unsafe { AddClipboardFormatListener(hwnd) }
                    .map_err(|e| os_err("AddClipboardFormatListener", &e))?;
                Ok(WatchHandler {
                    on_image,
                    formats,
                    // 시작할 때 이미 있던 내용은 보내지 않습니다.
                    // SAFETY: 인자가 없는 단순 조회입니다.
                    last_seq: Cell::new(unsafe { GetClipboardSequenceNumber() }),
                })
            },
        )
    }
}

#[cfg(not(windows))]
mod imp {
    use super::ClipboardImage;
    use crate::{PlatformError, Result};

    #[derive(Debug)]
    pub struct Watch;

    pub fn watch(on_image: Box<dyn Fn(ClipboardImage) + Send + 'static>) -> Result<Watch> {
        let _ = on_image;
        Err(PlatformError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::dibv5_bytes;

    /// 3x2: 위 행 (빨강, 초록, 파랑), 아래 행 (흰색, 검정, 회색 반투명).
    fn sample() -> Vec<u8> {
        vec![
            255, 0, 0, 255, /**/ 0, 255, 0, 255, /**/ 0, 0, 255, 255, //
            255, 255, 255, 255, /**/ 0, 0, 0, 255, /**/ 128, 128, 128, 64,
        ]
    }

    /// 40바이트 `BITMAPINFOHEADER`.
    fn info_header(width: i32, height: i32, bpp: u16, compression: u32) -> Vec<u8> {
        let mut h = Vec::with_capacity(40);
        h.extend_from_slice(&40u32.to_le_bytes());
        h.extend_from_slice(&width.to_le_bytes());
        h.extend_from_slice(&height.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&bpp.to_le_bytes());
        h.extend_from_slice(&compression.to_le_bytes());
        h.extend_from_slice(&[0u8; 20]); // SizeImage, XPels, YPels, ClrUsed, ClrImportant
        assert_eq!(h.len(), 40);
        h
    }

    /// RGBA를 지정한 bpp(24/32)와 행 순서의 픽셀 바이트로 만듭니다. 32bpp 알파는 `alpha`가 결정합니다.
    fn pixels(
        width: usize,
        rgba: &[u8],
        bpp: usize,
        top_down: bool,
        alpha: impl Fn(u8) -> u8,
    ) -> Vec<u8> {
        let stride = (width * bpp).div_ceil(32) * 4;
        let rows: Vec<&[u8]> = rgba.chunks(width * 4).collect();
        let ordered: Vec<&[u8]> = if top_down {
            rows
        } else {
            rows.into_iter().rev().collect()
        };
        let mut out = Vec::new();
        for row in ordered {
            let start = out.len();
            for &[r, g, b, a] in row.as_chunks::<4>().0 {
                out.extend_from_slice(&[b, g, r]);
                if bpp == 32 {
                    out.push(alpha(a));
                }
            }
            out.resize(start + stride, 0xEE); // 패딩은 쓰레기 값이어도 무시돼야 합니다.
        }
        out
    }

    fn opaque(rgba: &[u8]) -> Vec<u8> {
        let mut v = rgba.to_vec();
        for px in v.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        v
    }

    #[test]
    fn round_trips_dibv5_from_clipboard_module() {
        let rgba = sample();
        let dib = dibv5_bytes(3, 2, &rgba).unwrap();
        let img = decode_dib(&dib).unwrap();
        assert_eq!((img.width, img.height), (3, 2));
        assert_eq!(img.rgba, rgba);
    }

    #[test]
    fn trailing_bytes_are_ignored() {
        let rgba = sample();
        let mut dib = dibv5_bytes(3, 2, &rgba).unwrap();
        dib.extend_from_slice(&[0xAB; 13]); // GlobalSize 올림
        assert_eq!(decode_dib(&dib).unwrap().rgba, rgba);
    }

    #[test]
    fn decodes_24bit_bottom_up_with_row_padding() {
        // 폭 3 × 3바이트 = 9바이트 → 12바이트로 패딩.
        let rgba = sample();
        let mut dib = info_header(3, 2, 24, BI_RGB);
        dib.extend(pixels(3, &rgba, 24, false, |a| a));
        assert_eq!(dib.len(), 40 + 2 * 12);
        let img = decode_dib(&dib).unwrap();
        assert_eq!(img.rgba, opaque(&rgba));
    }

    #[test]
    fn decodes_24bit_top_down() {
        let rgba = sample();
        let mut dib = info_header(3, -2, 24, BI_RGB);
        dib.extend(pixels(3, &rgba, 24, true, |a| a));
        let img = decode_dib(&dib).unwrap();
        assert_eq!((img.width, img.height), (3, 2));
        assert_eq!(img.rgba, opaque(&rgba));
    }

    #[test]
    fn decodes_32bit_rgb_with_alpha_byte() {
        let rgba = sample();
        let mut dib = info_header(3, 2, 32, BI_RGB);
        dib.extend(pixels(3, &rgba, 32, false, |a| a));
        assert_eq!(decode_dib(&dib).unwrap().rgba, rgba);
    }

    #[test]
    fn all_zero_alpha_is_opaque() {
        let rgba = sample();
        let mut dib = info_header(3, -2, 32, BI_RGB);
        dib.extend(pixels(3, &rgba, 32, true, |_| 0));
        assert_eq!(decode_dib(&dib).unwrap().rgba, opaque(&rgba));

        // V5 헤더에 알파 마스크가 있어도 알파가 모두 0이면 불투명.
        let transparent: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[r, g, b, _]| [r, g, b, 0])
            .collect();
        let dib = dibv5_bytes(3, 2, &transparent).unwrap();
        assert_eq!(decode_dib(&dib).unwrap().rgba, opaque(&rgba));
    }

    #[test]
    fn bitfields_after_info_header_without_alpha_mask() {
        let rgba = sample();
        let mut dib = info_header(3, 2, 32, BI_BITFIELDS);
        for m in [0x00FF_0000u32, 0x0000_FF00, 0x0000_00FF] {
            dib.extend_from_slice(&m.to_le_bytes());
        }
        // 마스크가 없으니 네 번째 바이트(여기서는 알파 값)는 무시되고 불투명이어야 합니다.
        dib.extend(pixels(3, &rgba, 32, false, |a| a));
        assert_eq!(decode_dib(&dib).unwrap().rgba, opaque(&rgba));
    }

    #[test]
    fn bitfields_with_swapped_masks() {
        // RGBA 순서(메모리 R, G, B, A) 마스크. pixels()는 B, G, R, A로 쓰므로 R↔B가 바뀌어 읽혀야 합니다.
        let rgba = sample();
        let mut dib = info_header(3, -2, 32, BI_ALPHABITFIELDS);
        for m in [0x0000_00FFu32, 0x0000_FF00, 0x00FF_0000, 0xFF00_0000] {
            dib.extend_from_slice(&m.to_le_bytes());
        }
        dib.extend(pixels(3, &rgba, 32, true, |a| a));
        let swapped: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[r, g, b, a]| [b, g, r, a])
            .collect();
        assert_eq!(decode_dib(&dib).unwrap().rgba, swapped);
    }

    #[test]
    fn skips_color_table_entries() {
        let rgba = sample();
        let mut dib = info_header(3, 2, 24, BI_RGB);
        dib[32..36].copy_from_slice(&2u32.to_le_bytes()); // biClrUsed = 2
        dib.extend_from_slice(&[0x11; 8]);
        dib.extend(pixels(3, &rgba, 24, false, |a| a));
        assert_eq!(decode_dib(&dib).unwrap().rgba, opaque(&rgba));
    }

    #[test]
    fn channel_scales_narrow_masks() {
        assert_eq!(channel(0b11111, 0b11111), 255);
        assert_eq!(channel(0, 0b11111), 0);
        assert_eq!(channel(0b1111_0000_0000, 0b1111_0000_0000), 255);
        assert_eq!(channel(0x3FF << 20, 0x3FF << 20), 255); // 10비트
        assert_eq!(channel(0xFFFF_FFFF, 0), 0);
    }

    #[test]
    fn rejects_unsupported_or_broken_dibs() {
        let rgba = sample();
        let good = dibv5_bytes(3, 2, &rgba).unwrap();

        let truncated = &good[..good.len() - 1];
        let mut bad_header = good.clone();
        bad_header[0..4].copy_from_slice(&12u32.to_le_bytes()); // BITMAPCOREHEADER
        let mut paletted = info_header(3, 2, 8, BI_RGB);
        paletted.extend_from_slice(&[0; 1024 + 8]);
        let mut sixteen = info_header(2, 2, 16, BI_BITFIELDS);
        sixteen.extend_from_slice(&[0; 12 + 8]);
        let mut jpeg = info_header(2, 2, 0, 4);
        jpeg.extend_from_slice(&[0; 32]);
        let zero_width = info_header(0, 2, 24, BI_RGB);
        let zero_height = info_header(2, 0, 24, BI_RGB);
        let mut huge = info_header(i32::MAX, i32::MAX, 32, BI_RGB);
        huge.extend_from_slice(&[0; 64]);

        for (name, dib) in [
            ("empty", &[][..]),
            ("header only", &good[..20]),
            ("truncated pixels", truncated),
            ("core header", &bad_header),
            ("8bpp", &paletted),
            ("16bpp", &sixteen),
            ("jpeg", &jpeg),
            ("zero width", &zero_width),
            ("zero height", &zero_height),
            ("huge", &huge),
        ] {
            assert!(
                matches!(decode_dib(dib), Err(PlatformError::InvalidInput(_))),
                "{name}"
            );
        }
    }

    #[test]
    fn debug_does_not_print_pixels() {
        let img = ClipboardImage {
            width: 1,
            height: 1,
            rgba: vec![12, 34, 56, 78],
        };
        let text = format!("{img:?}");
        assert!(text.contains("rgba_len: 4"), "{text}");
        assert!(!text.contains("34"), "{text}");
    }

    #[test]
    fn skip_rules() {
        assert!(!should_skip(false, false, None));
        assert!(!should_skip(false, false, Some(1)));
        assert!(should_skip(true, false, None));
        assert!(should_skip(false, true, Some(1)));
        assert!(should_skip(false, false, Some(0)));
    }

    #[cfg(not(windows))]
    #[test]
    fn watch_is_unsupported_off_windows() {
        assert!(matches!(
            watch(Box::new(|_| {})),
            Err(PlatformError::Unsupported)
        ));
    }

    #[cfg(windows)]
    mod on_windows {
        use std::sync::mpsc;
        use std::time::Duration;

        use super::super::*;

        /// 리스너 등록과 해제만 하고 클립보드 내용은 건드리지 않습니다.
        #[test]
        fn watch_starts_and_drops_cleanly() {
            let (tx, rx) = mpsc::channel::<ClipboardImage>();
            let guard = watch(Box::new(move |img| {
                let _ = tx.send(img);
            }))
            .expect("watch가 시작돼야 합니다");
            drop(guard);
            // 드롭 뒤에는 콜백(과 그 안의 Sender)이 정리돼 채널이 끊겨야 합니다.
            assert!(matches!(
                rx.recv_timeout(Duration::from_secs(5)),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ));

            let again = watch(Box::new(|_| {})).expect("클래스가 등록된 뒤에도 다시 시작");
            std::thread::spawn(move || drop(again))
                .join()
                .expect("다른 스레드에서 드롭");
        }

        /// 시스템 클립보드를 덮어쓰므로 기본으로는 돌리지 않습니다. 직접 돌리려면(다른 클립보드 테스트와
        /// 겹치지 않게 한 스레드로):
        /// `cargo test -p catchup-platform-win -- --ignored --test-threads=1 clipboard`
        #[test]
        #[ignore = "시스템 클립보드를 덮어씁니다"]
        fn clipboard_watch_skips_own_writes_and_private_content_but_sees_others() {
            let (tx, rx) = mpsc::channel::<ClipboardImage>();
            let _guard = watch(Box::new(move |img| {
                let _ = tx.send(img);
            }))
            .expect("watch");
            let rgba = vec![
                255, 0, 0, 255, /**/ 0, 255, 0, 128, //
                0, 0, 255, 255, /**/ 255, 255, 255, 0,
            ];
            let quiet = Duration::from_millis(700);

            // 1) Catchup이 올린 이미지(표식 있음)는 건너뜁니다.
            crate::clipboard::set_image(&[1, 2, 3], 2, 2, &rgba).expect("set_image");
            assert!(
                rx.recv_timeout(quiet).is_err(),
                "표식이 있는 이미지는 캡처하면 안 됩니다"
            );

            // 2) 기록 제외 표시가 있는 이미지도 건너뜁니다.
            let dib = crate::clipboard::dibv5_bytes(2, 2, &rgba).unwrap();
            put_raw(
                &dib,
                Some(w("ExcludeClipboardContentFromMonitorProcessing")),
            );
            assert!(
                rx.recv_timeout(quiet).is_err(),
                "기록 제외 이미지를 캡처했습니다"
            );

            // 3) 다른 앱이 올린 평범한 이미지는 한 번만 받습니다.
            put_raw(&dib, None);
            let img = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("다른 앱의 이미지는 받아야 합니다");
            assert_eq!((img.width, img.height), (2, 2));
            assert_eq!(img.rgba, rgba);
            assert!(
                rx.recv_timeout(quiet).is_err(),
                "같은 복사를 두 번 보냈습니다"
            );
        }

        fn w(name: &str) -> windows::core::HSTRING {
            windows::core::HSTRING::from(name)
        }

        /// 표식 없이 `CF_DIBV5`(와 선택적인 빈 형식 하나)를 올립니다. 다른 앱의 복사를 흉내 냅니다.
        fn put_raw(dib: &[u8], extra: Option<windows::core::HSTRING>) {
            use windows::Win32::System::DataExchange::EmptyClipboard;
            use windows::Win32::System::Ole::CF_DIBV5;

            use crate::clipboard::imp::{Clipboard, put, registered_format};

            let _cb = Clipboard::open().unwrap();
            unsafe { EmptyClipboard() }.unwrap();
            put(u32::from(CF_DIBV5.0), dib).unwrap();
            if let Some(name) = extra {
                let format = registered_format(windows::core::PCWSTR(name.as_ptr())).unwrap();
                put(format, &[0]).unwrap();
            }
        }
    }
}
