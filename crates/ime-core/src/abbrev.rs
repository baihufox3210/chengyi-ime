use rustc_hash::FxHashMap;

// 預留空間給同一次回應的預編輯、其他候選及後續輸入。
pub const MAX_ABBREV_OUTPUT_BYTES: usize = ime_protocol::MAX_STR_LEN / 4;

#[derive(Debug, Default)]
pub struct AbbrevTable {
    map: FxHashMap<String, String>,
}

impl AbbrevTable {
    /// 由 `(觸發字, 輸出)` 建表；觸發字重複時，先出現者勝。
    pub fn new(pairs: impl IntoIterator<Item = (String, String)>) -> Self {
        let mut map = FxHashMap::default();
        for (trigger, output) in pairs {
            if trigger.is_empty() || output.is_empty() || output.len() > MAX_ABBREV_OUTPUT_BYTES {
                continue;
            }
            map.entry(trigger).or_insert(output);
        }
        AbbrevTable { map }
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn get(&self, trigger: &str) -> Option<&str> {
        self.map.get(trigger).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_up_exact_triggers() {
        let t = AbbrevTable::new([
            (";mail".to_string(), "me@example.com".to_string()),
            ("shrug".to_string(), "¯\\_(ツ)_/¯".to_string()),
        ]);
        assert_eq!(t.get(";mail"), Some("me@example.com"));
        assert_eq!(t.get("shrug"), Some("¯\\_(ツ)_/¯"));
        assert_eq!(t.get("mail"), None);
        assert_eq!(t.get(";MAIL"), None, "大小寫須完全相符");
    }

    #[test]
    fn first_trigger_wins_and_blanks_are_dropped() {
        let t = AbbrevTable::new([
            ("tm".to_string(), "™".to_string()),
            ("tm".to_string(), "ⓉⓂ".to_string()),
            (String::new(), "x".to_string()),
            ("y".to_string(), String::new()),
        ]);
        assert_eq!(t.get("tm"), Some("™"));
        assert_eq!(t.get(""), None);
        assert_eq!(t.get("y"), None);
    }

    #[test]
    fn an_empty_table_reports_empty() {
        assert!(AbbrevTable::default().is_empty());
        assert!(AbbrevTable::new([]).is_empty());
    }
}
