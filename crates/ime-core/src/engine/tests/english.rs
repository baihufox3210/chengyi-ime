use super::*;

const EN: &str = "ai\t5\nai\t5\ngithub\t1000000\nsitcon\t1000000\niphone\t1000000\nwindows\t1000000\n\
                  window\t500\namd\t1000000\nand\t9000000\ndocker\t1000000\ncom\t10\n";

fn engine_in(program: &str, caps: u32) -> Engine {
    let mut e = Engine::new(
        Box::new(Dachen),
        lex(LEX),
        Arc::new(EnglishLexicon::from_list(EN).unwrap()),
        EngineConfig {
            word_completion: None,
            auto_space: true,
            auto_casing: true,
            ..EngineConfig::default()
        },
    );
    e.handle(ShellMsg::FocusIn {
        ctx: CTX,
        program: program.into(),
        caps,
    });
    e
}

fn typed(keys: &str) -> Engine {
    let mut e = engine_in("test", 0);
    type_str(&mut e, keys);
    e
}

fn commit(e: &mut Engine) -> String {
    named(e, NamedKey::Enter)
        .actions
        .into_iter()
        .find_map(|a| match a {
            Action::Commit(text) => Some(text),
            _ => None,
        })
        .unwrap_or_default()
}

#[test]
fn names_typed_in_lowercase_are_spelled_the_usual_way() {
    for (keys, want) in [
        ("sitcon", "SITCON"),
        ("iphone", "iPhone"),
        ("github", "GitHub"),
        ("amd", "AMD"),
        ("windows", "Windows"),
    ] {
        assert_eq!(commit(&mut typed(keys)), want);
    }
}

#[test]
fn ai_after_an_english_word_is_not_read_as_zhuyin() {
    let mut e = Engine::new(
        Box::new(Dachen),
        lex("摸\tㄇㄛ\t100\n"),
        Arc::new(EnglishLexicon::from_list("use\t100\nai\t1\n").unwrap()),
        EngineConfig {
            auto_casing: true,
            ..EngineConfig::default()
        },
    );
    focus(&mut e, 0);
    type_str(&mut e, "use ai ");
    assert_eq!(e.composition(CTX), "use AI ");
    named(&mut e, NamedKey::Escape);
    type_str(&mut e, "ai ");
    assert_eq!(e.composition(CTX), "摸");
}

#[test]
fn addresses_keep_their_spelling() {
    assert_eq!(commit(&mut typed("github.com")), "github.com");
}

#[test]
fn a_terminal_line_without_chinese_keeps_its_spelling() {
    let mut e = engine_in("kitty", caps::TERMINAL);
    type_str(&mut e, "docker");
    assert_eq!(commit(&mut e), "docker");
    type_str(&mut e, "su3cl3docker");
    assert_eq!(commit(&mut e), "你好 Docker");
}

#[test]
fn chinese_and_english_are_spaced_apart() {
    let mut e = typed("su3cl3githubsu3");
    let r = named(&mut e, NamedKey::End);
    let shown: String = preedit(&r);
    assert_eq!(shown, "你好 GitHub 你");
    assert_eq!(preedit_cursor(&r) as usize, shown.len());
    assert_eq!(commit(&mut e), "你好 GitHub 你");
}

#[test]
fn a_space_already_typed_is_not_doubled() {
    assert_eq!(commit(&mut typed("su3cl3 github")), "你好 GitHub");
}

#[test]
fn committed_text_is_spaced_only_when_the_editor_reports_it() {
    let mut e = typed("su3cl3");
    commit(&mut e);
    type_str(&mut e, "amd");
    assert_eq!(commit(&mut e), "AMD");

    e.handle(ShellMsg::Surrounding {
        ctx: CTX,
        text: "使用".into(),
        cursor: "使用".len() as u32,
    });
    type_str(&mut e, "amd");
    assert_eq!(commit(&mut e), " AMD");
}

#[test]
fn a_commit_never_ends_with_an_added_space() {
    for (keys, want) in [("su3cl3", "你好"), ("su3cl3github", "你好 GitHub")] {
        let mut e = engine_in("test", 0);
        // Some programs report text after the cursor that is not on screen.
        e.handle(ShellMsg::Surrounding {
            ctx: CTX,
            text: "abc".into(),
            cursor: 0,
        });
        type_str(&mut e, keys);
        assert_eq!(commit(&mut e), want);
    }
}

