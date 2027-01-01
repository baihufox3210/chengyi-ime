use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub wrong_tones: bool,
    pub typo_fixing: bool,
    pub preedit_chars: usize,
    pub llm_idle: u64,
    /// Zero represents the explicit "auto" mode.
    pub llm_threads: i32,
    pub gpu_layers: u32,
    pub ghost_chars: usize,
    pub page_size: usize,
    pub history: bool,
    pub auto_space: bool,
    pub auto_casing: bool,
    pub auto_correct: bool,
}

pub const PREEDIT_CHARS_DEFAULT: usize = 20;
pub const PREEDIT_CHARS_MAX: usize = 50;
pub const GPU_LAYERS_ALL: u32 = 999;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            wrong_tones: true,
            typo_fixing: false,
            preedit_chars: PREEDIT_CHARS_DEFAULT,
            llm_idle: 300,
            llm_threads: 2,
            gpu_layers: GPU_LAYERS_ALL,
            ghost_chars: 8,
            page_size: 9,
            history: true,
            auto_space: true,
            auto_casing: true,
            auto_correct: true,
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
            "wrong_tones" | "typo_fixing" | "history" | "auto_space" | "auto_casing"
            | "auto_correct" => {
                let Some(flag) = parse_bool(value) else {
                    problems.push(format!("第 {at} 行的值不是 on 或 off：{value}"));
                    continue;
                };
                match key {
                    "wrong_tones" => settings.wrong_tones = flag,
                    "typo_fixing" => settings.typo_fixing = flag,
                    "auto_space" => settings.auto_space = flag,
                    "auto_casing" => settings.auto_casing = flag,
                    "auto_correct" => settings.auto_correct = flag,
                    _ => settings.history = flag,
                }
            }
            // Frontends trim right context before IPC, including at byte zero.
            "right_context" if matches!(value, "off" | "fast" | "full") => {}
            "right_context" => problems.push(format!(
                "第 {at} 行的右文設定必須是 off、fast 或 full：{value}"
            )),
            "preedit_chars" => match value.parse::<usize>() {
                Ok(n) if n <= PREEDIT_CHARS_MAX => settings.preedit_chars = n,
                _ => problems.push(format!(
                    "第 {at} 行的預選字數必須是 0 到 {PREEDIT_CHARS_MAX} 的整數：{value}"
                )),
            },
            "llm_idle" => match value.parse::<u64>() {
                Ok(n) if n <= 86_400 => settings.llm_idle = n,
                _ => problems.push(format!(
                    "第 {at} 行的模型閒置秒數必須是 0 到 86400 的整數：{value}"
                )),
            },
            "llm_threads" if value == "auto" => settings.llm_threads = 0,
            "llm_threads" => match value.parse::<i32>() {
                Ok(n) if (1..=64).contains(&n) => settings.llm_threads = n,
                _ => problems.push(format!(
                    "第 {at} 行的模型執行緒數必須是 auto 或 1 到 64 的整數：{value}"
                )),
            },
            "gpu_layers" => match value.parse::<u32>() {
                Ok(n) if n <= GPU_LAYERS_ALL => settings.gpu_layers = n,
                _ => problems.push(format!(
                    "第 {at} 行的 GPU 層數必須是 0 到 {GPU_LAYERS_ALL} 的整數：{value}"
                )),
            },
            "ghost_chars" => match value.parse::<usize>() {
                Ok(n) if n <= 32 => settings.ghost_chars = n,
                _ => problems.push(format!(
                    "第 {at} 行的續寫字數必須是 0 到 32 的整數：{value}"
                )),
            },
            "page_size" => match value.parse::<usize>() {
                Ok(n) if (1..=9).contains(&n) => settings.page_size = n,
                _ => problems.push(format!(
                    "第 {at} 行的每頁候選字數必須是 1 到 9 的整數：{value}"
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
    fn frontend_right_context_does_not_change_decoder_settings() {
        for mode in ["off", "fast", "full"] {
            let (s, errors) = parse(&format!("right_context = {mode} # test"));
            assert!(errors.is_empty());
            assert_eq!(s, Settings::default());
        }
        assert_eq!(parse("right_context = unknown").1.len(), 1);
    }

    #[test]
    fn advanced_settings_default_and_parse_at_both_limits() {
        let (defaults, errors) = parse("");
        assert!(errors.is_empty());
        assert_eq!(defaults.llm_idle, 300);
        assert_eq!(defaults.llm_threads, 2);
        assert_eq!(defaults.gpu_layers, 999);
        assert_eq!(defaults.ghost_chars, 8);
        assert_eq!(defaults.page_size, 9);
        assert!(defaults.history);

        for (idle, threads, layers, ghost, page, history) in
            [(0, 1, 0, 0, 1, false), (86_400, 64, 999, 32, 9, true)]
        {
            let label = if history { "on" } else { "off" };
            let (settings, errors) = parse(&format!(
                "llm_idle = {idle}\nllm_threads = {threads}\ngpu_layers = {layers}\n\
                 ghost_chars = {ghost}\npage_size = {page}\nhistory = {label} # test\n"
            ));
            assert!(errors.is_empty(), "{errors:?}");
            assert_eq!(
                settings,
                Settings {
                    llm_idle: idle,
                    llm_threads: threads,
                    gpu_layers: layers,
                    ghost_chars: ghost,
                    page_size: page,
                    history,
                    ..defaults
                }
            );
        }
    }

    #[test]
    fn invalid_advanced_settings_keep_last_valid_value() {
        let valid = "llm_idle = 0\nllm_threads = 2\ngpu_layers = 0\n\
                     ghost_chars = 0\npage_size = 5\nhistory = off\n";
        let (expected, errors) = parse(valid);
        assert!(errors.is_empty());
        let (settings, errors) = parse(&format!(
            "{valid}llm_idle = 86401\nllm_threads = 0\ngpu_layers = 1000\n\
             ghost_chars = 33\npage_size = 0\nhistory = maybe\n"
        ));
        assert_eq!(errors.len(), 6);
        assert_eq!(settings, expected);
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
