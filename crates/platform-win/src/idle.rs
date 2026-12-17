//! 시스템 입력 유휴 시간. 사용자가 자리를 비웠는지 판단하는 데 씁니다(자동 업데이트 설치 시점).

use std::time::Duration;

/// 마지막 키보드·마우스 입력 이후 지난 시간. 알 수 없거나 Windows가 아니면 `None`입니다.
///
/// `GetLastInputInfo`를 한 번 부르는 값싼 조회라서 몇 분에 한 번 불러도 됩니다. 세션 전체의 입력이 기준이라
/// 다른 앱을 쓰는 중에도 "입력 있음"으로 봅니다.
pub fn since_last_input() -> Option<Duration> {
    imp::since_last_input()
}

#[cfg(windows)]
mod imp {
    use std::mem::size_of;
    use std::time::Duration;

    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    pub fn since_last_input() -> Option<Duration> {
        let mut info = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        // SAFETY: `info`는 cbSize를 채운 유효한 구조체이고 호출 동안 살아 있습니다.
        if !unsafe { GetLastInputInfo(&raw mut info) }.as_bool() {
            return None;
        }
        // SAFETY: 인자 없는 읽기 전용 호출입니다.
        let now = unsafe { GetTickCount() };
        // 두 값 모두 49.7일마다 한 바퀴 도는 32비트 틱이라 wrapping 뺄셈이 맞습니다.
        Some(Duration::from_millis(u64::from(
            now.wrapping_sub(info.dwTime),
        )))
    }
}

#[cfg(not(windows))]
mod imp {
    use std::time::Duration;

    pub fn since_last_input() -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reading_idle_time_never_panics() {
        let _ = super::since_last_input();
    }
}
