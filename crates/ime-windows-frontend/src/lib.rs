use ime_client_ffi::ImeClient;
use ime_core::engine::KeyPreview;
use ime_core::{Dachen, Engine, EngineConfig, EnglishLexicon, MemLexicon};
use ime_platform::mapped::MappedFile;
use ime_platform::paths;
use ime_protocol::{
    Action, KeyEvent, NamedKey, RIGHT_CONTEXT_CHARS, Response, ShellMsg, caps, mods, style,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::{fs, io, slice};

const CTX: u64 = 1;
const SAMPLE_ZH: &str = include_str!("../../../data/zh/lexicon.sample.tsv");
const SAMPLE_EN: &str = include_str!("../../../data/en/words.sample.txt");

struct Dictionaries {
    dirs: Vec<PathBuf>,
    zh: Arc<MemLexicon>,
    en: Arc<EnglishLexicon>,
}

/// The x86 DLL lives in a subfolder and shares the data next to the native one.
fn install_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![dir.to_owned()];
    if dir.file_name().is_some_and(|arch| arch == "x86") {
        dirs.extend(dir.parent().map(Path::to_owned));
    }
    dirs
}

/// Every process with a text field loads this lexicon, so prefer the compiled file, whose
/// mapped pages are shared.
fn load_lexicon(dirs: &[PathBuf]) -> Option<MemLexicon> {
    let compiled = |dir: &PathBuf| {
        let file = MappedFile::open(&dir.join("lexicon.bin")).ok()?;
        MemLexicon::from_mapped(Arc::new(file)).ok()
    };
    let text = |dir: &PathBuf| {
        MemLexicon::from_tsv(&fs::read_to_string(dir.join("lexicon.tsv")).ok()?).ok()
    };
    dirs.iter()
        .find_map(compiled)
        .or_else(|| dirs.iter().find_map(text))
        .or_else(|| MemLexicon::from_tsv(SAMPLE_ZH).ok())
}

impl Dictionaries {
    fn load(dir: &Path) -> Option<Self> {
        let dirs = install_dirs(dir);
        let zh = load_lexicon(&dirs)?;
        let en = dirs
            .iter()
            .find_map(|dir| {
                EnglishLexicon::from_list(&fs::read_to_string(dir.join("english.txt")).ok()?).ok()
            })
            .or_else(|| EnglishLexicon::from_list(SAMPLE_EN).ok())?;
        Some(Self {
            dirs,
            zh: Arc::new(zh),
            en: Arc::new(en),
        })
    }
}

/// The daemon settings that the frontend applies itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Settings {
    page_size: usize,
    right_chars: usize,
}

const DEFAULT_PAGE_SIZE: usize = 9;

impl Default for Settings {
    fn default() -> Self {
        Self {
            page_size: DEFAULT_PAGE_SIZE,
            right_chars: 2,
        }
    }
}

impl Settings {
    fn load(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(source) => Self::parse(&source),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Self::default(),
            // An unreadable preference cannot authorize sending text after the cursor.
            Err(_) => Self {
                right_chars: 0,
                ..Self::default()
            },
        }
    }

    fn parse(source: &str) -> Self {
        let mut settings = Self::default();
        for line in source.lines() {
            let Some((key, value)) = line.split('#').next().unwrap_or("").split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "page_size" => {
                    if let Ok(n @ 1..=DEFAULT_PAGE_SIZE) = value.parse() {
                        settings.page_size = n;
                    }
                }
                "right_context" => {
                    settings.right_chars = match value {
                        "full" => RIGHT_CONTEXT_CHARS,
                        "fast" => 2,
                        _ => 0,
                    }
                }
                _ => {}
            }
        }
        settings
    }
}

