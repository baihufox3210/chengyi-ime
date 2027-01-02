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
use std::time::SystemTime;
use std::{fs, io, slice};

const CTX: u64 = 1;
const SAMPLE_ZH: &str = include_str!("../../../data/zh/lexicon.sample.tsv");
const SAMPLE_EN: &str = include_str!("../../../data/en/words.sample.txt");

/// Words for typing without the daemon. Every process with a text field loads the DLL and
/// few of them ever lose the daemon, so the files are only read when that happens.
struct Dictionaries {
    dirs: Vec<PathBuf>,
    words: OnceLock<(Arc<MemLexicon>, Arc<EnglishLexicon>)>,
}

/// The x86 DLL lives in a subfolder and shares the data next to the native one.
fn install_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![dir.to_owned()];
    if dir.file_name().is_some_and(|arch| arch == "x86") {
        dirs.extend(dir.parent().map(Path::to_owned));
    }
    dirs
}

/// Prefers the compiled file, whose mapped pages are shared between processes.
fn load_lexicon(dirs: &[PathBuf]) -> MemLexicon {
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
        .unwrap_or_else(|| MemLexicon::from_tsv(SAMPLE_ZH).expect("sample lexicon"))
}

impl Dictionaries {
    fn new(dir: &Path) -> Self {
        Self {
            dirs: install_dirs(dir),
            words: OnceLock::new(),
        }
    }

