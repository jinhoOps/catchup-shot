//! OCR 대상 언어 매칭과 선택 로직. OS API 없이 순수 함수로 작성해 어느 플랫폼에서나 테스트합니다.

/// 기본으로 함께 쓰는 OCR 언어(BCP-47). 설치된 것만 골라 이 순서대로 실행합니다.
pub const PRIMARY_LANGUAGES: [&str; 4] = ["ko", "ja", "zh-Hans", "zh-Hant"];

/// 기본 언어가 하나도 없을 때만 쓰는 대체 언어.
pub const FALLBACK_LANGUAGE: &str = "en";

/// OS에 설치된 OCR 언어 태그(`installed_tag`)가 우리가 찾는 대상(`target`)에 해당하는지 봅니다.
///
/// Windows의 언어 태그는 `zh-Hans-CN`, `zh-CN`, `zh_Hant_TW`, `en-US`처럼 지역·스크립트가 붙어 올 수 있어
/// 하위 태그를 대소문자 없이 구분합니다.
pub fn language_matches(installed_tag: &str, target: &str) -> bool {
    let mut subtags = installed_tag
        .split(['-', '_'])
        .filter(|part| !part.is_empty());
    let Some(primary) = subtags.next() else {
        return false;
    };
    let rest: Vec<&str> = subtags.collect();
    let has = |needle: &str| rest.iter().any(|s| s.eq_ignore_ascii_case(needle));

    if target.eq_ignore_ascii_case("ko") {
        primary.eq_ignore_ascii_case("ko")
    } else if target.eq_ignore_ascii_case("en") {
        primary.eq_ignore_ascii_case("en")
    } else if target.eq_ignore_ascii_case("ja") {
        primary.eq_ignore_ascii_case("ja")
    } else if target.eq_ignore_ascii_case("zh-Hans") {
        primary.eq_ignore_ascii_case("zh")
            && (has("hans") || (!has("hant") && (has("cn") || has("sg"))))
    } else if target.eq_ignore_ascii_case("zh-Hant") {
        primary.eq_ignore_ascii_case("zh")
            && (has("hant") || (!has("hans") && (has("tw") || has("hk") || has("mo"))))
    } else {
        installed_tag.eq_ignore_ascii_case(target)
    }
}

/// `installed` 목록에 `target` 언어가 설치돼 있는지.
pub fn is_language_installed<S: AsRef<str>>(installed: &[S], target: &str) -> bool {
    installed
        .iter()
        .any(|tag| language_matches(tag.as_ref(), target))
}

/// `available`에서 엔진에 넣을 언어의 인덱스를 [`PRIMARY_LANGUAGES`] 순서대로 고릅니다.
///
/// 각 대상 언어마다 처음 일치하는 하나만 고르고, 기본 언어가 하나도 없을 때만 [`FALLBACK_LANGUAGE`]를
/// 고릅니다.
pub fn pick_language_indices<S: AsRef<str>>(available: &[S]) -> Vec<usize> {
    let mut picked = Vec::new();
    for want in PRIMARY_LANGUAGES {
        if let Some(idx) = available
            .iter()
            .enumerate()
            .find(|(idx, tag)| !picked.contains(idx) && language_matches(tag.as_ref(), want))
            .map(|(idx, _)| idx)
        {
            picked.push(idx);
        }
    }
    if picked.is_empty()
        && let Some(idx) = available
            .iter()
            .position(|tag| language_matches(tag.as_ref(), FALLBACK_LANGUAGE))
    {
        picked.push(idx);
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick<'a>(available: &[&'a str]) -> Vec<&'a str> {
        pick_language_indices(available)
            .into_iter()
            .map(|i| available[i])
            .collect()
    }

    #[test]
    fn picks_korean_without_english_fallback() {
        assert_eq!(pick(&["en-US", "ko"]), vec!["ko"]);
    }

    #[test]
    fn picks_all_primary_languages_in_canonical_order() {
        assert_eq!(
            pick(&["fr-FR", "en-US", "zh-Hant-TW", "ja-JP", "zh-Hans-CN", "ko"]),
            vec!["ko", "ja-JP", "zh-Hans-CN", "zh-Hant-TW"]
        );
    }

    #[test]
    fn chinese_variants_do_not_cross_match() {
        for tag in [
            "zh-CN",
            "zh-SG",
            "zh-Hans",
            "zh-Hans-CN",
            "zh-Hans-SG",
            "zh_hans_cn",
        ] {
            assert!(language_matches(tag, "zh-Hans"), "{tag} -> zh-Hans");
            assert!(!language_matches(tag, "zh-Hant"), "{tag} !-> zh-Hant");
        }
        for tag in [
            "zh-TW",
            "zh-HK",
            "zh-MO",
            "zh-Hant",
            "zh-Hant-TW",
            "zh-Hant-HK",
            "zh_Hant_MO",
        ] {
            assert!(language_matches(tag, "zh-Hant"), "{tag} -> zh-Hant");
            assert!(!language_matches(tag, "zh-Hans"), "{tag} !-> zh-Hans");
        }
        assert!(!language_matches("zh", "zh-Hans"));
        assert!(!language_matches("zh", "zh-Hant"));
    }

    #[test]
    fn picks_only_first_matching_variant_per_target() {
        assert_eq!(
            pick(&["zh-Hans-CN", "zh-Hans-SG", "zh-Hant-TW", "zh-Hant-HK"]),
            vec!["zh-Hans-CN", "zh-Hant-TW"]
        );
    }

    #[test]
    fn chinese_only_suppresses_english_fallback() {
        assert_eq!(pick(&["en-US", "zh-Hans-CN"]), vec!["zh-Hans-CN"]);
        assert_eq!(pick(&["en-US", "zh-TW"]), vec!["zh-TW"]);
    }

    #[test]
    fn falls_back_to_english_only_when_no_primary_exists() {
        assert_eq!(pick(&["fr-FR", "en-US", "en-GB"]), vec!["en-US"]);
    }

    #[test]
    fn returns_empty_when_no_supported_language_exists() {
        assert!(pick(&["fr-FR", "de-DE"]).is_empty());
        assert!(pick(&[]).is_empty());
    }

    #[test]
    fn checks_installed_languages_by_target_tag() {
        let installed = ["ko-KR", "en-US", "zh-CN"];
        assert!(is_language_installed(&installed, "ko"));
        assert!(is_language_installed(&installed, "en"));
        assert!(is_language_installed(&installed, "zh-Hans"));
        assert!(!is_language_installed(&installed, "zh-Hant"));
        assert!(!is_language_installed(&installed, "ja"));
    }
}
