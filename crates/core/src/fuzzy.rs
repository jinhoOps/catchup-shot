//! OCR 오독을 감안한 한글 근사 검색.
//!
//! Windows OCR은 흐리거나 굵은 글씨에서 모양이 비슷한 자모를 바꿔 읽습니다
//! (예: 만화 컷의 "무량공처"를 "무랑공서"로, ㅑ→ㅏ, ㅊ→ㅅ). 그러면 정확히 일치하는 검색으로는 찾지 못합니다.
//!
//! 그래서 한글이 3음절 이상인 질의는 음절을 자모로 풀어 편집 거리로 비교합니다. 모양이 비슷한 자모끼리 바뀐 것은
//! 반만 칩니다. 띄어쓰기는 OCR마다 달라서 양쪽 모두 무시합니다. 정확한 검색 결과가 모자랄 때만 뒤에 붙여 씁니다.

/// 편집 한 번의 비용. 모양이 비슷한 자모끼리 바뀐 것은 [`SIMILAR`]만 칩니다.
const FULL: u32 = 2;
const SIMILAR: u32 = 1;

/// 근사 검색을 쓰는 최소 한글 음절 수. 이보다 짧으면 엉뚱한 결과가 너무 많이 걸립니다.
const MIN_SYLLABLES: usize = 3;

const CHO: [char; 19] = [
    'ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ',
    'ㅌ', 'ㅍ', 'ㅎ',
];
const JUNG: [char; 21] = [
    'ㅏ', 'ㅐ', 'ㅑ', 'ㅒ', 'ㅓ', 'ㅔ', 'ㅕ', 'ㅖ', 'ㅗ', 'ㅘ', 'ㅙ', 'ㅚ', 'ㅛ', 'ㅜ', 'ㅝ', 'ㅞ',
    'ㅟ', 'ㅠ', 'ㅡ', 'ㅢ', 'ㅣ',
];
/// 받침. 0번은 받침 없음입니다.
const JONG: [Option<char>; 28] = [
    None,
    Some('ㄱ'),
    Some('ㄲ'),
    Some('ㄳ'),
    Some('ㄴ'),
    Some('ㄵ'),
    Some('ㄶ'),
    Some('ㄷ'),
    Some('ㄹ'),
    Some('ㄺ'),
    Some('ㄻ'),
    Some('ㄼ'),
    Some('ㄽ'),
    Some('ㄾ'),
    Some('ㄿ'),
    Some('ㅀ'),
    Some('ㅁ'),
    Some('ㅂ'),
    Some('ㅄ'),
    Some('ㅅ'),
    Some('ㅆ'),
    Some('ㅇ'),
    Some('ㅈ'),
    Some('ㅊ'),
    Some('ㅋ'),
    Some('ㅌ'),
    Some('ㅍ'),
    Some('ㅎ'),
];

/// 근사 검색용으로 준비한 질의.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuzzyQuery {
    jamo: Vec<char>,
    max_cost: u32,
    /// 질의의 한글 음절(중복 없이). 빠른 거르기에 씁니다.
    syllables: Vec<char>,
    /// 허용 비용 안에서 일치하려면 텍스트에 그대로 남아 있어야 하는 질의 음절 수.
    min_present: usize,
}

/// 한 줄 안에서 찾은 근사 일치. 위치는 그 줄의 글자(`char`) 단위입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FuzzyMatch {
    /// 편집 비용. 작을수록 가깝습니다(0은 띄어쓰기만 다른 일치).
    pub cost: u32,
    /// 일치 구간의 첫 글자.
    pub start: usize,
    /// 일치 구간의 글자 수.
    pub len: usize,
}

impl FuzzyQuery {
    /// 근사 검색을 쓸 만한 질의면 준비해서 돌려줍니다. 한글이 3음절 미만이면 `None`입니다.
    pub fn new(query: &str) -> Option<Self> {
        let syllables = query.chars().filter(|&c| is_syllable(c)).count();
        if syllables < MIN_SYLLABLES {
            return None;
        }
        // 3음절은 비슷한 자모 하나, 4–5음절은 자모 하나, 6음절부터는 조금 더 허용합니다.
        let max_cost = match syllables {
            3 => SIMILAR,
            4 | 5 => FULL,
            _ => FULL + SIMILAR,
        };
        let jamo = tokens(&query.chars().collect::<Vec<_>>())
            .into_iter()
            .map(|(token, _)| token)
            .collect();
        let mut distinct: Vec<char> = query.chars().filter(|&c| is_syllable(c)).collect();
        distinct.sort_unstable();
        distinct.dedup();
        // 비용 1(비슷한 자모)이든 2(그 밖의 편집)든 편집 한 번은 음절 하나만 바꿉니다. 그러니 허용 비용만큼을 뺀
        // 나머지 음절은 텍스트에 그대로 있어야 합니다.
        let min_present = syllables
            .saturating_sub(max_cost as usize)
            .min(distinct.len())
            .max(1);
        Some(Self {
            jamo,
            max_cost,
            syllables: distinct,
            min_present,
        })
    }