    fn words(&self) -> &(Arc<MemLexicon>, Arc<EnglishLexicon>) {
        self.words.get_or_init(|| {
            let en = self
                .dirs
                .iter()
                .find_map(|dir| {
                    let list = fs::read_to_string(dir.join("english.txt")).ok()?;
                    EnglishLexicon::from_list(&list).ok()
                })
                .unwrap_or_else(|| EnglishLexicon::from_list(SAMPLE_EN).expect("sample words"));
            (Arc::new(load_lexicon(&self.dirs)), Arc::new(en))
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
            right_chars: RIGHT_CONTEXT_CHARS,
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

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

/// Whether `key` asks for a symbol palette, if one is assigned to its letter.
fn palette_letter(key: &KeyEvent) -> Option<char> {
    (key.mods == mods::CTRL | mods::ALT)
        .then_some(key.ch)?
        .filter(char::is_ascii_alphabetic)
        .map(|ch| ch.to_ascii_lowercase())
}

pub struct Frontend {
    dicts: Arc<Dictionaries>,
    /// The offline engine, once the field has needed it.
    engine: Option<Engine>,
    remote: Option<ImeClient>,
    program: String,
    preview: KeyPreview,
    update: Update,
    plugin_roots: Vec<PathBuf>,
    config: PathBuf,
    config_stamp: Option<SystemTime>,
    settings: Settings,
    sent_surrounding: bool,
    /// The composition as last drawn.
    shown: Vec<u16>,
    /// Keys that rebuild the composition offline, or `None` if some of them depended on
    /// the daemon's candidates or predictions.
    journal: Option<Vec<KeyEvent>>,
}

impl Frontend {
    fn new(dicts: Arc<Dictionaries>) -> Self {
        let mut frontend = Self {
            engine: None,
            remote: None,
            program: String::new(),
            preview: KeyPreview::default(),
            update: Update::default(),
            plugin_roots: std::iter::once(paths::data_dir())
                .chain(dicts.dirs.iter().cloned())
                .collect(),
            config: paths::config_dir().join("config"),
            config_stamp: None,
            settings: Settings::default(),
            sent_surrounding: false,
            shown: Vec::new(),
            journal: Some(Vec::new()),
            dicts,
        };
        frontend.reset();
        frontend
    }

    fn engine(&mut self) -> &mut Engine {
        self.engine.get_or_insert_with(|| {
            let (zh, en) = self.dicts.words();
            let mut engine = Engine::new(
                Box::new(Dachen),
                zh.clone(),
                en.clone(),
                EngineConfig {
                    enable_llm: false,
                    word_completion: None,
                    ..EngineConfig::default()
                },
            );
            engine.handle(ShellMsg::FocusIn {
                ctx: CTX,
                program: self.program.clone(),
                caps: self.preview.caps | caps::SENSITIVE,
            });
            engine
        })
    }

    /// Gives the offline engine the current field, if the engine exists already.
    fn focus_engine(&mut self) {
        if let Some(engine) = self.engine.as_mut() {
            engine.handle(ShellMsg::Destroy { ctx: CTX });
            engine.handle(ShellMsg::FocusIn {
                ctx: CTX,
                program: self.program.clone(),
                caps: self.preview.caps | caps::SENSITIVE,
            });
        }
    }

    fn reset(&mut self) {
        if let Some(mut client) = self.remote.take()
            && self.preview.composing
        {
            // The composition stays in the document as typed text, so let the daemon record it.
            client.request(ShellMsg::FocusOut { ctx: CTX }, CTX);
        }
        self.preview = KeyPreview {
            caps: caps::PREEDIT,
            ..KeyPreview::default()
        };
        self.program.clear();
        self.sent_surrounding = false;
        self.shown.clear();
        self.journal = Some(Vec::new());
        self.focus_engine();
        self.update = Update::default();
    }

    fn focus(&mut self, program: String, use_daemon: bool) {
        let endpoint =
            std::env::var("CHENGYI_IME_ENDPOINT").unwrap_or_else(|_| paths::ipc_endpoint());
        self.focus_at(program, use_daemon.then_some(endpoint));
    }

    fn focus_at(&mut self, program: String, endpoint: Option<String>) {
        self.reset();
        self.preview.caps = caps::PREEDIT | ime_core::privacy::caps_for(&program);
        self.program = program;
        // Keep the offline engine on the same field policy if the pipe goes away mid-session.
        self.focus_engine();
        self.remote = endpoint.map(ImeClient::new);
        self.focus_remote();
    }

    /// Announces the field, which also makes the daemon read its settings.
    fn focus_remote(&mut self) {
        let msg = ShellMsg::FocusIn {
            ctx: CTX,
            program: self.program.clone(),
            caps: self.preview.caps,
        };
        let Some(client) = self.remote.as_mut() else {
            return;
        };
        let stamp = modified(&self.config);
        if client.request_result(msg, CTX).is_some() {
            self.config_stamp = stamp;
            self.settings = Settings::load(&self.config);
        } else {
            self.remote = None;
        }
    }

    /// Applies settings saved while the field kept the focus. Call it between compositions.
    fn refresh(&mut self) {
        let idle = !self.preview.composing && !self.preview.candidates && !self.preview.ghost;
        if idle && self.remote.is_some() && modified(&self.config) != self.config_stamp {
            self.focus_remote();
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

    /// Reads the pending actions and returns whether the daemon is still there.
    fn update_remote(&mut self) -> bool {
        let Some(client) = self.remote.as_mut() else {
            return false;
        };
        let actions = client.take_actions().into_iter().map(|(_, a)| a).collect();
        let connected = client.is_connected();
        self.update = Update::from(Response {
            handled: false,
            actions,
        });
        if connected && let Some(text) = self.update.preedit.as_ref() {
            self.preview.composing = !text.is_empty();
            self.preview.ghost = !self.update.ghost.is_empty();
            // A palette search without matches still owns the keyboard.
            self.preview.candidates = self.update.picker || !self.update.candidates.is_empty();
            self.shown.clone_from(text);
        }
        if !self.preview.composing {
            self.journal = Some(Vec::new());
        } else if !self.update.commit.is_empty() || self.preview.candidates {
            self.journal = None;
        }
        connected
    }

    /// Carries on with the offline engine after the daemon went away. `lost` is the key
    /// that it did not answer.
    fn recover(&mut self, lost: Option<KeyEvent>) -> bool {
        self.remote = None;
        let before = std::mem::take(&mut self.preview);
        self.preview.caps = before.caps;
        let journal = self.journal.replace(Vec::new());
        let mut commit = std::mem::take(&mut self.update.commit);
        let notice = std::mem::take(&mut self.update.notice);
        let mut actions = Vec::new();
        let mut closed = !before.composing && before.candidates;
        if before.composing {
            match journal.filter(|_| commit.is_empty()) {
                Some(keys) => {
                    for key in keys {
                        actions.extend(self.offline(key).actions);
                    }
                }
                None => {
                    // The words came from the daemon, so keep them as they were shown.
                    // A commit that arrived last already covers the start of them.
                    if let Some(rest) = self.shown.strip_prefix(commit.as_slice()) {
                        commit.extend_from_slice(rest);
                    }
                    closed = true;
                }
            }
        }
        self.shown.clear();
        let mut handled = false;
        if let Some(key) = lost {
            // This key was meant for the text or the list that has just been closed.
            handled = closed && (before.candidates || key.named != NamedKey::None);
            if !handled {
                let response = self.offline(key);
                handled = response.handled;
                actions.extend(response.actions);
            }
        }
        self.update = Update::from(Response { handled, actions });
        commit.append(&mut self.update.commit);
        self.update.commit = commit;
        self.update.notice.splice(..0, notice);
        // Always replace what the daemon last drew.
        self.update.preedit.get_or_insert_default();
        handled
    }

    fn offline(&mut self, key: KeyEvent) -> Response {
        if palette_letter(&key).is_some() {
            let plugins = ime_plugin::Plugins::load(&self.plugin_roots);
            self.engine().set_symbol_palettes(plugins.palettes);
        }
        let engine = self.engine();
        let response = engine.handle(ShellMsg::Key { ctx: CTX, key });
        drop(engine.take_effects());
        response
    }

    fn key(&mut self, key: KeyEvent) -> bool {
        let Some(client) = self.remote.as_mut() else {
            let response = self.offline(key);
            let handled = response.handled;
            self.update = Update::from(response);
            return handled;
        };
        let msg = ShellMsg::Key {
            ctx: CTX,
            key: key.clone(),
        };
        let handled = client.request(msg, CTX);
        let accepts_ghost =
            self.preview.ghost && matches!(key.named, NamedKey::Right | NamedKey::Tab);
        if !self.update_remote() {
            return self.recover(Some(key));
        }
        if accepts_ghost && self.preview.composing {
            self.journal = None;
        }
        if self.preview.composing
            && let Some(journal) = self.journal.as_mut()
        {
            journal.push(key);
        }
        handled
    }

    fn test_key(&self, key: &KeyEvent) -> bool {
        if let Some(letter) = palette_letter(key) {
            // Leave other Ctrl+Alt shortcuts to the application.
            return self.preview.caps & caps::PASSWORD == 0
                && ime_plugin::palette_shortcuts(&self.plugin_roots).contains(&letter);
        }
        match &self.engine {
            Some(engine) if self.remote.is_none() => engine.would_handle_key(CTX, key),
            // Without an engine nothing has been typed offline yet.
            _ => self.preview.would_handle(&Dachen, key),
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
        if !self.update_remote() {
            self.recover(None);
        }
        self.update.preedit.is_some()
            || !self.update.commit.is_empty()
            || !self.update.notice.is_empty()
    }
}

#[derive(Default)]
struct Update {
    commit: Vec<u16>,
    preedit: Option<Vec<u16>>,
    segments: Vec<Segment>,
    ghost: Vec<u16>,
    /// What a symbol palette is searching for.
    hint: Vec<u16>,
    notice: Vec<u16>,
    cursor: usize,
    candidates: Vec<Vec<u16>>,
    selected: usize,
    picker: bool,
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
                    update.hint.clear();
                    update.segments.clear();
                    update.picker = false;
                    for segment in segments {
                        if segment.style & style::SYMBOL_PICKER != 0 {
                            update.picker = true;
                            update.hint.extend(segment.text.encode_utf16());
                        } else if segment.style & style::GHOST != 0 {
                            update.ghost.extend(segment.text.encode_utf16());
                        } else {
                            text.push_str(&segment.text);
                            update.segments.push(Segment {
                                len: segment.text.encode_utf16().count(),
                                style: segment.style,
                            });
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
                Action::Notice(text) => {
                    if !update.notice.is_empty() {
                        update.notice.push(u16::from(b'\n'));
                    }
                    update.notice.extend(text.encode_utf16());
                }
            }
        }
        update
    }
}

/// A styled run of the preedit, in UTF-16 units.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Segment {
    len: usize,
    style: u32,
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
    hint: Text,
    notice: Text,
    cursor: usize,
    segment_count: usize,
    candidate_count: usize,
    selected: usize,
    page_size: usize,
    picker: bool,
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
    static DICTS: OnceLock<Arc<Dictionaries>> = OnceLock::new();
    // The DLL passes an explicit length and keeps the path alive during the call.
    let units = unsafe { slice::from_raw_parts(dir, len) };
    let Ok(dir) = String::from_utf16(units) else {
        return std::ptr::null_mut();
    };
    let dicts = DICTS.get_or_init(|| Arc::new(Dictionaries::new(Path::new(&dir))));
    Box::into_raw(Box::new(Frontend::new(dicts.clone())))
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
        hint: update.hint.as_slice().into(),
        notice: update.notice.as_slice().into(),
        cursor: update.cursor,
        segment_count: update.segments.len(),
        candidate_count: update.candidates.len(),
        selected: update.selected,
        page_size: frontend.page_size(),
        picker: update.picker,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn chengyi_tsf_has_remote(frontend: &Frontend) -> bool {
    frontend.remote.is_some()
}

#[unsafe(no_mangle)]
pub extern "C" fn chengyi_tsf_refresh(frontend: &mut Frontend) {
    frontend.refresh();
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
extern "C" fn chengyi_tsf_segment(frontend: &Frontend, index: usize) -> Segment {
    let segments = &frontend.update.segments;
    segments.get(index).copied().unwrap_or_default()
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
