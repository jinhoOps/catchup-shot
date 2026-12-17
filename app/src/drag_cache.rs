//! WebP 스크린샷을 끌 때 쓰는 PNG 사본 캐시(M5).
//!
//! 카카오톡·슬랙 같은 앱은 `.webp`를 이미지가 아닌 일반 파일로 보낼 수 있습니다. 그래서 WebP 스크린샷을
//! 끌 때는 PNG로 디코딩한 사본(`%LOCALAPPDATA%\Catchup\drag\{id}\{원래 이름}.png`)을 끕니다.
//! 받는 앱에 보이는 파일 이름이 원래 이름과 같도록 id별 폴더에 원래 이름으로 둡니다.
//!
//! - 사본의 수정 시각을 원본과 같게 맞추고, 다음 끌기 때 원본의 수정 시각·크기가 그대로면 다시 씁니다.
//! - `.tmp`에 다 쓴 뒤 이름을 바꿔, 받는 앱이 반쯤 쓴 파일을 읽지 않게 합니다.
//! - 시작할 때 전부 지우고, 실행 중에는 최근 [`KEEP`]장만 남깁니다. 앱 캐시라 지워도 됩니다(원본 아님).

use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::Context;

/// 실행 중에 남겨 두는 사본 수. 받는 앱이 놓은 뒤에 파일을 읽을 수 있어 바로 지우지 않습니다.
pub const KEEP: usize = 8;

/// 클립보드에 올린 파일 사본을 두는 폴더 이름(`drag\clip`). 끌기 칸과 따로 세어 [`KEEP`]에 밀려나지 않습니다.
const CLIP_DIR: &str = "clip";

/// 끌기용 PNG 사본 캐시.
pub struct DragCache {
    dir: PathBuf,
}

impl DragCache {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// 캐시를 비웁니다(시작할 때). 폴더가 없으면 아무것도 하지 않습니다.
    pub fn clear(&self) {
        match fs::remove_dir_all(&self.dir) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => tracing::debug!(%err, "cannot clear the drag cache"),
        }
    }

    /// 클립보드(`CF_HDROP`)에 올릴 파일 사본을 만듭니다. 자동 WebP 변환이 원본 PNG를 휴지통으로 보내도
    /// 클립보드의 경로가 살아 있도록, 변환 대상이 될 파일을 앱 데이터 폴더로 복사해 그 경로를 돌려줍니다.
    /// 클립보드는 한 번에 한 묶음이라 이전 묶음의 사본은 지웁니다. 사본의 이름·수정 시각은 원본과 같습니다.
    pub fn clipboard_copies(&self, files: &[(i64, PathBuf)]) -> anyhow::Result<Vec<PathBuf>> {
        let root = self.dir.join(CLIP_DIR);
        match fs::remove_dir_all(&root) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => tracing::debug!(%err, "cannot clear the previous clipboard copies"),
        }
        let mut out = Vec::with_capacity(files.len());
        for (id, src) in files {
            let name = src.file_name().context("파일 이름이 없어요")?;
            let slot = root.join(id.to_string());
            fs::create_dir_all(&slot).context("임시 폴더를 만들 수 없어요")?;
            let dest = slot.join(name);
            // 표준 복사는 Windows에서 수정 시각까지 옮깁니다.
            fs::copy(src, &dest).context("클립보드에 올릴 사본을 만들 수 없어요")?;
            out.push(dest);
        }
        Ok(out)
    }

    /// `src`(WebP 등)의 PNG 사본 경로. 캐시가 원본과 맞으면 그대로, 아니면 새로 만듭니다.
    pub fn png_for(&self, id: i64, src: &Path) -> anyhow::Result<PathBuf> {
        let meta = fs::metadata(src).context("원본을 찾을 수 없어요")?;
        let stem = src
            .file_stem()
            .filter(|s| !s.is_empty())
            .map_or_else(|| id.to_string().into(), |s| s.to_os_string());
        let slot = self.dir.join(id.to_string());
        let mut name = stem;
        name.push(".png");
        let png = slot.join(name);
        let modified = meta.modified().ok();

        if fresh(&png, &slot, modified, meta.len()) {
            touch_dir(&slot);
            return Ok(png);
        }

        // 이름이 바뀐 옛 사본이 남아 있을 수 있으므로 이 id의 칸을 비우고 다시 씁니다.
        let _ = fs::remove_dir_all(&slot);
        fs::create_dir_all(&slot).context("임시 폴더를 만들 수 없어요")?;
        let image = catchup_imaging::clipboard_image(src).context("이미지를 읽을 수 없어요")?;
        let tmp = slot.join("png.tmp");
        let written = (|| -> std::io::Result<()> {
            fs::write(&tmp, &image.png)?;
            if let Some(modified) = modified {
                File::options()
                    .write(true)
                    .open(&tmp)?
                    .set_times(FileTimes::new().set_modified(modified))?;
            }
            fs::rename(&tmp, &png)
        })();
        if let Err(err) = written {
            let _ = fs::remove_file(&tmp);
            return Err(anyhow::Error::new(err).context("끌어 놓을 PNG를 만들 수 없어요"));
        }
        // 원본 크기를 기억해 둡니다(수정 시각이 같아도 크기가 다르면 다시 만듭니다).
        let _ = fs::write(slot.join("source.len"), meta.len().to_string());
        self.prune(&slot);
        Ok(png)
    }

    /// 가장 최근에 쓴 [`KEEP`]개 칸만 남깁니다. `keep`(방금 쓴 칸)은 항상 남깁니다.
    fn prune(&self, keep: &Path) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut slots: Vec<(SystemTime, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter(|e| {
                e.path() != keep
                    && e.file_name() != CLIP_DIR
                    && e.file_type().is_ok_and(|t| t.is_dir())
            })
            .map(|e| {
                let at = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                (at, e.path())
            })
            .collect();
        if slots.len() < KEEP {
            return;
        }
        slots.sort_by_key(|slot| std::cmp::Reverse(slot.0));
        for (_, old) in slots.drain(KEEP - 1..) {
            let _ = fs::remove_dir_all(old);
        }
    }
}