pub struct Frontend {
    engine: Engine,
    remote: Option<ImeClient>,
    preview: KeyPreview,
    update: Update,
    plugin_roots: Vec<PathBuf>,
    settings: Settings,
    sent_surrounding: bool,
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
            remote: None,
            preview: KeyPreview::default(),
            update: Update::default(),
            plugin_roots: std::iter::once(paths::data_dir())
                .chain(dicts.dirs.iter().cloned())
                .collect(),
            settings: Settings::default(),
            sent_surrounding: false,
        };
        frontend.reset();
        frontend
    }

    fn reset(&mut self) {
        if let Some(mut client) = self.remote.take()
            && self.preview.composing
        {
            // The composition stays in the document as typed text, so let the daemon record it.
            client.request(ShellMsg::FocusOut { ctx: CTX }, CTX);
        }
        self.preview = KeyPreview::default();
        self.sent_surrounding = false;
        self.engine.handle(ShellMsg::Destroy { ctx: CTX });
        self.engine.handle(ShellMsg::FocusIn {
            ctx: CTX,
            program: String::new(),
            caps: caps::PREEDIT | caps::SENSITIVE,
        });
        self.update = Update::default();
    }

    fn focus(&mut self, program: String, use_daemon: bool) {
        self.reset();
        self.preview.caps = caps::PREEDIT | ime_core::privacy::caps_for(&program);
        let endpoint =
            std::env::var("CHENGYI_IME_ENDPOINT").unwrap_or_else(|_| paths::ipc_endpoint());
        let mut client = ImeClient::new(endpoint);
        // Keep the offline engine on the same field policy if the pipe goes away mid-session.
        self.engine.handle(ShellMsg::FocusIn {
            ctx: CTX,
            program: program.clone(),
            caps: self.preview.caps | caps::SENSITIVE,
        });
        let msg = ShellMsg::FocusIn {
            ctx: CTX,
            program,
            caps: self.preview.caps,
        };
        if use_daemon && client.request_result(msg, CTX).is_some() {
            self.settings = Settings::load(&paths::config_dir().join("config"));
            self.remote = Some(client);
        }
    }

    /// Sends the text around the composition. `right` must be empty while text is selected.
    fn surrounding(&mut self, left: &[u16], right: &[u16]) {
        let Some(client) = self.remote.as_mut() else {
            return;
        };
        // Editors that never supply text can still rely on the daemon's commit history.
        let present = !left.is_empty() || !right.is_empty();
        if !present && !self.sent_surrounding {
            return;
        }
        self.sent_surrounding = present;
        let mut text = String::from_utf16_lossy(left);
        let cursor = text.len();
        text.push_str(&String::from_utf16_lossy(right));
        client.sync_surrounding(CTX, text.as_bytes(), cursor, self.settings.right_chars);
    }

    fn page_size(&self) -> usize {
        if self.remote.is_some() {
            self.settings.page_size
        } else {
            DEFAULT_PAGE_SIZE
        }
    }

    fn update_remote(&mut self) {
        let Some(client) = self.remote.as_mut() else {
            return;
        };
        let mut actions: Vec<_> = client
            .take_actions()
            .into_iter()
            .map(|(_, action)| action)
            .collect();
        let disconnected = !client.is_connected();
        if disconnected {
            self.remote = None;
            actions.extend([
                Action::Preedit {
                    segments: vec![],
                    cursor: 0,
                },
                Action::Candidates {
                    items: vec![],
                    selected: 0,
                },
            ]);
        }
        self.update = Update::from(Response {
            handled: false,
            actions,
        });
        self.update.disconnected = disconnected;
        if disconnected {
            self.preview.composing = false;
            self.preview.ghost = false;
            self.preview.candidates = false;
            return;
        }
        if let Some(text) = self.update.preedit.as_ref() {
            self.preview.composing = !text.is_empty();
            self.preview.ghost = !self.update.ghost.is_empty();
            // A palette search without matches still owns the keyboard.
            self.preview.candidates = self.update.picker || !self.update.candidates.is_empty();
        }
    }

    fn key(&mut self, key: KeyEvent) -> bool {
        if let Some(client) = self.remote.as_mut() {
            let was_composing = self.preview.composing;
            let msg = ShellMsg::Key {
                ctx: CTX,
                key: key.clone(),
            };
            let handled = client.request(msg, CTX);
            self.update_remote();
            // Without a composition to close, the offline engine can take the lost key.
            if handled
                || !self.update.disconnected
                || was_composing
                || !self.update.commit.is_empty()
            {
                return handled;
            }
        }
        let response = self.engine.handle(ShellMsg::Key { ctx: CTX, key });
        drop(self.engine.take_effects());
        let handled = response.handled;
        self.update = Update::from(response);
        handled
    }

    fn test_key(&self, key: &KeyEvent) -> bool {
        if key.mods == mods::CTRL | mods::ALT
            && let Some(ch) = key.ch.filter(char::is_ascii_alphabetic)
        {
            // The daemon owns the palettes. Leave other Ctrl+Alt shortcuts to the application.
            return self.preview.caps & caps::PASSWORD == 0
                && ime_plugin::palette_shortcuts(&self.plugin_roots)
                    .contains(&ch.to_ascii_lowercase());
        }
        if self.remote.is_some() {
            self.preview.would_handle(&Dachen, key)
        } else {
            self.engine.would_handle_key(CTX, key)
        }
    }

    /// Whether `poll` has an update to apply. It keeps the current text views valid.
    fn ready(&mut self) -> bool {
        self.remote.as_mut().is_some_and(|client| {
            client.read_ready();
            client.has_actions() || !client.is_connected()
        })
    }

    fn poll(&mut self) -> bool {
        if !self.ready() {
            return false;
        }
        self.update_remote();
        self.update.preedit.is_some() || !self.update.commit.is_empty()
    }
}

