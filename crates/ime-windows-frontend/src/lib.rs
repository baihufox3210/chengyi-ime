use ime_core::{Dachen, Engine, EngineConfig, EnglishLexicon, MemLexicon};
use ime_protocol::{Action, KeyEvent, NamedKey, Response, ShellMsg, caps};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::{fs, io, slice};

const CTX: u64 = 1;
const SAMPLE_ZH: &str = include_str!("../../../data/zh/lexicon.sample.tsv");
const SAMPLE_EN: &str = include_str!("../../../data/en/words.sample.txt");

struct Dictionaries {
    zh: Arc<MemLexicon>,
    en: Arc<EnglishLexicon>,
}

impl Dictionaries {
    fn load(dir: &Path) -> Option<Self> {
        fn read(path: &Path, sample: &str) -> io::Result<String> {
            match fs::read_to_string(path) {
                Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(sample.to_owned()),
                result => result,
            }
        }

        let zh = read(&dir.join("lexicon.tsv"), SAMPLE_ZH).ok()?;
        let en = read(&dir.join("english.txt"), SAMPLE_EN).ok()?;
        Some(Self {
            zh: Arc::new(MemLexicon::from_tsv(&zh).ok()?),
            en: Arc::new(EnglishLexicon::from_list(&en).ok()?),
        })
    }
}

pub struct Frontend {
    engine: Engine,
    update: Update,
}

impl Frontend {
    fn new(dicts: &Dictionaries) -> Self {
        let mut frontend = Self {
            engine: Engine::new(
                Box::new(Dachen),
                dicts.zh.clone(),
                dicts.en.clone(),
                EngineConfig {
                    enable_llm: false,
                    word_completion: None,
                    ..EngineConfig::default()
                },
            ),
            update: Update::default(),
        };
        frontend.reset();
        frontend
    }

    fn reset(&mut self) {
        self.engine.handle(ShellMsg::Destroy { ctx: CTX });
        self.engine.handle(ShellMsg::FocusIn {
            ctx: CTX,
            program: String::new(),
            caps: caps::PREEDIT | caps::SENSITIVE,
        });
        self.update = Update::default();
    }

    fn key(&mut self, key: KeyEvent) -> bool {
        let response = self.engine.handle(ShellMsg::Key { ctx: CTX, key });
        drop(self.engine.take_effects());
        let handled = response.handled;
        self.update = Update::from(response);
        handled
    }
}

#[derive(Default)]
struct Update {
    commit: Vec<u16>,
    preedit: Option<Vec<u16>>,
    cursor: usize,
    candidates: Vec<Vec<u16>>,
    selected: usize,
}

impl From<Response> for Update {
    fn from(response: Response) -> Self {
        let mut update = Self::default();
        for action in response.actions {
            match action {
                Action::Commit(text) => update.commit.extend(text.encode_utf16()),
                Action::Preedit { segments, cursor } => {
                    let text: String = segments.into_iter().map(|segment| segment.text).collect();
                    let at = text.floor_char_boundary(cursor as usize);
                    update.cursor = text[..at].encode_utf16().count();
                    update.preedit = Some(text.encode_utf16().collect());
                }
                Action::Candidates { items, selected } => {
                    update.candidates = items
                        .iter()
                        .map(|item| item.encode_utf16().collect())
                        .collect();
                    update.selected = selected as usize;
                }
                Action::Notice(_) => {}
            }
        }
        update
    }
}

#[repr(C)]
struct Text {
    data: *const u16,
    len: usize,
}

impl From<&[u16]> for Text {
    fn from(text: &[u16]) -> Self {
        Self {
            data: text.as_ptr(),
            len: text.len(),
        }
    }
}

#[repr(C)]
pub struct UpdateView {
    commit: Text,
    preedit: Text,
    cursor: usize,
    candidate_count: usize,
    selected: usize,
}

fn key_event(ch: u32, named: u32, mods: u32) -> Option<KeyEvent> {
    let named = NamedKey::try_from(named).ok()?;
    let ch = char::from_u32(ch).filter(|c| *c != '\0');
    (named != NamedKey::None || ch.is_some()).then_some(KeyEvent { ch, named, mods })
}

/// # Safety
/// `dir` must point to `len` initialized UTF-16 code units for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn chengyi_tsf_new(dir: *const u16, len: usize) -> *mut Frontend {
    static DICTS: OnceLock<Option<Dictionaries>> = OnceLock::new();
    // The DLL passes an explicit length and keeps the path alive during the call.
    let units = unsafe { slice::from_raw_parts(dir, len) };
    let Ok(dir) = String::from_utf16(units) else {
        return std::ptr::null_mut();
    };
    DICTS
        .get_or_init(|| Dictionaries::load(Path::new(&dir)))
        .as_ref()
        .map_or(std::ptr::null_mut(), |dicts| {
            Box::into_raw(Box::new(Frontend::new(dicts)))
        })
}

/// # Safety
/// A non-null pointer must have been returned by `chengyi_tsf_new` and still be uniquely owned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn chengyi_tsf_free(frontend: *mut Frontend) {
    if !frontend.is_null() {
        drop(unsafe { Box::from_raw(frontend) });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn chengyi_tsf_reset(frontend: &mut Frontend) {
    frontend.reset();
}

#[unsafe(no_mangle)]
pub extern "C" fn chengyi_tsf_test_key(
    frontend: &Frontend,
    ch: u32,
    named: u32,
    mods: u32,
) -> bool {
    key_event(ch, named, mods).is_some_and(|key| frontend.engine.would_handle_key(CTX, &key))
}

#[unsafe(no_mangle)]
pub extern "C" fn chengyi_tsf_key(
    frontend: &mut Frontend,
    ch: u32,
    named: u32,
    mods: u32,
    view: &mut UpdateView,
) -> bool {
    let Some(key) = key_event(ch, named, mods) else {
        return false;
    };
    let handled = frontend.key(key);
    let update = &frontend.update;
    *view = UpdateView {
        commit: update.commit.as_slice().into(),
        preedit: update.preedit.as_deref().map_or(
            Text {
                data: std::ptr::null(),
                len: 0,
            },
            Text::from,
        ),
        cursor: update.cursor,
        candidate_count: update.candidates.len(),
        selected: update.selected,
    };
    handled
}

#[unsafe(no_mangle)]
extern "C" fn chengyi_tsf_candidate(frontend: &Frontend, index: usize) -> Text {
    frontend.update.candidates.get(index).map_or(
        Text {
            data: std::ptr::null(),
            len: 0,
        },
        |text| text.as_slice().into(),
    )
}

#[cfg(test)]
mod tests;
