use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub wrong_tones: bool,
    pub typo_fixing: bool,
    pub preedit_chars: usize,
}

pub const PREEDIT_CHARS_DEFAULT: usize = 20;
pub const PREEDIT_CHARS_MAX: usize = 50;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            wrong_tones: true,
            typo_fixing: false,
            preedit_chars: PREEDIT_CHARS_DEFAULT,
        }
    }
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "true" | "on" | "yes" | "1" => Some(true),
        "false" | "off" | "no" | "0" => Some(false),
        _ => None,
    }
}

pub fn parse(src: &str) -> (Settings, Vec<String>) {
    let mut settings = Settings::default();
    let mut problems = Vec::new();
    for (i, raw) in src.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let at = i + 1;
        let Some((key, value)) = line.split_once('=') else {
            problems.push(format!("第 {at} 行缺少 =：{line}"));
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "wrong_tones" | "typo_fixing" => {
                let Some(flag) = parse_bool(value) else {
                    problems.push(format!("第 {at} 行的值不是 on 或 off：{value}"));
                    continue;
                };
                if key == "wrong_tones" {
                    settings.wrong_tones = flag;
                } else {
                    settings.typo_fixing = flag;
                }
            }
            "preedit_chars" => match value.parse::<usize>() {
                Ok(n) if n <= PREEDIT_CHARS_MAX => settings.preedit_chars = n,
                _ => problems.push(format!(
                    "第 {at} 行的預選字數必須是 0 到 {PREEDIT_CHARS_MAX} 的整數：{value}"
                )),
            },
            _ => problems.push(format!("第 {at} 行有不認得的設定：{key}")),
        }
    }
    (settings, problems)
}

/// Reads a file; `Ok(None)` means it does not exist.
pub fn read_optional(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(src) => Ok(Some(src)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn load(path: &Path) -> (Settings, Vec<String>) {
    match std::fs::read_to_string(path) {
        Ok(src) => parse(&src),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Settings::default(), Vec::new()),
        Err(e) => (
            Settings::default(),
            vec![format!("讀取 {} 失敗：{e}", path.display())],
        ),
    }
}

pub type Weights = HashMap<String, f32>;

pub fn parse_weights(src: &str) -> (Weights, Vec<String>) {
    let mut weights = Weights::new();
    let mut problems = Vec::new();
    for (i, raw) in src.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let at = i + 1;
        let mut cols = line.split_whitespace();
        let (Some(word), Some(factor), None) = (cols.next(), cols.next(), cols.next()) else {
            problems.push(format!("第 {at} 行要寫成「詞 倍率」：{line}"));
            continue;
        };
        match factor.parse::<f32>() {
            Ok(f) if f.is_finite() && f > 0.0 => {
                weights.insert(word.to_string(), f.ln());
            }
            _ => problems.push(format!("第 {at} 行的倍率必須是大於 0 的數字：{factor}")),
        }
    }
    (weights, problems)
}

pub fn load_weights(path: &Path) -> (Weights, Vec<String>) {
    match std::fs::read_to_string(path) {
        Ok(src) => parse_weights(&src),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Weights::new(), Vec::new()),
        Err(e) => (
            Weights::new(),
            vec![format!("無法讀取 {}：{e}", path.display())],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_are_multipliers_stored_as_log_boosts() {
        let (w, problems) = parse_weights("哼 5\n# 註解\n亨\t0.5 # 行尾\n");
        assert!(problems.is_empty());
        assert!((w["哼"] - 5f32.ln()).abs() < 1e-6);
        assert!(w["亨"] < 0.0);
    }

    #[test]
    fn bad_weight_lines_are_reported_and_ignored() {
        let (w, problems) = parse_weights("哼\n亨 0\n風 abc\n好 2 3\n行 2\n");
        assert_eq!(problems.len(), 4);
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn tone_tolerance_is_on_and_typo_fixing_is_off_by_default() {
        let d = Settings::default();
        assert_eq!(parse("").0, d);
        assert!(d.wrong_tones && !d.typo_fixing);
    }

    #[test]
    fn each_switch_can_be_flipped() {
        let (s, problems) = parse("wrong_tones=false\n# 註解\ntypo_fixing = 1 # 行尾註解\n");
        assert!(problems.is_empty());
        assert_eq!(
            s,
            Settings {
                wrong_tones: false,
                typo_fixing: true,
                ..Settings::default()
            }
        );
    }

    #[test]
    fn preedit_chars_defaults_to_twenty_and_takes_a_number_within_range() {
        assert_eq!(Settings::default().preedit_chars, 20);
        let (s, problems) = parse("preedit_chars = 12\n");
        assert!(problems.is_empty());
        assert_eq!(s.preedit_chars, 12);
        let (s, problems) = parse("preedit_chars = 0\n");
        assert!(problems.is_empty());
        assert_eq!(s.preedit_chars, 0);
        let (s, problems) = parse("preedit_chars = 51\npreedit_chars = many\npreedit_chars = on\n");
        assert_eq!(problems.len(), 3);
        assert_eq!(s.preedit_chars, 20);
    }

    #[test]
    fn bad_lines_are_reported_and_ignored() {
        let (s, problems) =
            parse("wrong_tones = maybe\nunknown = on\nno equals\nwrong_tones = off\n");
        assert_eq!(problems.len(), 3);
        assert!(!s.wrong_tones);
        assert!(problems[0].contains("第 1 行"));
    }

    #[test]
    fn a_missing_file_means_defaults_without_complaint() {
        let (s, problems) = load(Path::new("/nonexistent/chengyi-ime/config"));
        assert_eq!(s, Settings::default());
        assert!(problems.is_empty());
    }
}
