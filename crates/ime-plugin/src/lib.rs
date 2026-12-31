use ime_core::Dachen;
use ime_core::abbrev::MAX_ABBREV_OUTPUT_BYTES;
use ime_core::keymap::can_start_preedit;
use ime_core::syllable::Syllable;
use std::collections::HashSet;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Component, Path, PathBuf};

const PLUGINS_DIR: &str = "plugins";
const MANIFEST: &str = "plugin.conf";

/// Largest plugin file that will be read.
const MAX_PLUGIN_FILE_BYTES: u64 = 1024 * 1024;
const DEFAULT_FREQ: u32 = 1;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    pub palettes: Vec<(char, String)>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub enabled: bool,
    pub dictionary: Option<String>,
    pub phrases: Option<String>,
    pub symbols: Option<String>,
    pub macros: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedPlugin {
    pub name: String,
    pub description: Option<String>,
    pub words: usize,
    pub sentences: usize,
    pub abbrevs: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plugins {
    pub words: Vec<(String, String, u32)>,
    pub sentences: Vec<String>,
    pub abbrevs: Vec<(String, String)>,
    pub palettes: ime_core::palette::SymbolPalettes,
    pub loaded: Vec<LoadedPlugin>,
    pub problems: Vec<String>,
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "true" | "on" | "yes" | "1" => Some(true),
        "false" | "off" | "no" | "0" => Some(false),
        _ => None,
    }
}

pub fn parse_manifest(src: &str) -> (Manifest, Vec<String>) {
    let mut m = Manifest {
        enabled: true,
        ..Manifest::default()
    };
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
        if value.is_empty() {
            problems.push(format!("第 {at} 行的 {key} 沒有值"));
            continue;
        }
        match key {
            "name" => m.name = Some(value.to_string()),
            "description" => m.description = Some(value.to_string()),
            "enabled" => match parse_bool(value) {
                Some(b) => m.enabled = b,
                None => problems.push(format!("第 {at} 行的 enabled 不是 on 或 off：{value}")),
            },
            "dictionary" => m.dictionary = Some(value.to_string()),
            "phrases" => m.phrases = Some(value.to_string()),
            "symbols" => m.symbols = Some(value.to_string()),
            "macros" => m.macros = Some(value.to_string()),
            "emoji" => m.palettes.push(('e', value.to_owned())),
            "kaomoji" => m.palettes.push(('k', value.to_owned())),
            key if key.starts_with("palette.") => {
                let mut shortcut = key["palette.".len()..].chars();
                match (shortcut.next(), shortcut.next()) {
                    (Some(ch), None) if ch.is_ascii_alphabetic() => {
                        m.palettes.push((ch.to_ascii_lowercase(), value.to_owned()));
                    }
                    _ => problems.push(format!("第 {at} 行的面板快捷鍵必須是單一英文字母")),
                }
            }
            _ => problems.push(format!("第 {at} 行有不認得的設定：{key}")),
        }
    }
    (m, problems)
}

fn data_lines(src: &str) -> impl Iterator<Item = (usize, &str)> {
    src.lines().enumerate().filter_map(|(i, line)| {
        let t = line.trim();
        (!t.is_empty() && !t.starts_with('#')).then_some((i + 1, line))
    })
}

pub fn parse_dictionary(src: &str) -> (Vec<(String, String, u32)>, Vec<String>) {
    let mut out = Vec::new();
    let mut problems = Vec::new();
    for (at, line) in data_lines(src) {
        let mut cols = line.split('\t').map(str::trim);
        let (Some(text), Some(zhuyin)) = (cols.next(), cols.next()) else {
            problems.push(format!("第 {at} 行要寫成「詞<TAB>注音」：{line}"));
            continue;
        };
        if zhuyin.is_empty() || text.is_empty() {
            problems.push(format!("第 {at} 行的詞或注音是空的"));
            continue;
        }
        let freq = match cols.next() {
            None => DEFAULT_FREQ,
            Some(f) => match f.parse::<u32>() {
                Ok(n) if n > 0 => n,
                _ => {
                    problems.push(format!("第 {at} 行的頻率必須是正整數：{f}"));
                    continue;
                }
            },
        };
        if cols.next().is_some() {
            problems.push(format!("第 {at} 行有多餘欄位"));
            continue;
        }
        let syllables = zhuyin.split_whitespace();
        if syllables.clone().count() != text.chars().count()
            || !syllables
                .into_iter()
                .all(|s| Syllable::parse(s).is_some_and(|y| y.is_valid()))
        {
            problems.push(format!("第 {at} 行的注音無效，或音節數與詞的字數不同"));
            continue;
        }
        out.push((zhuyin.to_string(), text.to_string(), freq));
    }
    (out, problems)
}

