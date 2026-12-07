//! OCR 시간을 잽니다. 릴리스 빌드로 직접 실행합니다.
//!
//! ```text
//! cargo run --release -p catchup-ocr --example ocr_bench -- [--runs N] [--print] <이미지>...
//! ```
//!
//! 읽은 텍스트는 `--print`를 줄 때만 출력합니다(픽스처 확인용). 기본 출력은 시간과 줄·글자 수뿐입니다.

use std::path::PathBuf;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut runs = 5usize;
    let mut print = false;
    let mut paths = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--runs" => {
                runs = args
                    .next()
                    .ok_or("--runs 뒤에 숫자가 필요합니다")?
                    .parse()?
            }
            "--print" => print = true,
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    if paths.is_empty() {
        return Err("이미지 경로를 하나 이상 주세요".into());
    }

    let started = Instant::now();
    let engine = catchup_ocr::default_engine()?;
    println!(
        "엔진 생성 {:.1} ms, 언어 {:?}, 설치된 언어 {:?}",
        started.elapsed().as_secs_f64() * 1000.0,
        engine.languages(),
        catchup_ocr::installed_languages()?
    );

    for path in &paths {
        let mut times = Vec::with_capacity(runs);
        let mut text = String::new();
        for _ in 0..runs.max(1) {
            let t = Instant::now();
            text = engine.recognize(path)?;
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let first = times[0];
        let mut warm: Vec<f64> = times.iter().skip(1).copied().collect();
        warm.sort_by(f64::total_cmp);
        let median = warm.get(warm.len() / 2).copied().unwrap_or(first);
        println!(
            "{}: 첫 회 {first:.0} ms, 이후 중앙값 {median:.0} ms ({}회), {}줄 {}자",
            path.display(),
            times.len(),
            text.lines().count(),
            text.chars().count()
        );
        if print {
            println!("---\n{text}\n---");
        }
    }
    Ok(())
}
