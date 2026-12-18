use std::collections::{HashMap, HashSet};

pub const GRID_COLUMNS: usize = 6;
pub const GRID_PAGE_SIZE: usize = GRID_COLUMNS * 4;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SymbolPalettes {
    entries: HashMap<char, Vec<(String, String)>>,
}

impl SymbolPalettes {
    pub fn extend(&mut self, shortcut: char, entries: impl IntoIterator<Item = (String, String)>) {
        if shortcut.is_ascii_alphabetic() {
            self.entries
                .entry(shortcut.to_ascii_lowercase())
                .or_default()
                .extend(
                    entries
                        .into_iter()
                        .map(|(text, keywords)| (text, keywords.to_lowercase())),
                );
        }
    }

    pub(crate) fn contains(&self, shortcut: char) -> bool {
        self.entries
            .get(&shortcut)
            .is_some_and(|entries| !entries.is_empty())
    }

    pub(crate) fn matches(&self, shortcut: char, query: &str) -> Vec<String> {
        let mut seen = HashSet::new();
        self.entries
            .get(&shortcut)
            .into_iter()
            .flatten()
            .filter(|(text, keywords)| {
                query
                    .split_whitespace()
                    .all(|word| keywords.contains(word) || text.contains(word))
            })
            .filter(|(text, _)| seen.insert(text))
            .map(|(text, _)| text.clone())
            .collect()
    }
}
