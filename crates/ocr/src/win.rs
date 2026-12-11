//! `Windows.Media.Ocr` 구현.
//!
//! # 스레드 안전성
//! `Windows.Media.Ocr.OcrEngine`은 agile이라 `windows` 크레이트가 `Send + Sync`를 구현하지만,
//! 한 인스턴스에서 `RecognizeAsync`를 동시에 두 번 돌리면 `E_ABORT`("Another RecognizeAsync operation
//! is already running")로 실패합니다(테스트로 확인). 그래서 언어별 엔진 묶음([`EngineSet`])을
//! `Mutex<Vec<_>>` 풀에 두고, 호출마다 하나를 빌려 쓰고 돌려놓습니다. 비어 있으면 새로 만듭니다.
//! 풀 크기는 동시에 부르는 스레드 수(앱의 OCR 워커 수)를 넘지 않습니다. 잠금은 빌리고 돌려놓는
//! 순간에만 잡으므로 인식 자체는 병렬로 돕니다.
//!
//! `BitmapDecoder`, `SoftwareBitmap`, 스트림은 `Sync`가 아니므로 공유하지 않고
//! [`WinOcr::recognize`] 호출마다 만들어서 그 호출 안에서만 씁니다.
//!
//! # 블로킹 대기
//! WinRT 비동기 작업은 `join()`(이벤트 대기)으로 기다립니다. 완료 콜백은 스레드 풀에서 오므로
//! MTA 스레드에서는 교착이 생기지 않습니다. 호출 스레드를 처음 한 번 `RoInitialize(MTA)`로 초기화하고,
//! 이미 STA인 스레드에서 부르면 기다리지 않고 [`Error::Os`]를 돌려줍니다.

use std::cell::Cell;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use windows::Globalization::Language;
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform,
    ColorManagementMode, ExifOrientationMode, SoftwareBitmap,
};
use windows::Media::Ocr::OcrEngine as WinRtOcrEngine;
use windows::Storage::FileAccessMode;
use windows::Storage::Streams::IRandomAccessStream;
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::WinRT::{
    CreateRandomAccessStreamOnFile, RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
};
use windows::core::HSTRING;

use crate::{Error, OcrEngine, OcrLine, OcrWord, Result, dedup_layout_lines, merge_lines};

/// 언어마다 하나씩, [`WinOcr::languages`] 순서대로 만든 WinRT 엔진 묶음.
type EngineSet = Vec<WinRtOcrEngine>;

/// `Windows.Media.Ocr` 기반 엔진. 설치된 대상 언어마다 WinRT 엔진을 하나씩 돌립니다.
pub(crate) struct WinOcr {
    /// (언어 태그, 언어). 이 순서대로 돌리고 결과를 합칩니다.
    languages: Vec<(String, Language)>,
    /// 쉬고 있는 엔진 묶음. 모듈 문서의 "스레드 안전성"을 보세요.
    idle: Mutex<Vec<EngineSet>>,
    /// `OcrEngine::MaxImageDimension`. 이보다 큰 변은 비율을 지키며 줄입니다.
    max_dimension: u32,
}

impl WinOcr {
    /// 설치된 OCR 언어로 엔진을 만듭니다. 비동기 대기가 없어서 어느 스레드에서 불러도 됩니다.
    pub(crate) fn new() -> Result<Self> {
        let available = available_languages()?;
        let tags: Vec<&str> = available.iter().map(|(tag, _)| tag.as_str()).collect();
        let languages: Vec<_> = crate::pick_language_indices(&tags)
            .into_iter()
            .map(|idx| available[idx].clone())
            .collect();
        if languages.is_empty() {
            return Err(Error::NoLanguage);
        }
        let max_dimension = WinRtOcrEngine::MaxImageDimension()
            .map_err(|e| os("OcrEngine.MaxImageDimension", &e))?;
        let ocr = Self {
            languages,
            idle: Mutex::new(Vec::new()),
            max_dimension,
        };
        // 첫 묶음을 미리 만들어 언어 팩이 실제로 쓸 수 있는지 확인합니다.
        let first = ocr.create_set()?;
        ocr.pool().push(first);
        tracing::debug!(languages = ?ocr.languages(), max_dimension, "OCR 엔진 준비");
        Ok(ocr)
    }