#[derive(Default)]
struct Update {
    commit: Vec<u16>,
    preedit: Option<Vec<u16>>,
    ghost: Vec<u16>,
    cursor: usize,
    candidates: Vec<Vec<u16>>,
    selected: usize,
    picker: bool,
    disconnected: bool,
}

impl From<Response> for Update {
    fn from(response: Response) -> Self {
        let mut update = Self::default();
        for action in response.actions {
            match action {
                Action::Commit(text) => update.commit.extend(text.encode_utf16()),
                Action::Preedit { segments, cursor } => {
                    let mut text = String::new();
                    update.ghost.clear();
                    update.picker = false;
                    for segment in segments {
                        update.picker |= segment.style & style::SYMBOL_PICKER != 0;
                        if segment.style & style::GHOST != 0 {
                            update.ghost.extend(segment.text.encode_utf16());
                        } else {
                            text.push_str(&segment.text);
                        }
                    }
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
    ghost: Text,
    cursor: usize,
    candidate_count: usize,
    selected: usize,
    page_size: usize,
    disconnected: bool,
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
    key_event(ch, named, mods).is_some_and(|key| frontend.test_key(&key))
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
    *view = view_of(frontend);
    handled
}

fn view_of(frontend: &Frontend) -> UpdateView {
    let update = &frontend.update;
    UpdateView {
        commit: update.commit.as_slice().into(),
        preedit: update.preedit.as_deref().map_or(
            Text {
                data: std::ptr::null(),
                len: 0,
            },
            Text::from,
        ),
        ghost: update.ghost.as_slice().into(),
        cursor: update.cursor,
        candidate_count: update.candidates.len(),
        selected: update.selected,
        page_size: frontend.page_size(),
        disconnected: update.disconnected,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn chengyi_tsf_has_remote(frontend: &Frontend) -> bool {
    frontend.remote.is_some()
}

#[unsafe(no_mangle)]
pub extern "C" fn chengyi_tsf_ready(frontend: &mut Frontend) -> bool {
    frontend.ready()
}

/// # Safety
/// Each pointer must reference its number of initialized UTF-16 units during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn chengyi_tsf_surrounding(
    frontend: &mut Frontend,
    left: *const u16,
    left_len: usize,
    right: *const u16,
    right_len: usize,
) {
    let left = unsafe { slice::from_raw_parts(left, left_len) };
    let right = unsafe { slice::from_raw_parts(right, right_len) };
    frontend.surrounding(left, right);
}

#[unsafe(no_mangle)]
pub extern "C" fn chengyi_tsf_poll(frontend: &mut Frontend, view: &mut UpdateView) -> bool {
    if !frontend.poll() {
        return false;
    }
    *view = view_of(frontend);
    true
}

/// # Safety
/// `program` must reference `len` initialized UTF-16 units during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn chengyi_tsf_focus(
    frontend: &mut Frontend,
    program: *const u16,
    len: usize,
    use_daemon: bool,
) {
    let units = unsafe { slice::from_raw_parts(program, len) };
    frontend.focus(String::from_utf16_lossy(units), use_daemon);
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
