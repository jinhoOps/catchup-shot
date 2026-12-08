//! 전원 정책 판정(CLAUDE.md §4-3). OS에서 읽은 [`PowerStatus`]를 받아 [`PowerPolicy`]를 정합니다.

use std::time::Duration;

/// 배터리가 이보다 적으면(%) 무거운 작업을 멈춥니다.
pub const LOW_BATTERY_PERCENT: u8 = 20;

/// OS가 알려 준 전원 상태 한 시점.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerStatus {
    /// AC 전원에 연결돼 있는지. 배터리가 없는 데스크톱은 항상 `true`입니다.
    pub on_ac: bool,
    /// 남은 배터리(0–100). 배터리가 없거나 알 수 없으면 `None`.
    pub battery_percent: Option<u8>,
    /// Windows 절전 모드(에너지 절약)가 켜져 있는지.
    pub energy_saver: bool,
}

impl Default for PowerStatus {
    /// 상태를 읽지 못했을 때의 가정: AC 전원, 배터리 없음, 절전 꺼짐.
    fn default() -> Self {
        Self {
            on_ac: true,
            battery_percent: None,
            energy_saver: false,
        }
    }
}

/// 전원 정책 세부 옵션.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerOptions {
    /// 배터리를 쓸 때 색인 속도를 늦출지([`PowerPolicy::Throttle`]).
    pub throttle_on_battery: bool,
    /// Windows 절전 모드이거나 배터리 20% 미만일 때 색인을 멈출지([`PowerPolicy::Paused`]).
    pub pause_on_battery_saver: bool,
}

impl Default for PowerOptions {
    fn default() -> Self {
        Self {
            throttle_on_battery: true,
            pause_on_battery_saver: true,
        }
    }
}

/// 무거운 작업(OCR, WebP)을 얼마나 돌릴지. 등록과 썸네일은 정책과 관계없이 항상 처리합니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PowerPolicy {
    /// AC 전원: OCR 워커 2개, WebP 허용.
    Normal,
    /// 배터리: OCR 워커 1개, 작업 사이 1초 쉼, WebP 중지.
    Throttle,
    /// 절전 모드 또는 배터리 20% 미만: OCR과 WebP 모두 멈춤.
    Paused,
}

impl PowerPolicy {
    /// 전원 상태와 세부 옵션으로 정책을 정합니다.
    pub fn decide_with(status: &PowerStatus, options: PowerOptions) -> Self {
        let low = !status.on_ac
            && status
                .battery_percent
                .is_some_and(|p| p < LOW_BATTERY_PERCENT);
        if options.pause_on_battery_saver && (status.energy_saver || low) {
            Self::Paused
        } else if !status.on_ac && options.throttle_on_battery {
            Self::Throttle
        } else {
            Self::Normal
        }
    }

    /// 전원 상태와 설정의 "배터리 절약"(`battery_saver`)으로 정책을 정합니다.
    /// 배터리 절약을 끄면 전원 상태와 관계없이 항상 [`PowerPolicy::Normal`]입니다.
    pub fn decide(status: &PowerStatus, battery_saver: bool) -> Self {
        Self::decide_with(
            status,
            PowerOptions {
                throttle_on_battery: battery_saver,
                pause_on_battery_saver: battery_saver,
            },
        )
    }

    /// 동시에 돌릴 OCR 워커 수.
    pub const fn ocr_workers(self) -> usize {
        match self {
            Self::Normal => 2,
            Self::Throttle => 1,
            Self::Paused => 0,
        }
    }

    /// OCR 작업 하나를 마친 뒤 다음 작업까지 쉬는 시간.
    pub const fn pause_between_jobs(self) -> Duration {
        match self {
            Self::Throttle => Duration::from_secs(1),
            Self::Normal | Self::Paused => Duration::ZERO,
        }
    }