    /// 일치할 가능성이 있는지 빠르게 봅니다. `false`면 확실히 일치하지 않습니다.
    fn may_match(&self, text: &str) -> bool {
        self.syllables
            .iter()
            .filter(|&&c| text.contains(c))
            .take(self.min_present)
            .count()
            >= self.min_present
    }

    /// `text`의 줄들 중 가장 가까운 일치의 비용. 허용 범위 안에 없으면 `None`입니다.
    pub fn best_cost(&self, text: &str) -> Option<u32> {
        if !self.may_match(text) {
            return None;
        }
        text.split(['\n', '\r'])
            .filter(|line| self.may_match(line))
            .filter_map(|line| self.find_in_line(&line.chars().collect::<Vec<_>>()))
            .map(|m| m.cost)
            .min()
    }

    /// 한 줄(글자 배열)에서 가장 가까운 일치를 찾습니다. 비용이 같으면 앞쪽입니다.
    pub fn find_in_line(&self, line: &[char]) -> Option<FuzzyMatch> {
        let text = tokens(line);
        let m = self.jamo.len();
        if m == 0 || text.is_empty() {
            return None;
        }
        // Sellers 알고리즘: 텍스트 어디서 시작해도 되는 편집 거리. `start`는 일치가 시작된 토큰 번호입니다.
        let mut cost: Vec<u32> = (0..=m as u32).map(|i| i * FULL).collect();
        let mut start: Vec<usize> = vec![0; m + 1];
        let mut best: Option<(u32, usize, usize)> = None;
        for (j, &(t, _)) in text.iter().enumerate() {
            let (mut diag, mut diag_start) = (cost[0], start[0]);
            cost[0] = 0;
            start[0] = j + 1;
            for i in 1..=m {
                let (up, up_start) = (cost[i], start[i]);
                let options = [
                    (diag + substitution(self.jamo[i - 1], t), diag_start),
                    (up + FULL, up_start),
                    (cost[i - 1] + FULL, start[i - 1]),
                ];
                let (c, s) = options
                    .into_iter()
                    .min_by_key(|&(c, _)| c)
                    .unwrap_or((u32::MAX, 0));
                diag = up;
                diag_start = up_start;
                cost[i] = c;
                start[i] = s;
            }
            if cost[m] <= self.max_cost && best.is_none_or(|(c, _, _)| cost[m] < c) {
                best = Some((cost[m], start[m], j));
            }
        }
        let (cost, first, last) = best?;
        let first = text.get(first).map_or(line.len(), |&(_, at)| at);
        let last = text[last].1;
        Some(FuzzyMatch {
            cost,
            start: first.min(last),
            len: last.saturating_sub(first) + 1,
        })
    }
}

/// 정확히 일치하는 줄이 없을 때 쓰는 검색 결과 문구. [`crate::snippet`]과 같은 모양으로 자릅니다.
pub fn fuzzy_snippet(text: &str, query: &str, max_chars: usize) -> Option<String> {
    let fuzzy = FuzzyQuery::new(query)?;
    if max_chars == 0 {
        return None;
    }
    let (chars, found) = text
        .split(['\n', '\r'])
        .map(|line| line.trim().chars().collect::<Vec<_>>())
        .filter_map(|chars| {
            let found = fuzzy.find_in_line(&chars)?;
            Some((chars, found))
        })
        .min_by_key(|(_, found)| found.cost)?;
    Some(crate::cut_around(&chars, found.start, found.len, max_chars))
}

