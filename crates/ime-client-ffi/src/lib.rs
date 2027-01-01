#![allow(clippy::missing_safety_doc)]

use ime_platform::{paths, transport};
use ime_protocol::{
    Action, AdminReply, AdminReq, CtxId, Frame, FrameBuf, KeyEvent, ModelInfo, ModelState,
    NamedKey, ShellMsg, WordInfo, caps, privacy,
};
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::{self, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

const REQUEST_TIMEOUT: Duration = Duration::from_millis(100);
const RECONNECT_INTERVAL: Duration = Duration::from_millis(500);
const ADMIN_TIMEOUT: Duration = Duration::from_secs(15);

pub const IME_ACT_COMMIT: u32 = 1;
pub const IME_ACT_PREEDIT_BEGIN: u32 = 2;
pub const IME_ACT_PREEDIT_SEG: u32 = 3;
pub const IME_ACT_PREEDIT_END: u32 = 4;
pub const IME_ACT_CANDS_BEGIN: u32 = 5;
pub const IME_ACT_CAND: u32 = 6;
pub const IME_ACT_CANDS_END: u32 = 7;
pub const IME_ACT_NOTICE: u32 = 8;

pub const IME_MODEL_DISABLED: u32 = 0;
pub const IME_MODEL_LOADING: u32 = 1;
pub const IME_MODEL_READY: u32 = 2;
pub const IME_MODEL_IDLE: u32 = 3;
pub const IME_MODEL_FAILED: u32 = 4;

#[repr(C)]
pub struct ImeAction {
    pub kind: u32,
    pub ctx: u64,
    pub text: *const c_char,
    pub value: u32,
}

pub type ImeActionFn = extern "C" fn(user: *mut c_void, action: *const ImeAction);

pub type ImePluginFn = extern "C" fn(
    user: *mut c_void,
    name: *const c_char,
    description: *const c_char,
    words: u32,
    phrases: u32,
    abbrevs: u32,
);

pub type ImeWordFn = extern "C" fn(
    user: *mut c_void,
    zhuyin: *const c_char,
    text: *const c_char,
    count: u32,
    manual: c_int,
);

pub type ImeModelFn = extern "C" fn(
    user: *mut c_void,
    path: *const c_char,
    state: u32,
    device: *const c_char,
    error: *const c_char,
    locked: c_int,
);

const UNEXPECTED_REPLY: &str = "輸入法服務回應了非預期的內容";

struct Focus {
    program: String,
    caps: u32,
    private: bool,
    surrounding: Option<SurroundingSnapshot>,
}

struct SurroundingSnapshot {
    text: String,
    cursor: u32,
}

impl SurroundingSnapshot {
    fn message(&self, ctx: CtxId) -> ShellMsg {
        ShellMsg::Surrounding {
            ctx,
            text: self.text.clone(),
            cursor: self.cursor,
        }
    }
}

fn is_timeout(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

pub struct ImeClient {
    endpoint: String,
    stream: Option<transport::Stream>,
    connection_epoch: u64,
    buf: FrameBuf,
    queue: VecDeque<(CtxId, Action)>,
    contexts: HashMap<CtxId, Focus>,
    next_id: u32,
    last_attempt: Option<Instant>,
    reconnect_interval: Duration,
    timeout: Duration,
    admin_timeout: Duration,
    admin_reply: Option<(u32, AdminReply)>,
    admin_wait: Option<u32>,
    last_error: CString,
}

#[derive(Clone, Copy)]
enum ResponseBoundary {
    Ordinary,
    Focus,
    Surrounding,
}

impl ImeClient {
    pub fn new(endpoint: impl Into<String>) -> Self {
        ImeClient {
            endpoint: endpoint.into(),
            stream: None,
            connection_epoch: 0,
            buf: FrameBuf::default(),
            queue: VecDeque::new(),
            contexts: HashMap::new(),
            next_id: 1,
            last_attempt: None,
            reconnect_interval: RECONNECT_INTERVAL,
            timeout: REQUEST_TIMEOUT,
            admin_timeout: ADMIN_TIMEOUT,
            admin_reply: None,
            admin_wait: None,
            last_error: CString::default(),
        }
    }

    pub fn is_connected(&self) -> bool {
        self.stream.is_some()
    }

    fn disconnect(&mut self) {
        if self.stream.take().is_none() {
            return;
        }
        self.queue.retain(|(_, action)| {
            !matches!(action, Action::Preedit { .. } | Action::Candidates { .. })
        });
        for &ctx in self.contexts.keys() {
            self.queue.extend([
                (
                    ctx,
                    Action::Preedit {
                        segments: Vec::new(),
                        cursor: 0,
                    },
                ),
                (
                    ctx,
                    Action::Candidates {
                        items: Vec::new(),
                        selected: 0,
                    },
                ),
            ]);
        }
    }

    fn connect(&mut self, skip: Option<CtxId>) -> bool {
        if self.stream.is_some() {
            return true;
        }
        if self
            .last_attempt
            .is_some_and(|t| t.elapsed() < self.reconnect_interval)
        {
            return false;
        }
        self.last_attempt = Some(Instant::now());
        let Ok(stream) = transport::connect(&self.endpoint) else {
            return false;
        };
        if stream.set_write_timeout(Some(self.timeout)).is_err() {
            return false;
        }
        self.stream = Some(stream);
        self.connection_epoch = self.connection_epoch.wrapping_add(1).max(1);
        self.buf = FrameBuf::default();

        let replay: Vec<_> = self
            .contexts
            .iter()
            .filter(|(c, _)| Some(**c) != skip)
            .map(|(&ctx, f)| (ctx, f.program.clone(), f.caps))
            .collect();
        for (ctx, program, caps) in replay {
            self.exchange(
                ShellMsg::FocusIn { ctx, program, caps },
                ctx,
                ResponseBoundary::Focus,
            );
            if let Some(msg) = self.contexts[&ctx]
                .surrounding
                .as_ref()
                .map(|snapshot| snapshot.message(ctx))
            {
                self.exchange(msg, ctx, ResponseBoundary::Surrounding);
            }
            if self.stream.is_none() {
                return false;
            }
        }
        true
    }

    fn pump(&mut self, want: Option<(u32, CtxId, ResponseBoundary)>) -> io::Result<Option<bool>> {
        let stream = self.stream.as_mut().ok_or(io::ErrorKind::NotConnected)?;
        let mut tmp = [0u8; 8192];
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.buf.push(&tmp[..n]).map_err(io::Error::from)?;
        let mut found = None;
        while let Some(frame) = self.buf.pop() {
            let frame = match frame {
                Ok(frame) => frame,
                Err(_) if found.is_some() => {
                    self.disconnect();
                    return Ok(found);
                }
                Err(e) => return Err(e.into()),
            };
            match frame {
                Frame::Response { id, resp } => {
                    if let Some((_, ctx, boundary)) = want.filter(|&(wanted, _, _)| wanted == id) {
                        match boundary {
                            ResponseBoundary::Focus => {
                                // Keep commits and notices across field transitions.
                                self.queue.retain(|(target, action)| {
                                    *target != ctx
                                        || matches!(action, Action::Commit(_) | Action::Notice(_))
                                });
                            }
                            ResponseBoundary::Surrounding => {
                                // An earlier push can describe the old surrounding text.
                                // Keep each UI element unless the response replaces it.
                                let preedit = resp
                                    .actions
                                    .iter()
                                    .any(|a| matches!(a, Action::Preedit { .. }));
                                let candidates = resp
                                    .actions
                                    .iter()
                                    .any(|a| matches!(a, Action::Candidates { .. }));
                                if preedit || candidates {
                                    self.queue.retain(|(target, action)| {
                                        *target != ctx
                                            || match action {
                                                Action::Preedit { .. } => !preedit,
                                                Action::Candidates { .. } => !candidates,
                                                _ => true,
                                            }
                                    });
                                }
                            }
                            ResponseBoundary::Ordinary => {}
                        }
                        self.queue_actions(ctx, resp.actions);
                        found = Some(resp.handled);
                    }
                }
                Frame::Push { ctx, actions } => {
                    self.queue_actions(ctx, actions);
                }
                Frame::AdminReply { id, reply } => {
                    // Only the awaited id may fill the slot; stale replies must not overwrite it.
                    if self.admin_wait == Some(id) {
                        self.admin_reply = Some((id, reply));
                    }
                }
                Frame::Request { .. } | Frame::Admin { .. } => {}
            }
        }
        Ok(found)
    }

    fn queue_actions(&mut self, ctx: CtxId, actions: Vec<Action>) {
        if actions
            .iter()
            .any(|action| matches!(action, Action::Commit(_)))
            && let Some(focus) = self.contexts.get_mut(&ctx)
        {
            // The daemon appends committed text to its own context. The next
            // editor snapshot must replace that context even if its bytes repeat.
            focus.surrounding = None;
        }
        self.queue
            .extend(actions.into_iter().map(|action| (ctx, action)));
    }

    fn exchange(&mut self, msg: ShellMsg, ctx: CtxId, boundary: ResponseBoundary) -> Option<bool> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let frame = Frame::Request { id, msg }.encode().ok()?;
        let written = self.stream.as_mut()?.write_all(&frame);
        if written.is_err() {
            self.disconnect();
            return None;
        }
        let deadline = Instant::now() + self.timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.disconnect();
                return None;
            }
            let stream = self.stream.as_mut()?;
            if stream.set_read_timeout(Some(left)).is_err() {
                self.disconnect();
                return None;
            }
            match self.pump(Some((id, ctx, boundary))) {
                Ok(Some(handled)) => return Some(handled),
                Ok(None) => {}
                Err(_) => {
                    self.disconnect();
                    return None;
                }
            }
        }
    }

    pub fn admin(&mut self, req: AdminReq) -> Result<AdminReply, String> {
        let r = self.admin_inner(req);
        self.admin_wait = None;
        self.admin_reply = None;
        r
    }

    fn admin_inner(&mut self, req: AdminReq) -> Result<AdminReply, String> {
        self.last_attempt = None;
        if !self.connect(None) {
            return Err("無法連線到輸入法服務，請確認 chengyi-ime-daemon 已啟動".to_string());
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.admin_reply = None;
        self.admin_wait = Some(id);
        let frame = Frame::Admin { id, req }
            .encode()
            .map_err(|e| e.to_string())?;
        let write = self.stream.as_mut().map(|s| s.write_all(&frame));
        if !matches!(write, Some(Ok(()))) {
            self.disconnect();
            return Err("寫入輸入法服務失敗".to_string());
        }
        let deadline = Instant::now() + self.admin_timeout;
        loop {
            if let Some((got, reply)) = self.admin_reply.take()
                && got == id
            {
                return Ok(reply);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.disconnect();
                return Err("輸入法服務沒有回應".to_string());
            }
            let Some(stream) = self.stream.as_mut() else {
                return Err("與輸入法服務的連線中斷".to_string());
            };
            if stream.set_read_timeout(Some(left)).is_err() {
                self.disconnect();
                return Err("與輸入法服務的連線中斷".to_string());
            }
            match self.pump(None) {
                Ok(_) => {}
                Err(e) if is_timeout(&e) => {
                    self.disconnect();
                    return Err("輸入法服務沒有回應".to_string());
                }
                Err(_) => {
                    self.disconnect();
                    return Err("與輸入法服務的連線中斷".to_string());
                }
            }
        }
    }

    fn list_words(&mut self) -> Result<(u32, Vec<WordInfo>), String> {
        let mut req = AdminReq::ListWords;
        let mut out = Vec::new();
        let mut expected = None;
        loop {
            let (total, page) = match self.admin(req)? {
                AdminReply::Words { total, words } => (total, words),
                AdminReply::Error(msg) => return Err(msg),
                _ => return Err(UNEXPECTED_REPLY.to_string()),
            };
            // Keep the existing manager display cap even when several frames are needed.
            let limit = (total as usize).min(ime_protocol::MAX_WORDS);
            if expected.is_some_and(|n| n != total) || (page.is_empty() && out.len() < limit) {
                return Err("詞表已變更或無法讀取，請重新整理".into());
            }
            expected = Some(total);
            out.extend(page.into_iter().take(limit - out.len()));
            if out.len() == limit {
                return Ok((total, out));
            }
            req = AdminReq::ListWordsFrom {
                offset: out.len() as u32,
            };
        }
    }

    pub fn request(&mut self, msg: ShellMsg, ctx: CtxId) -> bool {
        self.request_result(msg, ctx).unwrap_or(false)
    }

    pub fn request_result(&mut self, msg: ShellMsg, ctx: CtxId) -> Option<bool> {
        let focusing = matches!(msg, ShellMsg::FocusIn { .. });
        let boundary = match &msg {
            ShellMsg::FocusIn { program, caps, .. } => {
                let privacy = caps::PASSWORD | caps::SENSITIVE | caps::TERMINAL;
                self.contexts.insert(
                    ctx,
                    Focus {
                        program: program.clone(),
                        caps: *caps,
                        private: (*caps | privacy::caps_for(program)) & privacy != 0,
                        surrounding: None,
                    },
                );
                ResponseBoundary::Focus
            }
            ShellMsg::Destroy { .. } | ShellMsg::FocusOut { .. } => {
                self.contexts.remove(&ctx);
                ResponseBoundary::Focus
            }
            ShellMsg::Reset { .. } => ResponseBoundary::Focus,
            _ => ResponseBoundary::Ordinary,
        };
        if !self.connect(focusing.then_some(ctx)) {
            return None;
        }
        self.exchange(msg, ctx, boundary)
    }

    pub fn sync_surrounding(
        &mut self,
        ctx: CtxId,
        bytes: &[u8],
        cursor: usize,
        right_chars: usize,
    ) {
        let Some(focus) = self.contexts.get_mut(&ctx) else {
            return;
        };
        if focus.private {
            return;
        }

        let (left, right) = surrounding_parts(bytes, cursor, right_chars);
        let changed = !focus.surrounding.as_ref().is_some_and(|snapshot| {
            let (prev_left, prev_right) = snapshot.text.split_at(snapshot.cursor as usize);
            prev_left == left && prev_right == right
        });
        if changed {
            let mut text = String::with_capacity(left.len() + right.len());
            text.push_str(&left);
            text.push_str(right);
            focus.surrounding = Some(SurroundingSnapshot {
                text,
                cursor: left.len() as u32,
            });
        }

        if !self.is_connected() {
            // Reconnect sends the newest snapshot following its FocusIn.
            self.connect(None);
        } else if changed {
            let msg = self.contexts[&ctx]
                .surrounding
                .as_ref()
                .unwrap()
                .message(ctx);
            self.exchange(msg, ctx, ResponseBoundary::Surrounding);
        }
    }

    pub fn read_ready(&mut self) {
        let Some(stream) = self.stream.as_mut() else {
            return;
        };
        if stream.set_nonblocking(true).is_err() {
            self.disconnect();
            return;
        }
        loop {
            match self.pump(None) {
                Ok(_) => {}
                Err(e) if is_timeout(&e) => break,
                Err(_) => {
                    self.disconnect();
                    return;
                }
            }
        }
        if let Some(stream) = self.stream.as_mut()
            && stream.set_nonblocking(false).is_err()
        {
            self.disconnect();
        }
    }

    pub fn has_actions(&self) -> bool {
        !self.queue.is_empty()
    }

    pub fn take_actions(&mut self) -> Vec<(CtxId, Action)> {
        self.queue.drain(..).collect()
    }

    #[cfg(unix)]
    fn raw_fd(&self) -> c_int {
        use std::os::fd::AsRawFd;
        self.stream.as_ref().map_or(-1, AsRawFd::as_raw_fd)
    }

    #[cfg(not(unix))]
    fn raw_fd(&self) -> c_int {
        -1
    }
}

