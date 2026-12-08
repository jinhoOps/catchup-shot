//! 변환 중인 파일의 감시 이벤트를 잠시 붙잡아 두는 관문(M5).
//!
//! WebP 변환은 같은 폴더에 `.webp`를 만들고(`Created`), 원본을 휴지통으로 보냅니다(`Removed`).
//! 파이프라인이 이 이벤트를 그대로 처리하면 `.webp`가 새 스크린샷으로 들어오거나(미니 팝업까지),
//! 원본 행이 지워져 OCR 텍스트를 잃습니다. 그래서 변환기는 한 장을 바꾸는 동안 원본·대상·`.tmp`
//! 경로를 [`ConversionGate::hold`]로 잡아 두고, 파이프라인은 이 경로에 대한 이벤트를 처리하지 않고
//! 보관합니다([`ConversionGate::park`]).
//!
//! 변환이 끝나면(성공이든 실패든) 보관한 이벤트를 원래 순서대로 풀어 주고, 파이프라인이 다음 메시지를
//! 처리하기 전에 먼저 처리합니다([`ConversionGate::take_released`]). 그때는 DB가 이미 최종 상태라
//! 이벤트는 해가 없습니다. 성공했다면 `.webp`는 이미 그 행의 경로라 새 스크린샷이 아니고, 원본 경로의
//! 행은 없어서 `Removed`는 아무것도 지우지 않습니다. 실패했다면 이벤트가 실제로 일어난 일(사용자가
//! 원본을 지움 등)을 그대로 반영합니다.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use catchup_core::path_key;
use catchup_watcher::WatchEvent;

/// 파이프라인과 변환기가 함께 쓰는 관문. `Arc`로 나눠 갖습니다.
///
/// 지금 감시 중인 폴더 id도 여기서 나눕니다([`ConversionGate::watched_folders`]). 변환기는 이 폴더의
/// 스크린샷만 바꿉니다. 앱이 꺼진 사이 감시에서 뺀 폴더의 행이 DB에 남아 있어도 건드리지 않습니다.
#[derive(Default)]
pub struct ConversionGate {
    state: Mutex<GateState>,
    watched: Mutex<Vec<i64>>,
}

#[derive(Default)]
struct GateState {
    next_id: u64,
    /// 지금 잡아 둔 잠금들 `(잠금 id, 비교 키)`.
    holds: Vec<(u64, Vec<String>)>,
    /// 잡아 둔 동안 들어온 이벤트(도착 순서).
    parked: Vec<WatchEvent>,
    /// 풀려나 파이프라인이 처리할 이벤트(도착 순서).
    released: VecDeque<WatchEvent>,
}

fn event_touches(event: &WatchEvent, keys: &[String]) -> bool {
    let has = |p: &Path| keys.contains(&path_key(p));
    match event {
        WatchEvent::Created(p) | WatchEvent::Removed(p) => has(p),
        WatchEvent::Renamed { from, to } => has(from) || has(to),
    }
}

impl ConversionGate {
    fn lock(&self) -> MutexGuard<'_, GateState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 파이프라인이 지금 감시하는 폴더 id를 알립니다.
    pub fn set_watched_folders(&self, ids: Vec<i64>) {
        *self.watched.lock().unwrap_or_else(PoisonError::into_inner) = ids;
    }

    /// 지금 감시 중인 폴더 id. 파이프라인이 폴더를 정하기 전에는 비어 있습니다(그동안은 아무것도 바꾸지 않음).
    pub fn watched_folders(&self) -> Vec<i64> {
        self.watched
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// `paths`를 잡습니다. 돌려준 값을 드롭하면 풀리고, 풀려난 이벤트가 있으면 `on_release`를 부릅니다
    /// (파이프라인을 깨우는 용도. 잠금 밖에서 부릅니다).
    pub fn hold<'a>(&'a self, paths: &[&Path], on_release: &'a dyn Fn()) -> GateHold<'a> {
        let mut st = self.lock();
        st.next_id = st.next_id.wrapping_add(1);
        let id = st.next_id;
        let keys = paths.iter().map(|p| path_key(p)).collect();
        st.holds.push((id, keys));
        GateHold {
            gate: self,
            id,
            on_release,
        }
    }

    /// 이벤트가 잡아 둔 경로에 닿으면 보관하고 `None`, 아니면 그대로 돌려줍니다.
    pub fn park(&self, event: WatchEvent) -> Option<WatchEvent> {
        let mut st = self.lock();
        if st.holds.iter().any(|(_, keys)| event_touches(&event, keys)) {
            tracing::debug!(?event, "watch event parked during an active hold");
            st.parked.push(event);
            None
        } else {
            Some(event)
        }
    }

    /// `path`가 지금 잡혀 있는지. 백필·정리가 작업 중인 파일을 건너뛸 때 씁니다.
    pub fn is_held(&self, path: &Path) -> bool {
        let st = self.lock();
        let key = path_key(path);
        st.holds.iter().any(|(_, keys)| keys.contains(&key))
    }

    /// 풀려난 이벤트를 모두 꺼냅니다(도착 순서).
    pub fn take_released(&self) -> Vec<WatchEvent> {
        self.lock().released.drain(..).collect()
    }

    /// `id` 잠금을 풀고, 남은 다른 잠금에 걸리지 않는 보관 이벤트만 `released`로 옮깁니다.
    fn release(&self, id: u64) -> bool {
        let mut st = self.lock();
        st.holds.retain(|(hid, _)| *hid != id);
        let parked = std::mem::take(&mut st.parked);
        let mut any = false;
        for event in parked {
            if st.holds.iter().any(|(_, keys)| event_touches(&event, keys)) {
                st.parked.push(event);
            } else {
                st.released.push_back(event);
                any = true;
            }
        }
        any
    }
}

/// [`ConversionGate::hold`]가 돌려주는 잠금. 드롭하면 풀립니다(패닉으로 풀려도).
pub struct GateHold<'a> {
    gate: &'a ConversionGate,
    id: u64,
    on_release: &'a dyn Fn(),
}