/// 글자를 비교용 토큰으로 풉니다: 한글 음절은 자모로, 다른 글자는 소문자로. 띄어쓰기는 버립니다.
/// 각 토큰에 원래 글자 위치를 붙입니다.
fn tokens(chars: &[char]) -> Vec<(char, usize)> {
    let mut out = Vec::with_capacity(chars.len() * 3);
    for (at, &c) in chars.iter().enumerate() {
        if c.is_whitespace() {
            continue;
        }
        if is_syllable(c) {
            let index = c as u32 - 0xAC00;
            let jong = (index % 28) as usize;
            let jung = ((index / 28) % 21) as usize;
            let cho = (index / 28 / 21) as usize;
            out.push((CHO[cho], at));
            out.push((JUNG[jung], at));
            if let Some(final_consonant) = JONG[jong] {
                out.push((final_consonant, at));
            }
        } else {
            out.extend(c.to_lowercase().map(|lower| (lower, at)));
        }
    }
    out
}

fn is_syllable(c: char) -> bool {
    ('\u{AC00}'..='\u{D7A3}').contains(&c)
}

fn substitution(a: char, b: char) -> u32 {
    if a == b {
        0
    } else if similar_group(a).is_some() && similar_group(a) == similar_group(b) {
        SIMILAR
    } else {
        FULL
    }
}

/// OCR이 자주 헷갈리는, 모양이 비슷한 자모 묶음 번호. 같은 묶음 안에서 바뀐 것은 [`SIMILAR`]만 칩니다.
/// 검색할 때 칸마다 부르므로 표 조회로 둡니다.
fn similar_group(c: char) -> Option<u8> {
    Some(match c {
        'ㅏ' | 'ㅑ' => 0,
        'ㅓ' | 'ㅕ' => 1,
        'ㅗ' | 'ㅛ' => 2,
        'ㅜ' | 'ㅠ' => 3,
        'ㅐ' | 'ㅒ' | 'ㅔ' | 'ㅖ' => 4,
        'ㅅ' | 'ㅆ' | 'ㅈ' | 'ㅉ' | 'ㅊ' => 5,
        'ㄱ' | 'ㄲ' | 'ㅋ' => 6,
        'ㄷ' | 'ㄸ' | 'ㅌ' => 7,
        'ㅂ' | 'ㅃ' => 8,
        'ㅇ' | 'ㅎ' => 9,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cost(query: &str, text: &str) -> Option<u32> {
        FuzzyQuery::new(query)?.best_cost(text)
    }

    #[test]
    fn short_or_non_korean_queries_are_not_fuzzy() {
        assert!(FuzzyQuery::new("결제").is_none());
        assert!(FuzzyQuery::new("invoice").is_none());
        assert!(FuzzyQuery::new("無量空処").is_none());
        assert!(FuzzyQuery::new("결제 완료").is_some());
    }

    #[test]
    fn finds_ocr_misreads_of_similar_jamo() {
        // 만화 컷 OCR: ㅑ→ㅏ, ㅊ→ㅅ (비슷한 자모 두 개)
        assert_eq!(cost("무량공처", "'무랑공서"), Some(2));
        // 3음절은 비슷한 자모 하나까지
        assert_eq!(cost("영수증", "엉수증 번호"), Some(1));
    }

    #[test]
    fn ignores_spacing_on_both_sides() {
        assert_eq!(cost("무량공처", "무량 공처"), Some(0));
        assert_eq!(cost("결제 완료", "주문이 결제완료되었습니다"), Some(0));
    }

    #[test]
    fn rejects_unrelated_text() {
        assert_eq!(cost("무량공처", "무료 배송 처리"), None);
        assert_eq!(cost("무량공처", "결제 완료"), None);
        // 3음절에서 모양이 다른 자모가 바뀌면 받지 않습니다.
        assert_eq!(cost("영수증", "양수증"), None);
    }

    #[test]
    fn picks_the_closest_line() {
        let text = "무랑공서\n무량공처 맞음";
        assert_eq!(cost("무량공처", text), Some(0));
    }

    #[test]
    fn match_span_points_at_original_characters() {
        let q = FuzzyQuery::new("무량공처").unwrap();
        let line: Vec<char> = "대사: '무랑 공서' 끝".chars().collect();
        let m = q.find_in_line(&line).unwrap();
        let found: String = line[m.start..m.start + m.len].iter().collect();
        assert_eq!(found, "무랑 공서");
    }

    #[test]
    fn fuzzy_snippet_cuts_around_the_match() {
        assert_eq!(
            fuzzy_snippet("머리말\n'무랑공서", "무량공처", 40).as_deref(),
            Some("'무랑공서")
        );
        assert_eq!(fuzzy_snippet("결제 완료", "무량공처", 40), None);
    }
}