unsafe fn text(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

fn guard<T>(default: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(default)
}

unsafe fn client<'a>(c: *mut ImeClient) -> Option<&'a mut ImeClient> {
    unsafe { c.as_mut() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_client_new(endpoint: *const c_char) -> *mut ImeClient {
    guard(std::ptr::null_mut(), || {
        let endpoint = if endpoint.is_null() {
            paths::ipc_endpoint()
        } else {
            unsafe { text(endpoint) }
        };
        Box::into_raw(Box::new(ImeClient::new(endpoint)))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_client_free(c: *mut ImeClient) {
    guard((), || {
        if !c.is_null() {
            drop(unsafe { Box::from_raw(c) });
        }
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_client_fd(c: *mut ImeClient) -> c_int {
    guard(-1, || {
        let Some(c) = (unsafe { client(c) }) else {
            return -1;
        };
        c.connect(None);
        c.raw_fd()
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_client_current_fd(c: *mut ImeClient) -> c_int {
    guard(-1, || unsafe { client(c) }.map_or(-1, |c| c.raw_fd()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_client_poll(c: *mut ImeClient) -> c_int {
    guard(0, || {
        let Some(c) = (unsafe { client(c) }) else {
            return 0;
        };
        if c.connect(None) {
            c.read_ready();
        }
        c_int::from(c.is_connected())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_client_connection_epoch(c: *mut ImeClient) -> u64 {
    guard(0, || {
        unsafe { client(c) }
            .filter(|c| c.is_connected())
            .map_or(0, |c| c.connection_epoch)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_client_read_ready(c: *mut ImeClient) {
    guard((), || {
        if let Some(c) = unsafe { client(c) } {
            c.read_ready();
        }
    })
}

fn send(c: *mut ImeClient, ctx: CtxId, msg: ShellMsg) -> c_int {
    match unsafe { client(c) } {
        Some(c) => c_int::from(c.request(msg, ctx)),
        None => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_focus_in(
    c: *mut ImeClient,
    ctx: u64,
    program: *const c_char,
    caps: u32,
) -> c_int {
    guard(0, || {
        let program = unsafe { text(program) };
        send(c, ctx, ShellMsg::FocusIn { ctx, program, caps })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_focus_out(c: *mut ImeClient, ctx: u64) -> c_int {
    guard(0, || send(c, ctx, ShellMsg::FocusOut { ctx }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_reset(c: *mut ImeClient, ctx: u64) -> c_int {
    guard(0, || send(c, ctx, ShellMsg::Reset { ctx }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_destroy(c: *mut ImeClient, ctx: u64) -> c_int {
    guard(0, || send(c, ctx, ShellMsg::Destroy { ctx }))
}

#[unsafe(no_mangle)]
pub extern "C" fn ime_surrounding_chars() -> usize {
    ime_protocol::SURROUNDING_CHARS
}

fn surrounding_parts(bytes: &[u8], cursor: usize, right_chars: usize) -> (Cow<'_, str>, &str) {
    // Bound reads and allocation even when the caller supplies the entire document.
    let mut end = cursor.min(bytes.len());
    while end > 0 && end < bytes.len() && bytes[end] & 0xc0 == 0x80 {
        end -= 1;
    }
    let mut start = end.saturating_sub(4 * ime_protocol::SURROUNDING_CHARS);
    while start < end && bytes[start] & 0xc0 == 0x80 {
        start += 1;
    }
    let prefix = String::from_utf8_lossy(&bytes[start..end]);
    let offset = prefix
        .char_indices()
        .rev()
        .nth(ime_protocol::SURROUNDING_CHARS - 1)
        .map_or(0, |(i, _)| i);
    let left = match prefix {
        Cow::Borrowed(prefix) => Cow::Borrowed(&prefix[offset..]),
        Cow::Owned(mut prefix) => {
            prefix.drain(..offset);
            Cow::Owned(prefix)
        }
    };
    let mut suffix = "";
    let right_chars = right_chars.min(ime_protocol::RIGHT_CONTEXT_CHARS);
    if right_chars != 0 && end == cursor {
        let mut right_end = end.saturating_add(4 * right_chars).min(bytes.len());
        while right_end > end && right_end < bytes.len() && bytes[right_end] & 0xc0 == 0x80 {
            right_end -= 1;
        }
        if let Ok(right) = std::str::from_utf8(&bytes[end..right_end]) {
            let cut = right
                .char_indices()
                .nth(right_chars)
                .map_or(right.len(), |(i, _)| i);
            suffix = &right[..cut];
        }
    }
    (left, suffix)
}

fn surrounding_window(bytes: &[u8], cursor: usize, right_chars: usize) -> (String, u32) {
    let (left, right) = surrounding_parts(bytes, cursor, right_chars);
    let wire_cursor = left.len() as u32;
    let mut text = left.into_owned();
    text.push_str(right);
    (text, wire_cursor)
}

fn send_surrounding(c: *mut ImeClient, ctx: u64, bytes: &[u8], cursor: usize) -> c_int {
    let (text, cursor) = surrounding_window(bytes, cursor, 0);
    send(c, ctx, ShellMsg::Surrounding { ctx, text, cursor })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_surrounding(
    c: *mut ImeClient,
    ctx: u64,
    text: *const c_char,
    cursor: u32,
) -> c_int {
    guard(0, || {
        let bytes = if text.is_null() || cursor == 0 {
            &[][..]
        } else {
            unsafe { CStr::from_ptr(text) }.to_bytes()
        };
        send_surrounding(c, ctx, bytes, cursor as usize)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_surrounding_n(
    c: *mut ImeClient,
    ctx: u64,
    text: *const c_char,
    len: usize,
    cursor: usize,
) -> c_int {
    guard(0, || {
        if len > isize::MAX as usize {
            return 0;
        }
        let bytes = if text.is_null() || len == 0 || cursor == 0 {
            &[][..]
        } else {
            // The caller supplies len readable bytes for the duration of the call.
            unsafe { std::slice::from_raw_parts(text.cast(), len) }
        };
        send_surrounding(c, ctx, bytes, cursor)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_surrounding_with_right_n(
    c: *mut ImeClient,
    ctx: u64,
    text: *const c_char,
    len: usize,
    cursor: usize,
) -> c_int {
    guard(0, || {
        let Some(c) = (unsafe { client(c) }) else {
            return 0;
        };
        let Some(focus) = c.contexts.get(&ctx) else {
            return 0;
        };
        if focus.private || text.is_null() || len > isize::MAX as usize {
            return 0;
        }
        // The caller supplies len readable bytes for the duration of the call.
        let bytes = unsafe { std::slice::from_raw_parts(text.cast(), len) };
        let (text, cursor) = surrounding_window(bytes, cursor, ime_protocol::RIGHT_CONTEXT_CHARS);
        c_int::from(c.request(ShellMsg::Surrounding { ctx, text, cursor }, ctx))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_sync_surrounding_n(
    c: *mut ImeClient,
    ctx: u64,
    text: *const c_char,
    len: usize,
    cursor: usize,
    right_chars: usize,
) {
    guard((), || {
        let Some(c) = (unsafe { client(c) }) else {
            return;
        };
        if text.is_null() || len > isize::MAX as usize {
            return;
        }
        // The caller supplies len readable bytes for the duration of the call.
        let bytes = unsafe { std::slice::from_raw_parts(text.cast(), len) };
        c.sync_surrounding(ctx, bytes, cursor, right_chars);
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_key(
    c: *mut ImeClient,
    ctx: u64,
    unicode: u32,
    named: u32,
    mods: u32,
) -> c_int {
    guard(0, || {
        let Ok(named) = NamedKey::try_from(named) else {
            return 0;
        };
        let key = KeyEvent {
            ch: char::from_u32(unicode).filter(|&ch| ch != '\0'),
            named,
            mods,
        };
        send(c, ctx, ShellMsg::Key { ctx, key })
    })
}

fn admin_done(c: *mut ImeClient, req: AdminReq) -> c_int {
    let Some(c) = (unsafe { client(c) }) else {
        return 0;
    };
    let result = match c.admin(req) {
        Ok(AdminReply::Done) => return 1,
        Ok(AdminReply::Error(msg)) | Err(msg) => msg,
        Ok(_) => UNEXPECTED_REPLY.to_string(),
    };
    c.last_error = CString::new(result.replace('\0', "")).unwrap_or_default();
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_admin_error(c: *mut ImeClient) -> *const c_char {
    guard(c"".as_ptr(), || match unsafe { client(c) } {
        Some(c) => c.last_error.as_ptr(),
        None => c"".as_ptr(),
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_admin_list(
    c: *mut ImeClient,
    f: Option<ImeWordFn>,
    user: *mut c_void,
    total: *mut u32,
) -> c_int {
    guard(0, || {
        let Some(c) = (unsafe { client(c) }) else {
            return 0;
        };
        let Some(f) = f else {
            return 0;
        };
        let msg = match c.list_words() {
            Ok((n, words)) => {
                if let Some(t) = unsafe { total.as_mut() } {
                    *t = n;
                }
                for WordInfo {
                    zhuyin,
                    text,
                    count,
                    manual,
                } in words
                {
                    let z = CString::new(zhuyin.replace('\0', "")).unwrap_or_default();
                    let t = CString::new(text.replace('\0', "")).unwrap_or_default();
                    f(user, z.as_ptr(), t.as_ptr(), count, c_int::from(manual));
                }
                return 1;
            }
            Err(msg) => msg,
        };
        c.last_error = CString::new(msg.replace('\0', "")).unwrap_or_default();
        0
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_admin_list_plugins(
    c: *mut ImeClient,
    f: Option<ImePluginFn>,
    user: *mut c_void,
) -> c_int {
    guard(0, || {
        let Some(c) = (unsafe { client(c) }) else {
            return 0;
        };
        let Some(f) = f else {
            return 0;
        };
        let msg = match c.admin(AdminReq::ListPlugins) {
            Ok(AdminReply::Plugins(plugins)) => {
                for plugin in plugins {
                    let name = CString::new(plugin.name.replace('\0', "")).unwrap_or_default();
                    let description =
                        CString::new(plugin.description.replace('\0', "")).unwrap_or_default();
                    f(
                        user,
                        name.as_ptr(),
                        description.as_ptr(),
                        plugin.words,
                        plugin.phrases,
                        plugin.abbrevs,
                    );
                }
                return 1;
            }
            Ok(AdminReply::Error(msg)) | Err(msg) => msg,
            Ok(_) => UNEXPECTED_REPLY.to_string(),
        };
        c.last_error = CString::new(msg.replace('\0', "")).unwrap_or_default();
        0
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_admin_forget(c: *mut ImeClient, text: *const c_char) -> c_int {
    guard(0, || {
        let text = unsafe { self::text(text) };
        admin_done(c, AdminReq::ForgetWord { text })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_admin_add(
    c: *mut ImeClient,
    zhuyin: *const c_char,
    text: *const c_char,
) -> c_int {
    guard(0, || {
        let zhuyin = unsafe { self::text(zhuyin) };
        let text = unsafe { self::text(text) };
        admin_done(c, AdminReq::AddWord { zhuyin, text })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_admin_forget_learned(c: *mut ImeClient) -> c_int {
    guard(0, || admin_done(c, AdminReq::ForgetLearned))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_admin_clear_activity(c: *mut ImeClient) -> c_int {
    guard(0, || admin_done(c, AdminReq::ClearActivity))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_admin_clear_history(c: *mut ImeClient) -> c_int {
    guard(0, || admin_done(c, AdminReq::ClearHistory))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_admin_version(
    c: *mut ImeClient,
    f: Option<extern "C" fn(*mut c_void, *const c_char)>,
    user: *mut c_void,
) -> c_int {
    guard(0, || {
        let (Some(c), Some(f)) = (unsafe { client(c) }, f) else {
            return 0;
        };
        let Ok(AdminReply::Version(v)) = c.admin(AdminReq::Version) else {
            return 0;
        };
        if v.is_empty() || v.len() > 48 || !v.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            return 0;
        }
        let value = CString::new(v).unwrap_or_default();
        f(user, value.as_ptr());
        1
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_admin_model_status(
    c: *mut ImeClient,
    f: Option<ImeModelFn>,
    user: *mut c_void,
) -> c_int {
    guard(0, || {
        let Some(c) = (unsafe { client(c) }) else {
            return 0;
        };
        let Some(f) = f else {
            return 0;
        };
        let msg = match c.admin(AdminReq::ModelStatus) {
            Ok(AdminReply::Model(ModelInfo {
                path,
                state,
                device,
                error,
                locked,
            })) => {
                let state = match state {
                    ModelState::Disabled => IME_MODEL_DISABLED,
                    ModelState::Loading => IME_MODEL_LOADING,
                    ModelState::Ready => IME_MODEL_READY,
                    ModelState::Idle => IME_MODEL_IDLE,
                    ModelState::Failed => IME_MODEL_FAILED,
                };
                let cstr = |s: String| CString::new(s.replace('\0', "")).unwrap_or_default();
                let (path, device, error) = (cstr(path), cstr(device), cstr(error));
                f(
                    user,
                    path.as_ptr(),
                    state,
                    device.as_ptr(),
                    error.as_ptr(),
                    c_int::from(locked),
                );
                return 1;
            }
            Ok(AdminReply::Error(msg)) | Err(msg) => msg,
            Ok(_) => UNEXPECTED_REPLY.to_string(),
        };
        c.last_error = CString::new(msg.replace('\0', "")).unwrap_or_default();
        0
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_admin_set_model(c: *mut ImeClient, path: *const c_char) -> c_int {
    guard(0, || {
        let path = unsafe { text(path) };
        admin_done(c, AdminReq::SetModel { path })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ime_client_drain(
    c: *mut ImeClient,
    f: Option<ImeActionFn>,
    user: *mut c_void,
) -> usize {
    guard(0, || {
        let Some(c) = (unsafe { client(c) }) else {
            return 0;
        };
        let Some(f) = f else {
            return 0;
        };
        let actions = c.take_actions();
        let emit = |kind: u32, ctx: u64, text: &str, value: u32| {
            let s = CString::new(text.replace('\0', "")).unwrap_or_default();
            let a = ImeAction {
                kind,
                ctx,
                text: s.as_ptr(),
                value,
            };
            f(user, &a);
        };
        let n = actions.len();
        for (ctx, a) in actions {
            match a {
                Action::Commit(t) => emit(IME_ACT_COMMIT, ctx, &t, 0),
                Action::Preedit { segments, cursor } => {
                    emit(IME_ACT_PREEDIT_BEGIN, ctx, "", cursor);
                    for s in segments {
                        emit(IME_ACT_PREEDIT_SEG, ctx, &s.text, s.style);
                    }
                    emit(IME_ACT_PREEDIT_END, ctx, "", 0);
                }
                Action::Candidates { items, selected } => {
                    emit(IME_ACT_CANDS_BEGIN, ctx, "", selected);
                    for item in items {
                        emit(IME_ACT_CAND, ctx, &item, 0);
                    }
                    emit(IME_ACT_CANDS_END, ctx, "", 0);
                }
                Action::Notice(t) => emit(IME_ACT_NOTICE, ctx, &t, 0),
            }
        }
        n
    })
}

#[cfg(all(test, unix))]
mod tests;
