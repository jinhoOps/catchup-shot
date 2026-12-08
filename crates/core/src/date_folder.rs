//! 날짜별 하위 폴더 이름 서식 검증과 경로 생성.
//!
//! 경로 탈출(`..`), 절대 경로(`/`, `C:\`), Windows 예약 장치 이름(`CON`, `NUL` 등),
//! 허용되지 않는 문자를 차단해 감시 폴더 바깥으로 파일이 움직이지 않게 막습니다.

use std::path::PathBuf;

/// 기본 날짜 폴더 형식 (`2026-12-08`).
pub const DEFAULT_DATE_FOLDER_FORMAT: &str = "yyyy-MM-dd";

const MAX_FORMAT_CHARS: usize = 64;

const FORBIDDEN_CHARS: [char; 7] = ['<', '>', ':', '"', '|', '?', '*'];

const RESERVED_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

const TOKENS: [(&str, bool); 8] = [
    ("yyyy", true),
    ("yy", true),
    ("MM", true),
    ("M", true),
    ("dd", true),
    ("d", true),
    ("HH", false),
    ("mm", false),
];

/// 날짜 폴더 형식을 검증하고 앞뒤 공백을 뗀 문자열을 돌려줍니다.
pub fn validate_date_folder_format(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("날짜 형식을 입력해 주세요");
    }
    if trimmed.chars().count() > MAX_FORMAT_CHARS {
        return Err("날짜 형식은 64자 이하로 입력해 주세요");
    }
    if trimmed.starts_with(['/', '\\']) || trimmed.ends_with(['/', '\\']) {
        return Err("맨 앞이나 맨 뒤에는 슬래시를 쓸 수 없어요");
    }
    if has_forbidden_chars(trimmed) {
        return Err(r#"폴더 이름에 < > : " | ? * 문자는 쓸 수 없어요"#);
    }

    let mut has_date_token = false;
    for seg in trimmed.split(['/', '\\']) {
        validate_segment(seg)?;
        if scan_has_date_token(seg) {
            has_date_token = true;
        }
    }
    if !has_date_token {
        return Err("yyyy, yy, MM, M, dd, d 중 하나 이상을 포함해야 해요");
    }
    Ok(trimmed.to_owned())
}

/// 검증된 날짜 형식과 시각으로 상대 하위 폴더 경로(`PathBuf`)를 만듭니다.
pub fn format_date_subpath(
    format: &str,
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
) -> Result<PathBuf, &'static str> {
    let canon = validate_date_folder_format(format)?;
    let mut out = PathBuf::new();
    for seg in canon.split(['/', '\\']) {
        let rendered = render_segment(seg, year, month, day, hour, minute);
        if has_forbidden_chars(&rendered) {
            return Err(r#"폴더 이름에 < > : " | ? * 문자는 쓸 수 없어요"#);
        }
        validate_segment(&rendered)?;
        out.push(rendered);
    }
    Ok(out)
}

fn has_forbidden_chars(s: &str) -> bool {
    s.chars()
        .any(|c| (c as u32) < 0x20 || FORBIDDEN_CHARS.contains(&c))
}

fn validate_segment(seg: &str) -> Result<(), &'static str> {
    if seg.is_empty() {
        return Err("빈 폴더 구분(//)은 쓸 수 없어요");
    }
    if seg == "." || seg == ".." {
        return Err("폴더 이름으로 . 또는 ..은 쓸 수 없어요");
    }
    if seg.ends_with(['.', ' ']) {
        return Err("폴더 이름 끝에는 점이나 공백을 둘 수 없어요");
    }
    if is_reserved_windows_name(seg) {
        return Err("Windows 예약 폴더 이름은 쓸 수 없어요");
    }
    Ok(())
}

fn is_reserved_windows_name(seg: &str) -> bool {
    let base = seg.split('.').next().unwrap_or(seg);
    RESERVED_NAMES
        .iter()
        .any(|name| base.eq_ignore_ascii_case(name))
}

