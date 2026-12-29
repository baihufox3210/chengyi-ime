use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

#[test]
fn manifest_reads_keys_and_defaults_enabled() {
    let (m, problems) = parse_manifest(
        "name = 顏文字\n# 註解\ndescription = 常用符號\ndictionary = words.tsv\nmacros = m.tsv\npalette.J = faces.tsv\n",
    );
    assert!(problems.is_empty());
    assert_eq!(m.name.as_deref(), Some("顏文字"));
    assert_eq!(m.description.as_deref(), Some("常用符號"));
    assert_eq!(m.dictionary.as_deref(), Some("words.tsv"));
    assert_eq!(m.macros.as_deref(), Some("m.tsv"));
    assert_eq!(m.palettes, vec![('j', "faces.tsv".into())]);
    assert!(m.enabled, "沒寫 enabled 時預設啟用");
    assert_eq!(m.phrases, None);
}

#[test]
fn manifest_enabled_can_be_turned_off() {
    assert!(!parse_manifest("enabled = off\n").0.enabled);
    assert!(parse_manifest("enabled = 1\n").0.enabled);
}

#[test]
fn manifest_reports_bad_lines_but_keeps_the_rest() {
    let (m, problems) =
        parse_manifest("name = 甲\nno equals\nenabled = maybe\nname2 = 乙\nname =\n");
    assert_eq!(problems.len(), 4);
    assert_eq!(m.name.as_deref(), Some("甲"));
    assert!(m.enabled);
}

#[test]
fn dictionary_parses_with_optional_frequency() {
    let (words, problems) = parse_dictionary("你好\tㄋㄧˇ ㄏㄠˇ\t500\n喵\tㄇㄠ\n# 註解\n");
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        words,
        vec![
            ("ㄋㄧˇ ㄏㄠˇ".into(), "你好".into(), 500),
            ("ㄇㄠ".into(), "喵".into(), 1),
        ]
    );
}

#[test]
fn dictionary_rejects_empty_or_bad_frequency() {
    let (words, problems) = parse_dictionary("喵\tㄇㄠ\t0\n喵\tㄇㄠ\tabc\n\tㄇㄠ\nㄇㄠ\n");
    assert!(words.is_empty());
    assert_eq!(problems.len(), 4);
}

#[test]
fn dictionary_reports_invalid_readings_and_extra_columns() {
    let (words, problems) =
        parse_dictionary("好\tbad\n你好\tㄋㄧˇ\n喵\tㄇㄠ\t1\textra\n你\tㄋㄧˇ\n");
    assert_eq!(words, vec![("ㄋㄧˇ".into(), "你".into(), 1)]);
    assert_eq!(problems.len(), 3);
}

#[test]
fn phrases_are_one_line_each_without_comments() {
    let s = parse_phrases("麻煩您協助處理\n# 註解\n\n謝謝你的幫忙\n");
    assert_eq!(s, vec!["麻煩您協助處理", "謝謝你的幫忙"]);
}

#[test]
fn abbrevs_need_two_tab_columns() {
    let (a, problems) = parse_abbrevs(";mail\tme@example.com\nshrug\t¯\\_(ツ)_/¯\nbad\nx\ty\tz\n");
    assert_eq!(
        a,
        vec![
            (";mail".into(), "me@example.com".into()),
            ("shrug".into(), "¯\\_(ツ)_/¯".into()),
        ]
    );
    assert_eq!(problems.len(), 2);
}

