pub fn format_duration_secs(total_secs: u64) -> String {
    if total_secs < 60 {
        format!("{total_secs}s")
    } else if total_secs < 3600 {
        format!("{}m {:02}s", total_secs / 60, total_secs % 60)
    } else {
        format!(
            "{}h {:02}m {:02}s",
            total_secs / 3600,
            (total_secs % 3600) / 60,
            total_secs % 60
        )
    }
}

pub fn format_duration_f32(secs: f32) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "0.0s".to_string();
    }
    if (secs * 10.0).round() as u64 >= 600 {
        format_duration_secs(secs.round() as u64)
    } else {
        format!("{secs:.1}s")
    }
}

pub fn ru_plural<'a>(n: usize, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    if (11..=14).contains(&(n % 100)) {
        return many;
    }
    match n % 10 {
        1 => one,
        2..=4 => few,
        _ => many,
    }
}

pub fn format_tool_calls_count(n: usize) -> String {
    format!(
        "{n} {}",
        ru_plural(
            n,
            "вызов инструмента",
            "вызова инструментов",
            "вызовов инструментов"
        )
    )
}

pub fn format_tool_calls_short(n: usize) -> String {
    format!("{n} {}", ru_plural(n, "вызов", "вызова", "вызовов"))
}

pub fn format_error_count(n: usize) -> String {
    format!("{n} {}", ru_plural(n, "ошибка", "ошибки", "ошибок"))
}

pub fn format_cancelled_count(n: usize) -> String {
    format!("{n} {}", ru_plural(n, "отменён", "отменены", "отменено"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_duration_secs_boundaries() {
        let cases = [
            (0, "0s"),
            (1, "1s"),
            (59, "59s"),
            (60, "1m 00s"),
            (61, "1m 01s"),
            (90, "1m 30s"),
            (183, "3m 03s"),
            (1027, "17m 07s"),
            (3599, "59m 59s"),
            (3600, "1h 00m 00s"),
            (3665, "1h 01m 05s"),
        ];
        for (secs, expected) in cases {
            assert_eq!(format_duration_secs(secs), expected, "secs={secs}");
        }
    }

    #[test]
    fn test_format_duration_f32() {
        assert_eq!(format_duration_f32(0.0), "0.0s");
        assert_eq!(format_duration_f32(2.4), "2.4s");
        assert_eq!(format_duration_f32(59.4), "59.4s");
        assert_eq!(format_duration_f32(59.96), "1m 00s");
        assert_eq!(format_duration_f32(60.0), "1m 00s");
        assert_eq!(format_duration_f32(183.2), "3m 03s");
        assert_eq!(format_duration_f32(3665.0), "1h 01m 05s");
        assert_eq!(format_duration_f32(f32::NAN), "0.0s");
        assert_eq!(format_duration_f32(-1.0), "0.0s");
    }

    #[test]
    fn test_ru_plural_and_counts() {
        let cases = [
            (1, "one"),
            (2, "few"),
            (3, "few"),
            (4, "few"),
            (5, "many"),
            (11, "many"),
            (12, "many"),
            (14, "many"),
            (21, "one"),
            (22, "few"),
            (112, "many"),
            (129, "many"),
        ];
        for (n, expected) in cases {
            assert_eq!(ru_plural(n, "one", "few", "many"), expected, "n={n}");
        }

        assert_eq!(format_tool_calls_count(1), "1 вызов инструмента");
        assert_eq!(format_tool_calls_count(2), "2 вызова инструментов");
        assert_eq!(format_tool_calls_count(11), "11 вызовов инструментов");
        assert_eq!(format_tool_calls_count(21), "21 вызов инструмента");

        assert_eq!(format_tool_calls_short(1), "1 вызов");
        assert_eq!(format_tool_calls_short(4), "4 вызова");
        assert_eq!(format_tool_calls_short(12), "12 вызовов");

        assert_eq!(format_error_count(1), "1 ошибка");
        assert_eq!(format_error_count(3), "3 ошибки");
        assert_eq!(format_error_count(14), "14 ошибок");

        assert_eq!(format_cancelled_count(1), "1 отменён");
        assert_eq!(format_cancelled_count(22), "22 отменены");
        assert_eq!(format_cancelled_count(129), "129 отменено");
    }
}