impl Drop for GateHold<'_> {
    fn drop(&mut self) {
        if self.gate.release(self.id) {
            (self.on_release)();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn events_on_held_paths_are_parked_then_released_in_order() {
        let gate = ConversionGate::default();
        let src = PathBuf::from("/s/a.png");
        let dst = PathBuf::from("/s/a.webp");
        let other = PathBuf::from("/s/b.png");
        let woke = Cell::new(0);
        let wake = || woke.set(woke.get() + 1);
        {
            let _hold = gate.hold(&[&src, &dst], &wake);
            assert!(gate.is_held(&src));
            assert!(gate.park(WatchEvent::Created(dst.clone())).is_none());
            assert_eq!(
                gate.park(WatchEvent::Created(other.clone())),
                Some(WatchEvent::Created(other.clone()))
            );
            assert!(gate.park(WatchEvent::Removed(src.clone())).is_none());
            assert!(
                gate.park(WatchEvent::Renamed {
                    from: other.clone(),
                    to: dst.clone()
                })
                .is_none()
            );
            assert!(gate.take_released().is_empty());
        }
        assert_eq!(woke.get(), 1);
        assert!(!gate.is_held(&src));
        assert_eq!(
            gate.take_released(),
            vec![
                WatchEvent::Created(dst.clone()),
                WatchEvent::Removed(src.clone()),
                WatchEvent::Renamed {
                    from: other,
                    to: dst.clone()
                },
            ]
        );
        // 풀린 뒤에는 그대로 통과합니다.
        assert_eq!(
            gate.park(WatchEvent::Created(dst.clone())),
            Some(WatchEvent::Created(dst))
        );
    }

    #[test]
    fn release_without_parked_events_does_not_wake() {
        let gate = ConversionGate::default();
        let woke = Cell::new(false);
        let wake = || woke.set(true);
        drop(gate.hold(&[Path::new("/s/a.png")], &wake));
        assert!(!woke.get());
    }

    #[cfg(windows)]
    #[test]
    fn held_paths_ignore_case() {
        let gate = ConversionGate::default();
        let wake = || {};
        let _hold = gate.hold(&[Path::new(r"C:\Shots\A.png")], &wake);
        assert!(
            gate.park(WatchEvent::Removed(PathBuf::from(r"c:\shots\a.PNG")))
                .is_none()
        );
    }

    #[test]
    fn concurrent_holds_release_only_their_own_parked_events() {
        let gate = ConversionGate::default();
        let a = PathBuf::from("/s/a.png");
        let b = PathBuf::from("/s/b.png");
        let wakes = Cell::new(0);
        let wake = || wakes.set(wakes.get() + 1);

        let hold_a = gate.hold(&[&a], &wake);
        let hold_b = gate.hold(&[&b], &wake);
        assert!(gate.is_held(&a));
        assert!(gate.is_held(&b));
        assert!(gate.park(WatchEvent::Removed(a.clone())).is_none());
        assert!(gate.park(WatchEvent::Removed(b.clone())).is_none());

        drop(hold_a);
        assert!(!gate.is_held(&a));
        assert!(gate.is_held(&b));
        assert_eq!(wakes.get(), 1);
        assert_eq!(gate.take_released(), vec![WatchEvent::Removed(a)]);

        drop(hold_b);
        assert!(!gate.is_held(&b));
        assert_eq!(wakes.get(), 2);
        assert_eq!(gate.take_released(), vec![WatchEvent::Removed(b)]);
    }
}