pub fn parse_phrases(src: &str) -> Vec<String> {
    data_lines(src).map(|(_, l)| l.trim().to_string()).collect()
}

pub fn parse_abbrevs(src: &str) -> (Vec<(String, String)>, Vec<String>) {
    let mut out = Vec::new();
    let mut problems = Vec::new();
    for (at, line) in data_lines(src) {
        let Some((trigger, output)) = line
            .split_once('\t')
            .filter(|(_, output)| !output.contains('\t'))
        else {
            problems.push(format!("第 {at} 行要寫成「觸發字<TAB>輸出」"));
            continue;
        };
        let (trigger, output) = (trigger.trim(), output.trim());
        if trigger.is_empty() || output.is_empty() {
            problems.push(format!("第 {at} 行的觸發字或輸出是空的"));
            continue;
        }
        if !trigger.starts_with(|ch| can_start_preedit(&Dachen, ch))
            || !trigger
                .bytes()
                .all(|ch| ch == b' ' || ch.is_ascii_graphic())
        {
            problems.push(format!("第 {at} 行的觸發字無法用大千鍵盤開始或繼續組字"));
            continue;
        }
        if output.len() > MAX_ABBREV_OUTPUT_BYTES || output.chars().any(char::is_control) {
            problems.push(format!(
                "第 {at} 行的輸出不得含控制字元，長度上限為 {MAX_ABBREV_OUTPUT_BYTES} 位元組"
            ));
            continue;
        }
        out.push((trigger.to_string(), output.to_string()));
    }
    (out, problems)
}

/// Palette shortcuts that `Plugins::load` would register, read from the manifests alone.
pub fn palette_shortcuts(roots: &[PathBuf]) -> Vec<char> {
    let mut shortcuts = Vec::new();
    let mut seen = HashSet::new();
    for entry in roots
        .iter()
        .filter_map(|root| fs::read_dir(root.join(PLUGINS_DIR)).ok())
        .flatten()
        .filter_map(Result::ok)
    {
        if !entry.path().is_dir() || !seen.insert(entry.file_name()) {
            continue;
        }
        let Ok(src) = entry
            .path()
            .canonicalize()
            .and_then(|dir| read_plugin_file(&dir, MANIFEST))
        else {
            continue;
        };
        let (manifest, _) = parse_manifest(&src);
        if manifest.enabled {
            shortcuts.extend(manifest.palettes.into_iter().map(|(ch, _)| ch));
        }
    }
    shortcuts
}

/// Opaque fingerprint of plugin paths and metadata for in-process reload checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluginStamp(u64);