    fn create_set(&self) -> Result<EngineSet> {
        self.languages
            .iter()
            .map(|(_, lang)| {
                WinRtOcrEngine::TryCreateFromLanguage(lang)
                    .map_err(|e| os("OcrEngine.TryCreateFromLanguage", &e))
            })
            .collect()
    }

    /// 풀 잠금. 잠금 안에서는 패닉할 일이 없지만, 오염돼도 `Vec`은 일관적이므로 그대로 씁니다.
    fn pool(&self) -> MutexGuard<'_, Vec<EngineSet>> {
        self.idle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 쉬는 묶음을 빌리거나 새로 만듭니다.
    fn checkout(&self) -> Result<EngineSet> {
        let idle = self.pool().pop();
        match idle {
            Some(set) => Ok(set),
            None => self.create_set(),
        }
    }
}

struct LoadedBitmap {
    bitmap: SoftwareBitmap,
    scale_x: f32,
    scale_y: f32,
}

impl OcrEngine for WinOcr {
    fn recognize(&self, path: &Path) -> Result<String> {
        ensure_mta()?;
        let started = Instant::now();
        let loaded = load_bitmap(path, self.max_dimension)?;

        let set = self.checkout()?;
        let lines = recognize_lines(&set, &loaded.bitmap);
        // 인식이 실패해도 엔진 자체는 멀쩡하므로 돌려놓습니다.
        self.pool().push(set);
        let text = merge_lines(lines?);
        // 개인정보: 텍스트 내용은 남기지 않고 크기와 시간만 남깁니다.
        tracing::debug!(
            path = %path.display(),
            lines = text.lines().count(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "OCR 완료"
        );
        Ok(text)
    }

    fn recognize_layout(&self, path: &Path) -> Result<Vec<OcrLine>> {
        ensure_mta()?;
        let started = Instant::now();
        let loaded = load_bitmap(path, self.max_dimension)?;

        let set = self.checkout()?;
        let lines = recognize_word_lines(&set, &loaded.bitmap, loaded.scale_x, loaded.scale_y);
        self.pool().push(set);
        let lines = dedup_layout_lines(lines?);
        tracing::debug!(
            path = %path.display(),
            lines = lines.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "OCR 레이아웃 완료"
        );
        Ok(lines)
    }

    fn languages(&self) -> Vec<String> {
        self.languages.iter().map(|(tag, _)| tag.clone()).collect()
    }
}

/// 묶음의 엔진을 차례로 돌려 읽은 줄을 모두 모읍니다(정리·중복 제거 전).
fn recognize_lines(set: &EngineSet, bitmap: &SoftwareBitmap) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    for engine in set {
        let result = engine
            .RecognizeAsync(bitmap)
            .and_then(|op| op.join())
            .map_err(|e| os("OcrEngine.RecognizeAsync", &e))?;
        let found = result.Lines().map_err(|e| os("OcrResult.Lines", &e))?;
        for line in found {
            let text = line.Text().map_err(|e| os("OcrLine.Text", &e))?;
            lines.push(text.to_string_lossy());
        }
    }
    Ok(lines)
}

/// 묶음의 엔진을 차례로 돌려 단어 좌표(`BoundingRect`)를 포함한 줄 목록을 모읍니다.
fn recognize_word_lines(
    set: &EngineSet,
    bitmap: &SoftwareBitmap,
    scale_x: f32,
    scale_y: f32,
) -> Result<Vec<OcrLine>> {
    let mut lines = Vec::new();
    for engine in set {
        let result = engine
            .RecognizeAsync(bitmap)
            .and_then(|op| op.join())
            .map_err(|e| os("OcrEngine.RecognizeAsync", &e))?;
        let found = result.Lines().map_err(|e| os("OcrResult.Lines", &e))?;
        for line in found {
            let text = line
                .Text()
                .map_err(|e| os("OcrLine.Text", &e))?
                .to_string_lossy();
            let raw_words = line.Words().map_err(|e| os("OcrLine.Words", &e))?;
            let mut words = Vec::new();
            for word in raw_words {
                let word_text = word
                    .Text()
                    .map_err(|e| os("OcrWord.Text", &e))?
                    .to_string_lossy();
                let rect = word
                    .BoundingRect()
                    .map_err(|e| os("OcrWord.BoundingRect", &e))?;
                words.push(OcrWord {
                    text: word_text,
                    x: rect.X * scale_x,
                    y: rect.Y * scale_y,
                    width: rect.Width * scale_x,
                    height: rect.Height * scale_y,
                });
            }
            lines.push(OcrLine { text, words });
        }
    }
    Ok(lines)
}