#[test]
fn abbrevs_skip_unreachable_triggers_and_invalid_outputs() {
    let max_output = "é".repeat(MAX_ABBREV_OUTPUT_BYTES / "é".len());
    let (abbrevs, problems) = parse_abbrevs(&format!(
        "@mail\t不合規\n中文\t不合規\nx\t含\0控制字\nlong\t{max_output}é\nlimit\t{max_output}\n->\t→\n"
    ));
    assert_eq!(
        abbrevs,
        vec![("limit".into(), max_output), ("->".into(), "→".into())]
    );
    assert_eq!(problems.len(), 4);
    assert!(problems[0].contains("第 1 行"));
    assert!(problems[3].contains("第 4 行"));
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ime-plugin-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn plugin(&self, name: &str, files: &[(&str, &str)]) {
        let dir = self.0.join(PLUGINS_DIR).join(name);
        fs::create_dir_all(&dir).unwrap();
        for (file, content) in files {
            fs::write(dir.join(file), content).unwrap();
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn load_gathers_data_across_plugins() {
    let tmp = TempDir::new();
    tmp.plugin(
        "cat",
        &[
            (
                "plugin.conf",
                "name = 貓\ndictionary = w.tsv\nphrases = p.txt\n",
            ),
            ("w.tsv", "喵\tㄇㄠ\t3\n"),
            ("p.txt", "喵喵喵\n"),
        ],
    );
    tmp.plugin(
        "emoji",
        &[
            ("plugin.conf", "symbols = s.tsv\nmacros = m.tsv\n"),
            ("s.tsv", "tm\t™\n"),
            ("m.tsv", ";shrug\t¯\\_(ツ)_/¯\n"),
        ],
    );

    let plugins = Plugins::load(std::slice::from_ref(&tmp.0));
    assert!(plugins.problems.is_empty(), "{:?}", plugins.problems);
    assert_eq!(plugins.words, vec![("ㄇㄠ".into(), "喵".into(), 3)]);
    assert_eq!(plugins.sentences, vec!["喵喵喵".to_string()]);
    assert_eq!(
        plugins.abbrevs,
        vec![
            ("tm".into(), "™".into()),
            (";shrug".into(), "¯\\_(ツ)_/¯".into()),
        ]
    );
    assert_eq!(plugins.loaded.len(), 2);
    let cat = &plugins.loaded[0];
    assert_eq!(cat.name, "貓");
    assert_eq!((cat.words, cat.sentences, cat.abbrevs), (1, 1, 0));
}

#[test]
fn disabled_plugins_are_skipped() {
    let tmp = TempDir::new();
    tmp.plugin(
        "off",
        &[
            ("plugin.conf", "enabled = false\ndictionary = w.tsv\n"),
            ("w.tsv", "喵\tㄇㄠ\n"),
        ],
    );
    let plugins = Plugins::load(std::slice::from_ref(&tmp.0));
    assert!(plugins.words.is_empty());
    assert!(plugins.loaded.is_empty());
}

#[test]
fn a_missing_data_file_is_reported_without_losing_other_data() {
    let tmp = TempDir::new();
    tmp.plugin(
        "partial",
        &[
            ("plugin.conf", "dictionary = missing.tsv\nphrases = p.txt\n"),
            ("p.txt", "有句子\n"),
        ],
    );
    let plugins = Plugins::load(std::slice::from_ref(&tmp.0));
    assert_eq!(plugins.sentences, vec!["有句子".to_string()]);
    assert!(plugins.words.is_empty());
    assert_eq!(plugins.problems.len(), 1);
    assert!(
        plugins.problems[0].contains("missing.tsv"),
        "{:?}",
        plugins.problems
    );
}

#[test]
fn the_first_root_wins_for_same_named_plugins() {
    let user = TempDir::new();
    let system = TempDir::new();
    user.plugin(
        "dup",
        &[
            ("plugin.conf", "dictionary = w.tsv\n"),
            ("w.tsv", "喵\tㄇㄠ\n"),
        ],
    );
    system.plugin(
        "dup",
        &[
            ("plugin.conf", "dictionary = w.tsv\n"),
            ("w.tsv", "汪\tㄨㄤ\n"),
        ],
    );
    let plugins = Plugins::load(&[user.0.clone(), system.0.clone()]);
    assert_eq!(plugins.words, vec![("ㄇㄠ".into(), "喵".into(), 1)]);
}

#[test]
fn a_missing_plugins_dir_is_quiet() {
    let tmp = TempDir::new();
    let plugins = Plugins::load(std::slice::from_ref(&tmp.0));
    assert!(plugins.problems.is_empty() && plugins.loaded.is_empty());
}

#[test]
fn files_must_be_relative_to_the_plugin_but_can_use_subdirectories() {
    let tmp = TempDir::new();
    let outside = tmp.0.join(PLUGINS_DIR).join("elsewhere.tsv");
    tmp.plugin("paths", &[("plugin.conf", &format!(
        "dictionary = ../elsewhere.tsv\nmacros = {}\nsymbols = data/symbols.tsv\nphrases = data\n",
        outside.display()
    ))]);
    let data = tmp.0.join(PLUGINS_DIR).join("paths/data");
    fs::create_dir(&data).unwrap();
    fs::write(outside, "x\twrong\n").unwrap();
    fs::write(data.join("symbols.tsv"), "tm\t™\n").unwrap();

    let plugins = Plugins::load(std::slice::from_ref(&tmp.0));
    assert_eq!(plugins.abbrevs, vec![("tm".into(), "™".into())]);
    assert!(plugins.words.is_empty());
    assert_eq!(plugins.problems.len(), 3);
}

#[cfg(unix)]
#[test]
fn a_symlink_must_resolve_inside_the_plugin() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new();
    let outside = tmp.0.join("shared.tsv");
    let dir = tmp.0.join(PLUGINS_DIR).join("links");
    tmp.plugin(
        "links",
        &[
            (
                "plugin.conf",
                "macros = outside.tsv\nsymbols = inside.tsv\n",
            ),
            ("symbols.tsv", "tm\t™\n"),
        ],
    );
    fs::write(&outside, "bad\twrong\n").unwrap();
    symlink(&outside, dir.join("outside.tsv")).unwrap();
    symlink("symbols.tsv", dir.join("inside.tsv")).unwrap();

    let plugins = Plugins::load(std::slice::from_ref(&tmp.0));
    assert_eq!(plugins.abbrevs, vec![("tm".into(), "™".into())]);
    assert_eq!(plugins.problems.len(), 1);
    assert!(plugins.problems[0].contains("outside.tsv"));
}

#[test]
fn stamp_changes_when_a_plugin_is_added_or_edited() {
    let tmp = TempDir::new();
    let roots = std::slice::from_ref(&tmp.0);
    let empty = Plugins::stamp(roots);

    tmp.plugin(
        "cat",
        &[
            ("plugin.conf", "dictionary = w.tsv\n"),
            ("w.tsv", "喵\tㄇㄠ\n"),
        ],
    );
    let after_add = Plugins::stamp(roots);
    assert!(after_add.is_some());
    assert_ne!(empty, after_add, "新增外掛後指紋應改變");

    std::fs::write(
        tmp.0.join(PLUGINS_DIR).join("cat").join("w.tsv"),
        "喵\tㄇㄠ\t5\n",
    )
    .unwrap();
    let after_edit = Plugins::stamp(roots);
    assert_ne!(after_edit, after_add, "編輯檔案後指紋應改變");
}

#[test]
fn stamp_is_none_without_any_plugins_dir() {
    let tmp = TempDir::new();
    std::fs::remove_dir_all(&tmp.0).unwrap();
    assert_eq!(Plugins::stamp(std::slice::from_ref(&tmp.0)), None);
    std::fs::create_dir_all(&tmp.0).unwrap();
}

#[test]
fn read_plugin_file_rejects_oversized_files() {
    let tmp = TempDir::new();
    let dir = tmp.0.canonicalize().unwrap();
    std::fs::write(dir.join("ok.tsv"), "喵\tㄇㄠ\t5\n").unwrap();
    std::fs::write(
        dir.join("big.tsv"),
        vec![b'a'; MAX_PLUGIN_FILE_BYTES as usize + 1],
    )
    .unwrap();
    assert!(read_plugin_file(&dir, "ok.tsv").is_ok());
    let err = read_plugin_file(&dir, "big.tsv").unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
}

#[cfg(unix)]
#[test]
fn stamp_tracks_edits_in_symlinked_plugin_directories() {
    let tmp = TempDir::new();
    let roots = std::slice::from_ref(&tmp.0);
    let plugins = tmp.0.join(PLUGINS_DIR);
    let target = tmp.0.join("development");
    fs::create_dir(&plugins).unwrap();
    fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, plugins.join("example")).unwrap();
    let manifest = target.join(MANIFEST);
    fs::write(&manifest, "name=first").unwrap();
    let old = Plugins::stamp(roots);
    assert_eq!(Plugins::load(roots).loaded[0].name, "first");
    fs::write(&manifest, "name=second").unwrap();
    assert_ne!(Plugins::stamp(roots), old);
    assert_eq!(Plugins::load(roots).loaded[0].name, "second");
}