    /// WebP 변환(M5)을 해도 되는지.
    pub const fn webp_allowed(self) -> bool {
        matches!(self, Self::Normal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(on_ac: bool, battery: Option<u8>, saver: bool) -> PowerStatus {
        PowerStatus {
            on_ac,
            battery_percent: battery,
            energy_saver: saver,
        }
    }

    #[test]
    fn ac_is_normal() {
        assert_eq!(
            PowerPolicy::decide(&status(true, Some(80), false), true),
            PowerPolicy::Normal
        );
        assert_eq!(
            PowerPolicy::decide(&status(true, None, false), true),
            PowerPolicy::Normal
        );
    }

    #[test]
    fn ac_while_charging_a_low_battery_is_still_normal() {
        assert_eq!(
            PowerPolicy::decide(&status(true, Some(5), false), true),
            PowerPolicy::Normal
        );
    }

    #[test]
    fn battery_throttles() {
        assert_eq!(
            PowerPolicy::decide(&status(false, Some(60), false), true),
            PowerPolicy::Throttle
        );
        assert_eq!(
            PowerPolicy::decide(&status(false, Some(20), false), true),
            PowerPolicy::Throttle
        );
        assert_eq!(
            PowerPolicy::decide(&status(false, None, false), true),
            PowerPolicy::Throttle
        );
    }

    #[test]
    fn low_battery_or_energy_saver_pauses() {
        assert_eq!(
            PowerPolicy::decide(&status(false, Some(19), false), true),
            PowerPolicy::Paused
        );
        assert_eq!(
            PowerPolicy::decide(&status(false, Some(90), true), true),
            PowerPolicy::Paused
        );
        assert_eq!(
            PowerPolicy::decide(&status(true, Some(90), true), true),
            PowerPolicy::Paused
        );
    }

    #[test]
    fn battery_saver_off_is_always_normal() {
        assert_eq!(
            PowerPolicy::decide(&status(false, Some(5), true), false),
            PowerPolicy::Normal
        );
    }

    #[test]
    fn split_power_options_apply_independently() {
        let on_battery_low = status(false, Some(10), false);
        let on_battery_saver = status(false, Some(60), true);
        let on_battery_normal = status(false, Some(60), false);
        let ac_saver = status(true, Some(90), true);

        let throttle_only = PowerOptions {
            throttle_on_battery: true,
            pause_on_battery_saver: false,
        };
        assert_eq!(
            PowerPolicy::decide_with(&on_battery_low, throttle_only),
            PowerPolicy::Throttle
        );
        assert_eq!(
            PowerPolicy::decide_with(&on_battery_saver, throttle_only),
            PowerPolicy::Throttle
        );
        assert_eq!(
            PowerPolicy::decide_with(&ac_saver, throttle_only),
            PowerPolicy::Normal
        );

        let pause_only = PowerOptions {
            throttle_on_battery: false,
            pause_on_battery_saver: true,
        };
        assert_eq!(
            PowerPolicy::decide_with(&on_battery_normal, pause_only),
            PowerPolicy::Normal
        );
        assert_eq!(
            PowerPolicy::decide_with(&on_battery_low, pause_only),
            PowerPolicy::Paused
        );
        assert_eq!(
            PowerPolicy::decide_with(&ac_saver, pause_only),
            PowerPolicy::Paused
        );
    }

    #[test]
    fn policy_knobs_match_the_table() {
        assert_eq!(PowerPolicy::Normal.ocr_workers(), 2);
        assert_eq!(PowerPolicy::Throttle.ocr_workers(), 1);
        assert_eq!(PowerPolicy::Paused.ocr_workers(), 0);
        assert_eq!(
            PowerPolicy::Throttle.pause_between_jobs(),
            Duration::from_secs(1)
        );
        assert_eq!(PowerPolicy::Normal.pause_between_jobs(), Duration::ZERO);
        assert!(PowerPolicy::Normal.webp_allowed());
        assert!(!PowerPolicy::Throttle.webp_allowed());
        assert!(!PowerPolicy::Paused.webp_allowed());
    }
}
