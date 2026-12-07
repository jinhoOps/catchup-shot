//! OCR 결과 줄 정리. OS와 무관한 순수 함수라 리눅스 CI에서도 테스트합니다.

/// 한 줄을 검색하기 좋은 모양으로 정리합니다.
///
/// Windows OCR은 일본어(와 중국어)를 글자마다 띄워서 돌려줍니다(`"設 定 を 保 存"`).
/// 그대로 두면 trigram 검색이 맞지 않으므로 다음 공백을 지웁니다.
///
/// - 양쪽이 모두 CJK 문자(한자, 히라가나, 가타카나, CJK 기호·구두점, 전각 문자)인 공백
/// - 한쪽이 CJK 문자이고 다른 쪽이 ASCII 숫자인 공백 (`"12 月"` → `"12月"`, `"100 円"` → `"100円"`)
///
/// 한글 사이 공백(띄어쓰기)과 라틴 단어 사이 공백은 그대로 둡니다.
/// 연속 공백은 하나로 줄이고 앞뒤 공백은 지웁니다.
pub fn normalize_line(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if !c.is_whitespace() {
            out.push(c);
            i += 1;
            continue;
        }
        // 공백 덩어리 [i, j)
        let mut j = i;
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        let prev = out.chars().next_back();
        let next = chars.get(j).copied();
        match (prev, next) {
            // 앞뒤 공백은 버립니다.
            (None, _) | (_, None) => {}
            (Some(a), Some(b)) if joins_without_space(a, b) => {}
            _ => out.push(' '),
        }
        i = j;
    }
    out
}

/// 여러 엔진이 읽은 줄들을 하나의 텍스트로 합칩니다.
///
/// 각 줄을 [`normalize_line`]으로 정리하고, 빈 줄과 이미 나온 줄(엔진 사이 중복 포함)은 버린 뒤
/// 처음 나온 순서대로 `\n`으로 잇습니다.
pub fn merge_lines<I, S>(lines: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for line in lines {
        let line = normalize_line(line.as_ref());
        if !line.is_empty() && seen.insert(line.clone()) {
            out.push(line);
        }
    }
    out.join("\n")
}

/// 두 글자 사이의 공백을 지워야 하는지.
fn joins_without_space(a: char, b: char) -> bool {
    let (ca, cb) = (is_cjk(a), is_cjk(b));
    (ca && (cb || b.is_ascii_digit())) || (cb && a.is_ascii_digit())
}

/// 띄어쓰기 없이 쓰는 CJK 문자인지. 한글은 띄어쓰기를 하므로 포함하지 않습니다.
fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x2E80..=0x2FDF     // CJK 부수 보충, 강희 부수
        | 0x3000..=0x303F   // CJK 기호·구두점 (、。「」〜 등)
        | 0x3040..=0x309F   // 히라가나
        | 0x30A0..=0x30FF   // 가타카나 (ー 포함)
        | 0x31F0..=0x31FF   // 가타카나 음성 확장
        | 0x3400..=0x4DBF   // CJK 통합 한자 확장 A
        | 0x4E00..=0x9FFF   // CJK 통합 한자
        | 0xF900..=0xFAFF   // CJK 호환 한자
        | 0xFF01..=0xFF60   // 전각 ASCII, 전각 괄호
        | 0xFF61..=0xFF9F   // 반각 가타카나·구두점
        | 0xFFE0..=0xFFE6   // 전각 기호 (￥ 등)
        | 0x20000..=0x3134F // CJK 통합 한자 확장 B~G
    )
}

#[cfg(test)]
mod tests {
    use super::{merge_lines, normalize_line};

    #[test]
    fn merge_drops_duplicates_and_blank_lines() {
        let ko = ["결제 완료", "Payment 12345", ""];
        let ja = ["Payment  12345", "支 払 い 完 了", "결제 완료"];
        assert_eq!(
            merge_lines(ko.iter().chain(ja.iter())),
            "결제 완료\nPayment 12345\n支払い完了"
        );
        assert_eq!(merge_lines(Vec::<String>::new()), "");
    }

    #[test]
    fn japanese_spaced_text_is_joined() {
        assert_eq!(
            normalize_line("フ ァ イ ル を 保 存 し ま し た"),
            "ファイルを保存しました"
        );
        assert_eq!(normalize_line("設 定 。 「 完 了 」"), "設定。「完了」");
    }

    #[test]
    fn chinese_spaced_text_is_joined() {
        assert_eq!(normalize_line("支 付 成 功"), "支付成功");
    }

    #[test]
    fn fullwidth_and_halfwidth_kana_are_joined() {
        assert_eq!(normalize_line("ＡＢＣ １２３ ｶ ﾀ ｶ ﾅ"), "ＡＢＣ１２３ｶﾀｶﾅ");
    }

    #[test]
    fn mixed_japanese_and_latin_keeps_latin_spaces() {
        assert_eq!(
            normalize_line("Windows の 設 定 を 開 く Open Settings"),
            "Windows の設定を開く Open Settings"
        );
    }

    #[test]
    fn digits_attach_to_cjk() {
        assert_eq!(normalize_line("2024 年 12 月 7 日"), "2024年12月7日");
        assert_eq!(normalize_line("価 格 1500 円"), "価格1500円");
        // 숫자끼리는 붙이지 않습니다.
        assert_eq!(normalize_line("12 34"), "12 34");
    }

    #[test]
    fn hangul_spaces_are_kept() {
        assert_eq!(
            normalize_line("결제 완료 되었습니다"),
            "결제 완료 되었습니다"
        );
        assert_eq!(normalize_line("2024년 12월 7일"), "2024년 12월 7일");
        // 한글과 한자 사이도 띄어쓰기로 봅니다.
        assert_eq!(normalize_line("대한 民國"), "대한 民國");
    }

    #[test]
    fn latin_text_is_untouched() {
        assert_eq!(
            normalize_line("Payment completed: 12345 USD"),
            "Payment completed: 12345 USD"
        );
    }

    #[test]
    fn whitespace_is_trimmed_and_collapsed() {
        assert_eq!(normalize_line("  결제   완료\t"), "결제 완료");
        assert_eq!(normalize_line("   "), "");
        assert_eq!(normalize_line(""), "");
    }
}