/// 설치된 OCR 인식 언어 태그 전체.
pub(crate) fn installed_languages() -> Result<Vec<String>> {
    Ok(available_languages()?
        .into_iter()
        .map(|(tag, _)| tag)
        .collect())
}

/// 사용자의 첫 번째 Windows 표시 언어 태그(예: `"ko-KR"`). 목록이 비어 있으면 `None`.
pub(crate) fn user_language() -> Result<Option<String>> {
    let list = windows::Globalization::ApplicationLanguages::Languages()
        .map_err(|e| os("ApplicationLanguages.Languages", &e))?;
    let first = list.into_iter().next();
    Ok(first.map(|tag| tag.to_string_lossy()))
}

/// `AvailableRecognizerLanguages`를 (태그, Language)로 돌려줍니다.
fn available_languages() -> Result<Vec<(String, Language)>> {
    let list = WinRtOcrEngine::AvailableRecognizerLanguages()
        .map_err(|e| os("OcrEngine.AvailableRecognizerLanguages", &e))?;
    let mut out = Vec::new();
    for lang in list {
        let tag = lang
            .LanguageTag()
            .map_err(|e| os("Language.LanguageTag", &e))?
            .to_string_lossy();
        out.push((tag, lang));
    }
    Ok(out)
}

/// 파일을 열어 BGRA8 `SoftwareBitmap`으로 디코딩합니다. 긴 변이 `max_dimension`을 넘으면 줄입니다.
fn load_bitmap(path: &Path, max_dimension: u32) -> Result<LoadedBitmap> {
    let absolute = std::path::absolute(path)
        .map_err(|e| Error::Image(format!("경로를 해석할 수 없습니다: {e}")))?;
    let wide = HSTRING::from(absolute.as_path());
    // SAFETY: `wide`는 이 호출 동안 살아 있는 NUL 종료 UTF-16 문자열이고, 반환 인터페이스는
    // 제네릭 `T`의 IID로 요청되어 `windows` 크레이트가 소유권을 가져갑니다.
    let stream: IRandomAccessStream =
        unsafe { CreateRandomAccessStreamOnFile(&wide, FileAccessMode::Read.0 as u32) }
            .map_err(|e| image("파일을 열 수 없습니다", &e))?;

    let decoder = BitmapDecoder::CreateAsync(&stream)
        .and_then(|op| op.join())
        .map_err(|e| image("이미지 형식을 읽을 수 없습니다", &e))?;
    let width = decoder
        .PixelWidth()
        .map_err(|e| image("이미지 크기를 읽을 수 없습니다", &e))?;
    let height = decoder
        .PixelHeight()
        .map_err(|e| image("이미지 크기를 읽을 수 없습니다", &e))?;
    if width == 0 || height == 0 {
        return Err(Error::Image("빈 이미지입니다".into()));
    }

    let transform = BitmapTransform::new().map_err(|e| os("BitmapTransform", &e))?;
    let (scale_x, scale_y) = if let Some((w, h)) = fit_within(width, height, max_dimension) {
        transform
            .SetScaledWidth(w)
            .and_then(|()| transform.SetScaledHeight(h))
            .and_then(|()| transform.SetInterpolationMode(BitmapInterpolationMode::Fant))
            .map_err(|e| os("BitmapTransform", &e))?;
        (width as f32 / w as f32, height as f32 / h as f32)
    } else {
        (1.0, 1.0)
    };

    let bitmap = decoder
        .GetSoftwareBitmapTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &transform,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )
        .and_then(|op| op.join())
        .map_err(|e| image("이미지를 디코딩할 수 없습니다", &e))?;

    Ok(LoadedBitmap {
        bitmap,
        scale_x,
        scale_y,
    })
}