#[test]
fn tab_finishes_the_english_word_in_the_composition() {
    let mut e = typed("gith");
    assert_eq!(e.ghost(CTX).as_deref(), Some("ub"));
    let r = named(&mut e, NamedKey::Tab);
    assert!(r.handled);
    assert!(!r.actions.iter().any(|a| matches!(a, Action::Commit(_))));
    assert_eq!(e.ghost(CTX), None);
    assert_eq!(commit(&mut e), "GitHub");
}

#[test]
fn an_unclear_word_gets_no_ghost() {
    assert_eq!(typed("gi").ghost(CTX), None);
    assert_eq!(typed("window").ghost(CTX), None);
}

fn preedit(r: &Response) -> String {
    r.actions
        .iter()
        .find_map(|a| match a {
            Action::Preedit { segments, .. } => Some(
                segments
                    .iter()
                    .filter(|s| s.style & style::GHOST == 0)
                    .map(|s| s.text.as_str())
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

#[test]
fn ai_is_offered_in_each_of_its_spellings() {
    for (keys, want) in [
        ("ai", ["AI", "ai", "Ai"]),
        ("Ai", ["Ai", "AI", "ai"]),
        ("AI", ["AI", "ai", "Ai"]),
    ] {
        let mut e = typed(keys);
        let r = named(&mut e, NamedKey::Down);
        let items = r.actions.iter().find_map(|a| match a {
            Action::Candidates { items, .. } => Some(items),
            _ => None,
        });
        assert_eq!(items.unwrap(), &want, "{keys}");
    }
}

fn correcting(keys: &str, context: &str) -> Engine {
    let mut e = Engine::new(
        Box::new(Dachen),
        lex("我\tㄨㄛˇ\t100\n用\tㄩㄥˋ\t100\n摸\tㄇㄛ\t100\n"),
        Arc::new(EnglishLexicon::from_list("the\t900\ngithub\t800\nuse\t100\nai\t1\n").unwrap()),
        EngineConfig {
            word_completion: None,
            auto_space: true,
            auto_casing: true,
            auto_correct: true,
            ..EngineConfig::default()
        },
    );
    focus(&mut e, 0);
    e.handle(ShellMsg::Surrounding {
        ctx: CTX,
        text: context.into(),
        cursor: context.len() as u32,
    });
    type_str(&mut e, keys);
    e
}

#[test]
fn a_clear_typo_is_fixed_once_the_word_is_finished() {
    assert_eq!(correcting("teh", "").composition(CTX), "teh");
    assert_eq!(correcting("teh ", "").composition(CTX), "the ");
    assert_eq!(correcting("githbu ", "").composition(CTX), "GitHub ");
    // `h` and the space are also a Zhuyin syllable, which must not win.
    assert_eq!(correcting("teh ", "我用 ").composition(CTX), "the ");
}

#[test]
fn deleting_the_space_brings_back_what_was_typed() {
    let mut e = correcting("teh ", "");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "teh");
}

#[test]
fn a_name_after_a_space_in_the_editor_is_english() {
    assert_eq!(correcting("ai ", "我用 ").composition(CTX), "AI ");
    assert_eq!(correcting("ai ", "我用").composition(CTX), "摸");
}

#[test]
fn the_model_can_read_a_syllable_as_the_name_and_backspace_takes_it_back() {
    let mut e = correcting("ji3m/4ai ", "");
    assert_eq!(e.composition(CTX), "我用摸");
    let job = e
        .take_effects()
        .into_iter()
        .rev()
        .find_map(|effect| match effect {
            Effect::Llm(job) => Some(job),
            _ => None,
        })
        .unwrap();
    let reading = job.reading.clone().unwrap();
    assert_eq!(
        (reading.chinese.as_str(), reading.english.as_str()),
        ("我用摸", "我用 AI")
    );
    let actions = e
        .apply_llm(LlmResult {
            english: true,
            ..LlmResult::empty(&job)
        })
        .unwrap();
    assert_eq!(e.composition(CTX), "我用AI ");
    let r = Response {
        handled: true,
        actions,
    };
    assert_eq!(preedit(&r), "我用 AI ");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "我用摸");
}
