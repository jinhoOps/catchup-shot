//! 화면 한 장 찍기: 마우스가 있는 모니터를 통째로 RGBA로 가져옵니다(영역 캡처의 배경).

use crate::Result;

/// 모니터 하나를 찍은 결과. 좌표와 크기는 모두 물리 픽셀입니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenShot {
    /// 가상 화면에서 모니터 왼쪽 위 좌표. 보조 모니터면 음수일 수 있습니다.
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// 위에서 아래로 줄을 채운 RGBA(알파는 항상 255).
    pub rgba: Vec<u8>,
}

/// 마우스 커서가 있는 모니터를 찍습니다. 커서 모양은 담기지 않습니다.
pub fn capture_monitor_at_cursor() -> Result<ScreenShot> {
    imp::capture_monitor_at_cursor()
}

/// GDI가 준 BGRX를 그 자리에서 불투명 RGBA로 바꿉니다.
#[cfg_attr(not(windows), allow(dead_code))]
fn bgrx_to_rgba(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
        px[3] = 255;
    }
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, GetMonitorInfoW, HBITMAP, HDC,
        MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, ReleaseDC, SRCCOPY, SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    use super::{ScreenShot, bgrx_to_rgba};
    use crate::{PlatformError, Result, os_err};

    /// 화면 전체 DC. 버리면 돌려줍니다.
    struct ScreenDc(HDC);

    impl Drop for ScreenDc {
        fn drop(&mut self) {
            // SAFETY: GetDC(None)으로 받은 DC를 한 번만 돌려줍니다.
            unsafe { ReleaseDC(None, self.0) };
        }
    }

    struct MemDc(HDC);

    impl Drop for MemDc {
        fn drop(&mut self) {
            // SAFETY: CreateCompatibleDC로 만든 DC를 한 번만 지웁니다.
            let _ = unsafe { DeleteDC(self.0) };
        }
    }

    struct Bitmap(HBITMAP);

    impl Drop for Bitmap {
        fn drop(&mut self) {
            // SAFETY: CreateCompatibleBitmap으로 만든 비트맵을 한 번만 지웁니다.
            let _ = unsafe { DeleteObject(self.0.into()) };
        }
    }

    pub fn capture_monitor_at_cursor() -> Result<ScreenShot> {
        let mut cursor = POINT::default();
        // SAFETY: 출력 포인터는 이 함수의 지역 변수입니다.
        unsafe { GetCursorPos(&raw mut cursor) }.map_err(|e| os_err("GetCursorPos", &e))?;
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: cbSize를 채운 지역 구조체를 넘깁니다. NEAREST라 모니터 핸들은 항상 유효합니다.
        let found = unsafe {
            GetMonitorInfoW(
                MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST),
                &raw mut info,
            )
        };
        if !found.as_bool() {
            return Err(PlatformError::Os("GetMonitorInfoW 실패".into()));
        }
        let rect = info.rcMonitor;
        capture(
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
        )
    }

    fn capture(left: i32, top: i32, w: i32, h: i32) -> Result<ScreenShot> {
        let (Ok(width), Ok(height)) = (u32::try_from(w), u32::try_from(h)) else {
            return Err(PlatformError::InvalidInput("모니터 크기가 잘못됐습니다"));
        };
        if width == 0 || height == 0 {
            return Err(PlatformError::InvalidInput("모니터 크기가 0입니다"));
        }
        // SAFETY: 화면 DC와 메모리 DC, 비트맵은 가드가 풀릴 때까지 살아 있습니다. 비트맵은 GetDIBits를
        // 부르기 전에 DC에서 빼고, 버퍼 크기는 32비트 × width × height로 정확히 맞춥니다.
        unsafe {
            let screen = GetDC(None);
            if screen.is_invalid() {
                return Err(PlatformError::Os("GetDC 실패".into()));
            }
            let screen = ScreenDc(screen);
            let mem = CreateCompatibleDC(Some(screen.0));
            if mem.is_invalid() {
                return Err(PlatformError::Os("CreateCompatibleDC 실패".into()));
            }
            let mem = MemDc(mem);
            let bitmap = CreateCompatibleBitmap(screen.0, w, h);
            if bitmap.is_invalid() {
                return Err(PlatformError::Os("CreateCompatibleBitmap 실패".into()));
            }
            let bitmap = Bitmap(bitmap);
            let previous = SelectObject(mem.0, bitmap.0.into());
            let copied = BitBlt(mem.0, 0, 0, w, h, Some(screen.0), left, top, SRCCOPY);
            SelectObject(mem.0, previous);
            copied.map_err(|e| os_err("BitBlt", &e))?;

            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    // 음수 높이: 위에서 아래로.
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut rgba = vec![0u8; width as usize * height as usize * 4];
            let lines = GetDIBits(
                mem.0,
                bitmap.0,
                0,
                height,
                Some(rgba.as_mut_ptr().cast()),
                &raw mut info,
                DIB_RGB_COLORS,
            );
            if lines != h {
                return Err(PlatformError::Os("GetDIBits 실패".into()));
            }
            bgrx_to_rgba(&mut rgba);
            Ok(ScreenShot {
                left,
                top,
                width,
                height,
                rgba,
            })
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::ScreenShot;
    use crate::{PlatformError, Result};

    pub fn capture_monitor_at_cursor() -> Result<ScreenShot> {
        Err(PlatformError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_bgrx_to_opaque_rgba() {
        let mut px = vec![1, 2, 3, 0, 10, 20, 30, 7];
        bgrx_to_rgba(&mut px);
        assert_eq!(px, vec![3, 2, 1, 255, 30, 20, 10, 255]);
    }

    /// 화면이 없는 CI에서는 실패할 수 있으므로, 성공했을 때만 크기를 확인합니다.
    #[test]
    fn captured_buffer_matches_its_size() {
        if let Ok(shot) = capture_monitor_at_cursor() {
            assert_eq!(
                shot.rgba.len(),
                shot.width as usize * shot.height as usize * 4
            );
        }
    }
}
