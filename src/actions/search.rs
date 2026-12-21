use super::ActionSpec;
/// Fuzzy score for EN + RU + wrong-layout command palette & keybinding search.
/// Higher score = better match; `None` = no match.
pub fn fuzzy_score_action(
    spec: &ActionSpec,
    query: &str,
    effective_key: Option<&str>,
) -> Option<i32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(1);
    }
    let q_en: String = q.chars().map(ru_to_latin).collect();
    let q_ru: String = q.chars().map(latin_to_ru).collect();

    let mut best: Option<i32> = None;
    for candidate_q in [q.as_str(), q_en.as_str(), q_ru.as_str()] {
        let mut fields: Vec<(&str, i32)> = vec![
            (spec.title, 120),
            (spec.title_en, 110),
            (spec.slash_command.unwrap_or(""), 105),
            (spec.keywords, 85),
            (spec.description, 60),
            (spec.category.label(), 55),
        ];
        if let Some(k) = effective_key {
            fields.push((k, 90));
        }
        for (text, weight) in fields {
            if text.is_empty() {
                continue;
            }
            if let Some(s) = fuzzy_score_text(text, candidate_q, weight) {
                best = Some(best.map_or(s, |b| b.max(s)));
            }
        }
    }
    best
}

fn fuzzy_score_text(text: &str, query: &str, weight: i32) -> Option<i32> {
    let hay = text.to_lowercase();
    if hay == query {
        return Some(weight + 200);
    }
    if hay.starts_with(query) {
        return Some(weight + 130);
    }
    if let Some(idx) = hay.find(query) {
        let boundary = idx == 0
            || hay[..idx]
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_alphanumeric());
        return Some(weight + if boundary { 100 } else { 70 } - (idx as i32).min(40));
    }

    // Subsequence match
    let mut qi = query.chars().peekable();
    let mut score = 0i32;
    let mut prev_matched = false;
    let mut prev_boundary = true;
    for ch in hay.chars() {
        if let Some(&qch) = qi.peek() {
            if ch == qch {
                score += if prev_matched {
                    18
                } else if prev_boundary {
                    14
                } else {
                    8
                };
                qi.next();
                prev_matched = true;
                prev_boundary = false;
                continue;
            }
        }
        prev_matched = false;
        prev_boundary = !ch.is_alphanumeric();
    }
    if qi.peek().is_none() {
        Some(weight / 2 + score)
    } else {
        None
    }
}

pub fn ru_to_latin(c: char) -> char {
    match c {
        'й' => 'q',
        'ц' => 'w',
        'у' => 'e',
        'к' => 'r',
        'е' => 't',
        'н' => 'y',
        'г' => 'u',
        'ш' => 'i',
        'щ' => 'o',
        'з' => 'p',
        'х' => '[',
        'ъ' => ']',
        'ф' => 'a',
        'ы' => 's',
        'в' => 'd',
        'а' => 'f',
        'п' => 'g',
        'р' => 'h',
        'о' => 'j',
        'л' => 'k',
        'д' => 'l',
        'ж' => ';',
        'э' => '\'',
        'я' => 'z',
        'ч' => 'x',
        'с' => 'c',
        'м' => 'v',
        'и' => 'b',
        'т' => 'n',
        'ь' => 'm',
        'б' => ',',
        'ю' => '.',
        'ё' => '`',
        other => other,
    }
}

pub fn latin_to_ru(c: char) -> char {
    match c {
        'q' => 'й',
        'w' => 'ц',
        'e' => 'у',
        'r' => 'к',
        't' => 'е',
        'y' => 'н',
        'u' => 'г',
        'i' => 'ш',
        'o' => 'щ',
        'p' => 'з',
        '[' => 'х',
        ']' => 'ъ',
        'a' => 'ф',
        's' => 'ы',
        'd' => 'в',
        'f' => 'а',
        'g' => 'п',
        'h' => 'р',
        'j' => 'о',
        'k' => 'л',
        'l' => 'д',
        ';' => 'ж',
        '\'' => 'э',
        'z' => 'я',
        'x' => 'ч',
        'c' => 'с',
        'v' => 'м',
        'b' => 'и',
        'n' => 'т',
        'm' => 'ь',
        ',' => 'б',
        '.' => 'ю',
        '`' => 'ё',
        other => other,
    }
}
