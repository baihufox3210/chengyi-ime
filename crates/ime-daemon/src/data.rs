use super::*;

pub(super) fn load_text(
    explicit: Option<&Path>,
    name: &str,
    fallback: &str,
) -> io::Result<(String, bool)> {
    let Some(path) = explicit
        .map(Path::to_path_buf)
        .or_else(|| paths::find_data(name))
    else {
        log!("找不到 {name}，使用內建範例資料");
        return Ok((fallback.to_string(), true));
    };
    std::fs::read_to_string(&path)
        .map(|text| (text, false))
        .map_err(|e| io::Error::new(e.kind(), format!("讀取 {} 失敗：{e}", path.display())))
}

pub(super) fn load_lexicon(
    explicit: Option<&Path>,
    maps: &mut Vec<std::sync::Weak<MappedFile>>,
) -> io::Result<(MemLexicon, bool)> {
    let Some(path) = explicit
        .map(Path::to_path_buf)
        .or_else(|| paths::find_data_any(&["lexicon.bin", "lexicon.tsv"]))
    else {
        log!("找不到 lexicon.bin 或 lexicon.tsv，使用內建範例資料");
        let lex = MemLexicon::from_tsv(SAMPLE_LEX).map_err(|e| invalid("中文詞庫", e))?;
        return Ok((lex, true));
    };
    if path.extension().is_some_and(|e| e == "bin") {
        let file = MappedFile::open(&path)
            .map_err(|e| io::Error::new(e.kind(), format!("讀取 {} 失敗：{e}", path.display())))?;
        let file = Arc::new(file);
        let lex =
            MemLexicon::from_mapped(file.clone()).map_err(|e| invalid("中文詞庫編譯檔", e))?;
        file.release_pages();
        maps.push(Arc::downgrade(&file));
        Ok((lex, false))
    } else {
        let text = std::fs::read_to_string(&path)
            .map_err(|e| io::Error::new(e.kind(), format!("讀取 {} 失敗：{e}", path.display())))?;
        let lex = MemLexicon::from_tsv(&text).map_err(|e| invalid("中文詞庫", e))?;
        Ok((lex, false))
    }
}

pub(super) fn with_corpus_bigrams(
    maps: &mut Vec<std::sync::Weak<MappedFile>>,
    lex: MemLexicon,
    explicit: Option<&Path>,
) -> io::Result<MemLexicon> {
    let Some(path) = explicit
        .map(Path::to_path_buf)
        .or_else(|| paths::find_data_any(&["bigram.bin", "bigram.tsv"]))
    else {
        log!("找不到 bigram.bin 或 bigram.tsv，不使用語料詞組搭配");
        return Ok(lex);
    };
    let file = MappedFile::open(&path)
        .map_err(|e| io::Error::new(e.kind(), format!("讀取 {} 失敗：{e}", path.display())))?;
    let file = Arc::new(file);
    let table = PairTable::load(file.clone()).map_err(|e| invalid("語料詞組搭配", e))?;
    file.release_pages();
    maps.push(Arc::downgrade(&file));
    Ok(lex.with_corpus_bigrams(table))
}

pub(super) fn with_corpus_unigrams(
    lex: MemLexicon,
    explicit: Option<&Path>,
) -> io::Result<MemLexicon> {
    let Some(path) = explicit
        .map(Path::to_path_buf)
        .or_else(|| paths::find_data("unigram.tsv"))
    else {
        log!("找不到 unigram.tsv，不使用語料詞頻修正");
        return Ok(lex);
    };
    let text = std::fs::read_to_string(&path)
        .map_err(|e| io::Error::new(e.kind(), format!("讀取 {} 失敗：{e}", path.display())))?;
    lex.with_corpus_unigrams_tsv(&text)
        .map_err(|e| invalid("語料詞頻修正", e))
}

pub(super) fn boosted(base: &MemLexicon, rec: &mut Recorder) -> MemLexicon {
    let mut lex = match rec.lexicon_boost(BOOST_SCALE) {
        Ok(boost) => base.with_boost(boost),
        Err(e) => {
            log!("讀取個人詞頻失敗，暫不套用：{e}");
            base.clone()
        }
    };
    if rec.weights.chosen > 0.0
        && let Ok(choices) = rec.choice_counts()
    {
        lex.learn_spelling_style(choices);
    }
    let lex = match rec.bigram_boost(BIGRAM_SCALE) {
        Ok(pairs) => lex.with_bigrams(pairs),
        Err(e) => {
            log!("讀取個人詞組搭配失敗，暫不套用：{e}");
            lex
        }
    };
    match rec.learned_words() {
        Ok(words) => lex.with_user_words(&words),
        Err(e) => {
            log!("讀取自動學到的詞失敗，暫不套用：{e}");
            lex
        }
    }
}

pub(super) fn open_history() -> Option<Recorder> {
    let path = paths::data_dir().join(ime_history::FILE_NAME);
    let key = match FileKeyStore::new(paths::config_dir().join("keys"))
        .get_or_create(ime_history::KEY_NAME)
    {
        Ok(k) => k,
        Err(e) => {
            log!("無法取得紀錄金鑰，本次停用輸入紀錄：{e}");
            return None;
        }
    };
    let (rec, i) = match FileStore::open_recorder(path.clone(), &key, PrivacyPolicy::default()) {
        Ok(result) => result,
        Err(e) => {
            log!(
                "無法開啟或清理輸入紀錄 {}，本次停用輸入紀錄：{e}",
                path.display()
            );
            return None;
        }
    };
    if !i.is_intact() {
        log!(
            "輸入紀錄完整性異常：損壞 {}、缺漏 {}、順序錯亂 {}",
            i.corrupted,
            i.missing,
            i.out_of_order
        );
    }
    Some(rec)
}