impl Plugins {
    pub fn load(roots: &[PathBuf]) -> Plugins {
        let mut plugins = Plugins::default();
        let mut seen = HashSet::new();
        for root in roots {
            let dir = root.join(PLUGINS_DIR);
            let entries = match fs::read_dir(&dir) {
                Ok(e) => e,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    plugins
                        .problems
                        .push(format!("無法讀取外掛目錄 {}：{e}", dir.display()));
                    continue;
                }
            };
            let mut dirs: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            dirs.sort();
            for plugin_dir in dirs {
                let Some(folder) = plugin_dir.file_name() else {
                    continue;
                };
                if seen.insert(folder.to_os_string()) {
                    plugins.load_one(&plugin_dir, &folder.to_string_lossy());
                }
            }
        }
        plugins
    }

    pub fn stamp(roots: &[PathBuf]) -> Option<PluginStamp> {
        let mut state = DefaultHasher::new();
        let mut found = false;
        for root in roots {
            found |= collect_stamp(&root.join(PLUGINS_DIR), &mut state, 0);
        }
        found.then(|| PluginStamp(state.finish()))
    }

    fn note(&mut self, dir: &Path, file: &str, problems: Vec<String>) {
        if !problems.is_empty() {
            let path = dir.join(file);
            self.problems.extend(
                problems
                    .into_iter()
                    .map(|p| format!("{}：{p}", path.display())),
            );
        }
    }

    fn read(&mut self, dir: &Path, file: &str) -> Option<String> {
        match read_plugin_file(dir, file) {
            Ok(s) => Some(s),
            Err(e) => {
                self.problems
                    .push(format!("讀取 {} 失敗：{e}", dir.join(file).display()));
                None
            }
        }
    }

    fn load_one(&mut self, dir: &Path, folder: &str) {
        let dir = match dir.canonicalize() {
            Ok(dir) => dir,
            Err(e) => {
                self.problems
                    .push(format!("無法解析外掛目錄 {}：{e}", dir.display()));
                return;
            }
        };
        let Some(src) = self.read(&dir, MANIFEST) else {
            return;
        };
        let (m, problems) = parse_manifest(&src);
        self.note(&dir, MANIFEST, problems);
        if !m.enabled {
            return;
        }

        let before = (self.words.len(), self.sentences.len(), self.abbrevs.len());

        if let Some(rel) = &m.dictionary
            && let Some(text) = self.read(&dir, rel)
        {
            let (words, problems) = parse_dictionary(&text);
            self.note(&dir, rel, problems);
            self.words.extend(words);
        }
        if let Some(rel) = &m.phrases
            && let Some(text) = self.read(&dir, rel)
        {
            self.sentences.extend(parse_phrases(&text));
        }
        for rel in [&m.symbols, &m.macros].into_iter().flatten() {
            if let Some(text) = self.read(&dir, rel) {
                let (abbrevs, problems) = parse_abbrevs(&text);
                self.note(&dir, rel, problems);
                self.abbrevs.extend(abbrevs);
            }
        }

        let mut palette_count = 0;
        for (shortcut, file) in m.palettes {
            if let Some(text) = self.read(&dir, &file) {
                let entries: Vec<_> = data_lines(&text)
                    .filter_map(|(_, line)| {
                        let (symbol, keywords) = line.split_once('\t').unwrap_or((line, ""));
                        let symbol = symbol.trim();
                        (!symbol.is_empty()
                            && symbol.len() <= 256
                            && !symbol.chars().any(char::is_control))
                        .then(|| (symbol.to_owned(), keywords.replace('\t', " ")))
                    })
                    .collect();
                palette_count += entries.len();
                self.palettes.extend(shortcut, entries);
            }
        }

        self.loaded.push(LoadedPlugin {
            name: m.name.unwrap_or_else(|| folder.to_string()),
            description: m.description,
            words: self.words.len() - before.0,
            sentences: self.sentences.len() - before.1,
            abbrevs: self.abbrevs.len() - before.2 + palette_count,
        });
    }
}

fn collect_stamp(path: &Path, state: &mut DefaultHasher, depth: usize) -> bool {
    // load() accepts symlinks for the plugins root and each plugin directory.
    // Below that level, do not follow links outside the tree or into cycles.
    let metadata = if depth <= 1 {
        fs::metadata(path)
    } else {
        fs::symlink_metadata(path)
    };
    let Ok(meta) = metadata else {
        return false;
    };
    path.hash(state);
    meta.file_type().hash(state);
    meta.len().hash(state);
    meta.modified().ok().hash(state);
    if meta.is_dir()
        && depth < 8
        && let Ok(entries) = fs::read_dir(path)
    {
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            collect_stamp(&p, state, depth + 1);
        }
    }
    true
}

fn read_plugin_file(dir: &Path, file: &str) -> io::Result<String> {
    let invalid_path = || io::Error::new(io::ErrorKind::InvalidInput, "檔案必須位於外掛目錄內");
    let relative = Path::new(file);
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_) | Component::CurDir))
    {
        return Err(invalid_path());
    }

    let path = dir.join(relative).canonicalize()?;
    if !path.starts_with(dir) {
        return Err(invalid_path());
    }
    let meta = path.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "必須是一般檔案",
        ));
    }
    if meta.len() > MAX_PLUGIN_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("檔案超過 {} KiB 上限", MAX_PLUGIN_FILE_BYTES / 1024),
        ));
    }
    let mut buf = String::new();
    io::Read::read_to_string(
        &mut io::Read::take(fs::File::open(path)?, MAX_PLUGIN_FILE_BYTES + 1),
        &mut buf,
    )?;
    if buf.len() as u64 > MAX_PLUGIN_FILE_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "檔案過大"));
    }
    Ok(buf)
}

#[cfg(test)]
mod tests;