/// 사본이 있고 원본과 수정 시각·크기가 맞는지.
fn fresh(png: &Path, slot: &Path, modified: Option<SystemTime>, len: u64) -> bool {
    let Ok(meta) = fs::metadata(png) else {
        return false;
    };
    let same_len = fs::read_to_string(slot.join("source.len"))
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        == Some(len);
    meta.is_file()
        && meta.len() > 0
        && modified.is_some()
        && meta.modified().ok() == modified
        && same_len
}

/// 칸 폴더의 수정 시각을 지금으로 바꿔 최근에 쓴 칸으로 남깁니다.
fn touch_dir(slot: &Path) {
    let touched = File::open(slot)
        .and_then(|f| f.set_times(FileTimes::new().set_modified(SystemTime::now())));
    if let Err(err) = touched {
        tracing::debug!(%err, "cannot touch drag cache slot");
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn webp(path: &Path, w: u32, h: u32, seed: u8) {
        let img = image::RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([(x as u8).wrapping_add(seed), y as u8, seed, 255])
        });
        let mut bytes = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut bytes)
            .encode(img.as_raw(), w, h, image::ExtendedColorType::Rgba8)
            .unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn decode(path: &Path) -> image::RgbaImage {
        image::open(path).unwrap().into_rgba8()
    }

    #[test]
    fn makes_a_png_with_the_original_name_and_same_pixels() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("스크린샷 1.webp");
        webp(&src, 40, 30, 7);
        let cache = DragCache::new(tmp.path().join("drag"));

        let png = cache.png_for(5, &src).unwrap();
        assert_eq!(
            png,
            tmp.path().join("drag").join("5").join("스크린샷 1.png")
        );
        assert_eq!(
            image::guess_format(&fs::read(&png).unwrap()).unwrap(),
            image::ImageFormat::Png
        );
        assert_eq!(decode(&png), decode(&src));
        assert_eq!(
            fs::metadata(&png).unwrap().modified().unwrap(),
            fs::metadata(&src).unwrap().modified().unwrap()
        );
        assert!(!png.with_file_name("png.tmp").exists());
    }

    #[test]
    fn reuses_a_fresh_copy_and_rebuilds_when_the_source_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a.webp");
        webp(&src, 20, 20, 1);
        let cache = DragCache::new(tmp.path().join("drag"));
        let png = cache.png_for(1, &src).unwrap();
        // 캐시를 일부러 망가뜨려도 원본이 그대로면 다시 쓰지 않습니다(재사용 확인).
        let marker_len = fs::metadata(&png).unwrap().len();
        let again = cache.png_for(1, &src).unwrap();
        assert_eq!(again, png);
        assert_eq!(fs::metadata(&again).unwrap().len(), marker_len);

        // 원본이 바뀌면(크기·시각) 새로 만듭니다.
        std::thread::sleep(Duration::from_millis(20));
        webp(&src, 33, 21, 9);
        let rebuilt = cache.png_for(1, &src).unwrap();
        assert_eq!(decode(&rebuilt), decode(&src));
    }

    #[test]
    fn renamed_source_replaces_the_old_copy_in_the_slot() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a.webp");
        webp(&a, 10, 10, 1);
        let cache = DragCache::new(tmp.path().join("drag"));
        let first = cache.png_for(3, &a).unwrap();
        let b = tmp.path().join("b.webp");
        fs::rename(&a, &b).unwrap();
        let second = cache.png_for(3, &b).unwrap();
        assert!(!first.exists());
        assert!(second.ends_with("3/b.png") || second.ends_with(r"3\b.png"));
    }

    #[test]
    fn keeps_only_the_most_recent_slots_and_clear_empties_everything() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("s.webp");
        webp(&src, 8, 8, 2);
        let dir = tmp.path().join("drag");
        let cache = DragCache::new(dir.clone());
        for id in 0..(KEEP as i64 + 4) {
            cache.png_for(id, &src).unwrap();
            // 폴더 수정 시각이 구별되도록 잠깐 기다립니다.
            std::thread::sleep(Duration::from_millis(15));
        }
        let slots = fs::read_dir(&dir).unwrap().count();
        assert_eq!(slots, KEEP);
        let newest = KEEP as i64 + 3;
        assert!(dir.join(newest.to_string()).exists());
        assert!(!dir.join("0").exists());

        cache.clear();
        assert!(!dir.exists());
        cache.clear(); // 없어도 괜찮습니다.
    }

    #[test]
    fn clipboard_copies_survive_the_original_being_removed_and_replace_the_previous_set() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("shot.png");
        let b = tmp.path().join("other.png");
        fs::write(&a, b"aaa").unwrap();
        fs::write(&b, b"bbb").unwrap();
        let cache = DragCache::new(tmp.path().join("drag"));

        let copies = cache
            .clipboard_copies(&[(1, a.clone()), (2, b.clone())])
            .unwrap();
        assert_eq!(copies.len(), 2);
        assert!(copies[0].ends_with("1/shot.png") || copies[0].ends_with(r"1\shot.png"));
        // 원본이 사라져도(WebP 변환 뒤 휴지통) 클립보드의 경로는 남습니다.
        fs::remove_file(&a).unwrap();
        assert_eq!(fs::read(&copies[0]).unwrap(), b"aaa");
        assert_eq!(fs::read(&copies[1]).unwrap(), b"bbb");

        // 새 묶음이 올라가면 이전 사본은 정리됩니다. 원본은 건드리지 않습니다.
        let next = cache.clipboard_copies(&[(2, b.clone())]).unwrap();
        assert!(!copies[0].exists());
        assert!(next[0].exists());
        assert!(b.exists());
    }

    #[test]
    fn clipboard_copies_are_not_pruned_as_drag_slots() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("s.webp");
        webp(&src, 8, 8, 2);
        let png = tmp.path().join("p.png");
        fs::write(&png, b"p").unwrap();
        let cache = DragCache::new(tmp.path().join("drag"));
        let copies = cache.clipboard_copies(&[(99, png)]).unwrap();
        for id in 0..(KEEP as i64 + 4) {
            cache.png_for(id, &src).unwrap();
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(copies[0].exists());
    }

    #[test]
    fn missing_source_is_a_readable_error() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = DragCache::new(tmp.path().join("drag"));
        let err = cache.png_for(1, &tmp.path().join("gone.webp")).unwrap_err();
        assert!(err.to_string().contains("원본을 찾을 수 없어요"));
    }

    /// 1920×1080 스크린샷 비슷한 이미지로 사본 만드는 시간을 잽니다(릴리스 빌드에서 의미 있음).
    /// `cargo test --release -p catchup drag_png_latency -- --ignored --nocapture`
    #[test]
    #[ignore = "timing; run manually in release"]
    fn drag_png_latency() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("big.webp");
        let img = image::RgbaImage::from_fn(1920, 1080, |x, y| {
            let band = (y / 40) as u8;
            if (x / 300 + y / 200) % 3 == 0 {
                image::Rgba([250, 250, 250, 255])
            } else {
                image::Rgba([band.wrapping_mul(17), (x % 255) as u8, 90, 255])
            }
        });
        let mut bytes = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut bytes)
            .encode(img.as_raw(), 1920, 1080, image::ExtendedColorType::Rgba8)
            .unwrap();
        fs::write(&src, bytes).unwrap();
        // `CATCHUP_DRAG_SAMPLE`에 실제 WebP 스크린샷 경로를 주면 그 사본으로 잽니다(원본은 읽기만).
        if let Some(sample) = std::env::var_os("CATCHUP_DRAG_SAMPLE") {
            fs::copy(sample, &src).unwrap();
        }
        let cache = DragCache::new(tmp.path().join("drag"));
        let started = Instant::now();
        cache.png_for(1, &src).unwrap();
        let cold = started.elapsed();
        let started = Instant::now();
        cache.png_for(1, &src).unwrap();
        let warm = started.elapsed();
        let (w, h) = image::image_dimensions(&src).unwrap();
        println!("drag PNG {w}x{h}: cold {cold:?}, cached {warm:?}");
    }
}