/// 긴 변이 `max`를 넘으면 비율을 지킨 새 크기를, 아니면 `None`을 돌려줍니다.
fn fit_within(width: u32, height: u32, max: u32) -> Option<(u32, u32)> {
    let long = width.max(height);
    if max == 0 || long <= max {
        return None;
    }
    let scale = |v: u32| ((u64::from(v) * u64::from(max)) / u64::from(long)).max(1) as u32;
    Some((scale(width), scale(height)))
}

thread_local! {
    /// 이 스레드의 아파트 상태. `None`이면 아직 초기화하지 않았습니다.
    static APARTMENT: Apartment = const { Apartment { state: Cell::new(None) } };
}

/// 스레드마다 한 번 `RoInitialize(MTA)`를 부르고, 스레드가 끝날 때 짝을 맞춰 해제합니다.
struct Apartment {
    /// `Some(true)`: 이 스레드는 MTA(필요하면 Drop에서 해제). `Some(false)`: 이미 STA.
    state: Cell<Option<bool>>,
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.state.get() == Some(true) {
            // SAFETY: 같은 스레드에서 성공한 `RoInitialize` 한 번과 짝을 이룹니다.
            unsafe { RoUninitialize() };
        }
    }
}

/// 호출 스레드가 MTA인지 확인하고, 처음이면 MTA로 초기화합니다.
fn ensure_mta() -> Result<()> {
    APARTMENT.with(|apartment| {
        let mta = match apartment.state.get() {
            Some(mta) => mta,
            None => {
                // SAFETY: 인자 없는 FFI 호출입니다. 성공하면 위 Drop에서 RoUninitialize로 짝을 맞춥니다.
                let mta = match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
                    Ok(()) => true,
                    Err(e) if e.code() == RPC_E_CHANGED_MODE => false,
                    Err(e) => return Err(os("RoInitialize", &e)),
                };
                apartment.state.set(Some(mta));
                mta
            }
        };
        if mta {
            Ok(())
        } else {
            Err(Error::Os(
                "STA 스레드에서는 OCR을 부를 수 없습니다. 전용 워커 스레드에서 부르세요".into(),
            ))
        }
    })
}

fn os(api: &str, e: &windows::core::Error) -> Error {
    Error::Os(format!("{api} 실패: {e}"))
}

fn image(what: &str, e: &windows::core::Error) -> Error {
    Error::Image(format!("{what}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sta_thread_is_rejected_without_waiting() {
        let handle = std::thread::spawn(|| {
            // SAFETY: 이 테스트 스레드를 STA로 초기화하고, 끝에서 같은 스레드에서 짝을 맞춰 해제합니다.
            unsafe { RoInitialize(windows::Win32::System::WinRT::RO_INIT_SINGLETHREADED) }
                .map_err(|e| e.to_string())?;
            let result = ensure_mta();
            // SAFETY: 위에서 성공한 RoInitialize와 짝을 이룹니다.
            unsafe { RoUninitialize() };
            Ok::<_, String>(result)
        });
        let result = handle.join().expect("스레드가 끝나야 합니다");
        assert!(matches!(result, Ok(Err(Error::Os(_)))), "{result:?}");
    }

    #[test]
    fn plain_thread_becomes_mta() {
        let handle = std::thread::spawn(|| ensure_mta().and_then(|()| ensure_mta()));
        assert!(handle.join().expect("스레드가 끝나야 합니다").is_ok());
    }

    #[test]
    fn fit_within_keeps_aspect_ratio() {
        assert_eq!(fit_within(1920, 1080, 2600), None);
        assert_eq!(fit_within(2600, 100, 2600), None);
        assert_eq!(fit_within(3840, 2160, 2600), Some((2600, 1462)));
        assert_eq!(fit_within(1000, 5200, 2600), Some((500, 2600)));
        assert_eq!(fit_within(100_000, 1, 2600), Some((2600, 1)));
    }
}