fn scan_has_date_token(seg: &str) -> bool {
    let mut rest = seg;
    while !rest.is_empty() {
        if let Some((tok, is_date)) = TOKENS.iter().find(|(t, _)| rest.starts_with(t)) {
            if *is_date {
                return true;
            }
            rest = &rest[tok.len()..];
        } else if let Some(ch) = rest.chars().next() {
            rest = &rest[ch.len_utf8()..];
        }
    }
    false
}

fn render_segment(seg: &str, year: i32, month: u32, day: u32, hour: u32, minute: u32) -> String {
    let mut out = String::with_capacity(seg.len() + 4);
    let mut rest = seg;
    while !rest.is_empty() {
        if let Some((tok, _)) = TOKENS.iter().find(|(t, _)| rest.starts_with(t)) {
            match *tok {
                "yyyy" => out.push_str(&format!("{year:04}")),
                "yy" => out.push_str(&format!("{:02}", year.rem_euclid(100))),
                "MM" => out.push_str(&format!("{month:02}")),
                "M" => out.push_str(&format!("{month}")),
                "dd" => out.push_str(&format!("{day:02}")),
                "d" => out.push_str(&format!("{day}")),
                "HH" => out.push_str(&format!("{hour:02}")),
                "mm" => out.push_str(&format!("{minute:02}")),
                _ => {}
            }
            rest = &rest[tok.len()..];
        } else if let Some(ch) = rest.chars().next() {
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_formats_and_subpaths() {
        assert_eq!(
            validate_date_folder_format("  yyyy-MM-dd  ").unwrap(),
            "yyyy-MM-dd"
        );
        assert_eq!(
            format_date_subpath("yyyy-MM-dd", 2026, 12, 8, 9, 5).unwrap(),
            PathBuf::from("2026-12-08")
        );
        assert_eq!(
            format_date_subpath("yyyy/MM/dd", 2026, 3, 5, 9, 5).unwrap(),
            PathBuf::from("2026").join("03").join("05")
        );
        assert_eq!(
            format_date_subpath("yyyy년/M월", 2026, 3, 5, 14, 7).unwrap(),
            PathBuf::from("2026년").join("3월")
        );
        assert_eq!(
            format_date_subpath("yyMMdd-HHmm", 2026, 3, 5, 14, 7).unwrap(),
            PathBuf::from("260305-1407")
        );
    }

    #[test]
    fn rejects_traversal_leading_slashes_and_empty() {
        assert!(validate_date_folder_format("").is_err());
        assert!(validate_date_folder_format("   ").is_err());
        assert!(validate_date_folder_format("../yyyy-MM").is_err());
        assert!(validate_date_folder_format("yyyy/..").is_err());
        assert!(validate_date_folder_format("yyyy/./MM").is_err());
        assert!(validate_date_folder_format("/yyyy-MM").is_err());
        assert!(validate_date_folder_format("yyyy-MM\\").is_err());
        assert!(validate_date_folder_format("yyyy//MM").is_err());
        assert!(validate_date_folder_format(&"y".repeat(65)).is_err());
    }

    #[test]
    fn rejects_forbidden_chars_reserved_names_and_missing_date_token() {
        assert!(validate_date_folder_format("yyyy:MM").is_err());
        assert!(validate_date_folder_format("yyyy*MM").is_err());
        assert!(validate_date_folder_format("yyyy.\nMM").is_err());
        assert!(validate_date_folder_format("yyyy.").is_err());
        assert!(validate_date_folder_format("CON/yyyy").is_err());
        assert!(validate_date_folder_format("yyyy/nul.txt").is_err());
        assert!(validate_date_folder_format("Com3/MM").is_err());
        assert!(validate_date_folder_format("HH-mm").is_err());
        assert!(validate_date_folder_format("screenshots").is_err());
    }
}
