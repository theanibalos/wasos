#![no_std]

use core::cell::UnsafeCell;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

// Imports mínimos de wasos_v0: solo superficie 2D, entrada, log y servicio local 127.0.0.1.
// Cero imports de fs_*, storage_*, fetch_*, ws_* o nav_request.
#[link(wasm_import_module = "wasos_v0")]
unsafe extern "C" {
    fn surface_present(ptr: i32, width: i32, height: i32) -> i32;
    fn input_poll(out_ptr: i32) -> i32;
    fn log(ptr: i32, len: i32) -> i32;
    fn local_listen(host_ptr: i32, host_len: i32, port: i32) -> i64;
    fn local_accept(listener_id: i64) -> i64;
    fn local_recv(conn_id: i64, out_ptr: i32, out_cap: i32) -> i32;
    fn local_send(conn_id: i64, ptr: i32, len: i32) -> i32;
    fn local_close_conn(conn_id: i64) -> i32;
    fn local_close_listener(listener_id: i64) -> i32;
}

const BIND_HOST: &[u8] = b"127.0.0.1";
const DEFAULT_PORT: i32 = 7788;

const MAX_W: usize = 1024;
const MAX_H: usize = 768;
const EV_RESIZE: i32 = 8;

const MAX_ENTRIES: usize = 32;
const MAX_KEY_LEN: usize = 32;
const MAX_VAL_LEN: usize = 128;

const LOG_ROWS: usize = 8;
const LOG_LINE_LEN: usize = 64;

const REQ_CAP: usize = 2048;
const RESP_CAP: usize = 2048;
const MAX_IDLE_FRAMES: u32 = 120;
const RETRY_INTERVAL_FRAMES: u32 = 15;

// Códigos de error devueltos por LocalServerBridge (wasos_v0).
const ERR_FORBIDDEN: i64 = -5;
const ERR_STALE_GEN: i64 = -7;
const ERR_CLOSED: i64 = -12;
const ERR_CONSENT_REQUIRED: i64 = -13;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

#[derive(Clone, Copy)]
struct KvEntry {
    used: bool,
    key_len: usize,
    val_len: usize,
    key: [u8; MAX_KEY_LEN],
    val: [u8; MAX_VAL_LEN],
}

impl KvEntry {
    const fn empty() -> Self {
        Self {
            used: false,
            key_len: 0,
            val_len: 0,
            key: [0; MAX_KEY_LEN],
            val: [0; MAX_VAL_LEN],
        }
    }
}

#[derive(Clone, Copy)]
struct ReqLogEntry {
    status: u16,
    len: usize,
    text: [u8; LOG_LINE_LEN],
}

impl ReqLogEntry {
    const fn empty() -> Self {
        Self {
            status: 0,
            len: 0,
            text: [0; LOG_LINE_LEN],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListenStatus {
    WaitingConsent,
    Listening,
    Blocked,
}

struct State {
    w: usize,
    h: usize,
    dirty: bool,
    listener_id: i64,
    conn_id: i64,
    status: ListenStatus,
    last_listen_err: i64,
    retry_cooldown: u32,
    req_len: usize,
    idle_frames: u32,
    total_requests: u32,
    total_puts: u32,
    total_gets: u32,
    total_deletes: u32,
    log_head: usize,
    log_count: usize,
}

static FB: Cell<[u32; MAX_W * MAX_H]> = Cell(UnsafeCell::new([0; MAX_W * MAX_H]));
static EV_BUF: Cell<[u8; 16]> = Cell(UnsafeCell::new([0; 16]));
static REQ_BUF: Cell<[u8; REQ_CAP]> = Cell(UnsafeCell::new([0; REQ_CAP]));
static RESP_BUF: Cell<[u8; RESP_CAP]> = Cell(UnsafeCell::new([0; RESP_CAP]));
static BODY_BUF: Cell<[u8; 1024]> = Cell(UnsafeCell::new([0; 1024]));
static ENTRIES: Cell<[KvEntry; MAX_ENTRIES]> =
    Cell(UnsafeCell::new([KvEntry::empty(); MAX_ENTRIES]));
static REQ_LOGS: Cell<[ReqLogEntry; LOG_ROWS]> =
    Cell(UnsafeCell::new([ReqLogEntry::empty(); LOG_ROWS]));

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    w: 640,
    h: 400,
    dirty: true,
    listener_id: 0,
    conn_id: 0,
    status: ListenStatus::WaitingConsent,
    last_listen_err: 0,
    retry_cooldown: 0,
    req_len: 0,
    idle_frames: 0,
    total_requests: 0,
    total_puts: 0,
    total_gets: 0,
    total_deletes: 0,
    log_head: 0,
    log_count: 0,
}));

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

const COL_BG: u32 = rgba(15, 19, 27, 255);
const COL_HEADER: u32 = rgba(22, 29, 42, 255);
const COL_PANEL: u32 = rgba(24, 31, 44, 255);
const COL_BORDER: u32 = rgba(48, 62, 86, 255);
const COL_WHITE: u32 = rgba(238, 244, 252, 255);
const COL_MUTED: u32 = rgba(148, 166, 192, 255);
const COL_ACCENT: u32 = rgba(108, 186, 255, 255);
const COL_GREEN: u32 = rgba(46, 160, 96, 255);
const COL_AMBER: u32 = rgba(196, 132, 24, 255);
const COL_RED: u32 = rgba(190, 56, 56, 255);

fn log_str(msg: &[u8]) {
    unsafe {
        let _ = log(msg.as_ptr() as i32, msg.len() as i32);
    }
}

struct BufWriter<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl<'a> BufWriter<'a> {
    fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, len: 0 }
    }

    fn push_bytes(&mut self, bytes: &[u8]) {
        let avail = self.buf.len().saturating_sub(self.len);
        let n = bytes.len().min(avail);
        if n > 0 {
            self.buf[self.len..self.len + n].copy_from_slice(&bytes[..n]);
            self.len += n;
        }
    }

    fn push_u32(&mut self, mut v: u32) {
        let mut tmp = [0u8; 10];
        if v == 0 {
            self.push_bytes(b"0");
            return;
        }
        let mut i = tmp.len();
        while v > 0 && i > 0 {
            i -= 1;
            tmp[i] = b'0' + (v % 10) as u8;
            v /= 10;
        }
        self.push_bytes(&tmp[i..]);
    }
}

fn kv_count(entries: &[KvEntry; MAX_ENTRIES]) -> usize {
    let mut n = 0usize;
    let mut i = 0usize;
    while i < MAX_ENTRIES {
        if entries[i].used {
            n += 1;
        }
        i += 1;
    }
    n
}

fn bytes_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0usize;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

fn bytes_eq_ignore_ascii_case(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0usize;
    while i < a.len() {
        if a[i].to_ascii_lowercase() != b[i].to_ascii_lowercase() {
            return false;
        }
        i += 1;
    }
    true
}

fn is_valid_key(key: &[u8]) -> bool {
    if key.is_empty() || key.len() > MAX_KEY_LEN {
        return false;
    }
    // Bloquea traversal o separadores de ruta.
    let mut i = 0usize;
    while i < key.len() {
        let b = key[i];
        let ok = b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.';
        if !ok {
            return false;
        }
        if b == b'.' && i + 1 < key.len() && key[i + 1] == b'.' {
            return false;
        }
        i += 1;
    }
    true
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    if buf.len() < 4 {
        return None;
    }
    let mut i = 0usize;
    while i + 3 < buf.len() {
        if buf[i] == b'\r' && buf[i + 1] == b'\n' && buf[i + 2] == b'\r' && buf[i + 3] == b'\n' {
            return Some(i + 4);
        }
        i += 1;
    }
    None
}

fn parse_content_length(headers: &[u8]) -> Option<usize> {
    let mut pos = 0usize;
    while pos < headers.len() {
        let mut end = pos;
        while end < headers.len() && headers[end] != b'\n' {
            end += 1;
        }
        let mut line = &headers[pos..end];
        if line.ends_with(b"\r") {
            line = &line[..line.len() - 1];
        }
        if let Some(colon) = line.iter().position(|&b| b == b':') {
            let name = &line[..colon];
            if bytes_eq_ignore_ascii_case(name, b"content-length") {
                let mut val = &line[colon + 1..];
                while !val.is_empty() && (val[0] == b' ' || val[0] == b'\t') {
                    val = &val[1..];
                }
                while !val.is_empty() && (val[val.len() - 1] == b' ' || val[val.len() - 1] == b'\t')
                {
                    val = &val[..val.len() - 1];
                }
                if val.is_empty() {
                    return None;
                }
                let mut out = 0usize;
                for &b in val {
                    if !b.is_ascii_digit() {
                        return None;
                    }
                    out = out.checked_mul(10)?.checked_add((b - b'0') as usize)?;
                }
                return Some(out);
            }
        }
        pos = end + 1;
    }
    Some(0)
}

fn push_req_log(
    st: &mut State,
    logs: &mut [ReqLogEntry; LOG_ROWS],
    status: u16,
    method: &[u8],
    path: &[u8],
) {
    let mut entry = ReqLogEntry::empty();
    entry.status = status;
    {
        let mut w = BufWriter::new(&mut entry.text);
        w.push_u32(status as u32);
        w.push_bytes(b" ");
        w.push_bytes(method);
        w.push_bytes(b" ");
        w.push_bytes(path);
        entry.len = w.len;
    }
    logs[st.log_head] = entry;
    st.log_head = (st.log_head + 1) % LOG_ROWS;
    if st.log_count < LOG_ROWS {
        st.log_count += 1;
    }
}

fn build_http_response(
    out: &mut [u8; RESP_CAP],
    status: u16,
    reason: &[u8],
    content_type: &[u8],
    body: &[u8],
) -> usize {
    let mut w = BufWriter::new(out);
    w.push_bytes(b"HTTP/1.1 ");
    w.push_u32(status as u32);
    w.push_bytes(b" ");
    w.push_bytes(reason);
    w.push_bytes(b"\r\nContent-Type: ");
    w.push_bytes(content_type);
    w.push_bytes(b"\r\nContent-Length: ");
    w.push_u32(body.len() as u32);
    w.push_bytes(b"\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n");
    w.push_bytes(body);
    w.len
}

fn handle_request(st: &mut State, req: &[u8]) -> usize {
    let entries = unsafe { &mut *ENTRIES.0.get() };
    let body_buf = unsafe { &mut *BODY_BUF.0.get() };
    let resp_buf = unsafe { &mut *RESP_BUF.0.get() };
    let logs = unsafe { &mut *REQ_LOGS.0.get() };

    let header_end = match find_header_end(req) {
        Some(end) => end,
        None => {
            let b = b"{\"error\":\"bad_request\"}";
            return build_http_response(resp_buf, 400, b"Bad Request", b"application/json", b);
        }
    };
    let headers = &req[..header_end];
    let body = &req[header_end..];

    let line_end = headers
        .iter()
        .position(|&b| b == b'\r' || b == b'\n')
        .unwrap_or(headers.len());
    let req_line = &headers[..line_end];

    let first_sp = match req_line.iter().position(|&b| b == b' ') {
        Some(i) => i,
        None => {
            let b = b"{\"error\":\"bad_request\"}";
            return build_http_response(resp_buf, 400, b"Bad Request", b"application/json", b);
        }
    };
    let method = &req_line[..first_sp];
    let rest = &req_line[first_sp + 1..];
    let second_sp = rest.iter().position(|&b| b == b' ').unwrap_or(rest.len());
    let path = &rest[..second_sp];

    st.total_requests = st.total_requests.saturating_add(1);
    st.dirty = true;

    let (status, reason, ctype, body_len): (u16, &[u8], &[u8], usize) = if bytes_eq(method, b"GET")
        && (bytes_eq(path, b"/") || bytes_eq(path, b"/health"))
    {
        st.total_gets = st.total_gets.saturating_add(1);
        let mut w = BufWriter::new(body_buf);
        w.push_bytes(
            b"{\"service\":\"wasos-devserver\",\"status\":\"ok\",\"ephemeral\":true,\"entries\":",
        );
        w.push_u32(kv_count(entries) as u32);
        w.push_bytes(b",\"requests\":");
        w.push_u32(st.total_requests);
        w.push_bytes(b"}");
        (200, b"OK", b"application/json", w.len)
    } else if bytes_eq(method, b"GET") && bytes_eq(path, b"/kv") {
        st.total_gets = st.total_gets.saturating_add(1);
        let mut w = BufWriter::new(body_buf);
        w.push_bytes(b"{\"entries\":[");
        let mut first = true;
        let mut i = 0usize;
        while i < MAX_ENTRIES {
            if entries[i].used {
                if !first {
                    w.push_bytes(b",");
                }
                first = false;
                w.push_bytes(b"\"");
                w.push_bytes(&entries[i].key[..entries[i].key_len]);
                w.push_bytes(b"\"");
            }
            i += 1;
        }
        w.push_bytes(b"],\"count\":");
        w.push_u32(kv_count(entries) as u32);
        w.push_bytes(b"}");
        (200, b"OK", b"application/json", w.len)
    } else if path.starts_with(b"/kv/") {
        let key = &path[4..];
        if !is_valid_key(key) {
            let mut w = BufWriter::new(body_buf);
            w.push_bytes(b"{\"error\":\"invalid_key\"}");
            (400, b"Bad Request", b"application/json", w.len)
        } else if bytes_eq(method, b"GET") {
            st.total_gets = st.total_gets.saturating_add(1);
            let mut found = None;
            let mut i = 0usize;
            while i < MAX_ENTRIES {
                if entries[i].used && bytes_eq(&entries[i].key[..entries[i].key_len], key) {
                    found = Some(i);
                    break;
                }
                i += 1;
            }
            if let Some(idx) = found {
                let mut w = BufWriter::new(body_buf);
                w.push_bytes(&entries[idx].val[..entries[idx].val_len]);
                (200, b"OK", b"text/plain; charset=utf-8", w.len)
            } else {
                let mut w = BufWriter::new(body_buf);
                w.push_bytes(b"{\"error\":\"not_found\"}");
                (404, b"Not Found", b"application/json", w.len)
            }
        } else if bytes_eq(method, b"PUT") || bytes_eq(method, b"POST") {
            st.total_puts = st.total_puts.saturating_add(1);
            let mut slot = None;
            let mut free_slot = None;
            let mut i = 0usize;
            while i < MAX_ENTRIES {
                if entries[i].used {
                    if bytes_eq(&entries[i].key[..entries[i].key_len], key) {
                        slot = Some(i);
                        break;
                    }
                } else if free_slot.is_none() {
                    free_slot = Some(i);
                }
                i += 1;
            }
            let target = slot.or(free_slot);
            if let Some(idx) = target {
                let vlen = body.len().min(MAX_VAL_LEN);
                entries[idx].used = true;
                entries[idx].key_len = key.len();
                entries[idx].key[..key.len()].copy_from_slice(key);
                entries[idx].val_len = vlen;
                if vlen > 0 {
                    entries[idx].val[..vlen].copy_from_slice(&body[..vlen]);
                }
                let mut w = BufWriter::new(body_buf);
                w.push_bytes(b"{\"ok\":true,\"key\":\"");
                w.push_bytes(key);
                w.push_bytes(b"\",\"len\":");
                w.push_u32(vlen as u32);
                w.push_bytes(b"}");
                (200, b"OK", b"application/json", w.len)
            } else {
                let mut w = BufWriter::new(body_buf);
                w.push_bytes(b"{\"error\":\"storage_full\"}");
                (507, b"Insufficient Storage", b"application/json", w.len)
            }
        } else if bytes_eq(method, b"DELETE") {
            st.total_deletes = st.total_deletes.saturating_add(1);
            let mut deleted = false;
            let mut i = 0usize;
            while i < MAX_ENTRIES {
                if entries[i].used && bytes_eq(&entries[i].key[..entries[i].key_len], key) {
                    entries[i] = KvEntry::empty();
                    deleted = true;
                    break;
                }
                i += 1;
            }
            let mut w = BufWriter::new(body_buf);
            if deleted {
                w.push_bytes(b"{\"deleted\":true}");
                (200, b"OK", b"application/json", w.len)
            } else {
                w.push_bytes(b"{\"error\":\"not_found\"}");
                (404, b"Not Found", b"application/json", w.len)
            }
        } else {
            let mut w = BufWriter::new(body_buf);
            w.push_bytes(b"{\"error\":\"method_not_allowed\"}");
            (405, b"Method Not Allowed", b"application/json", w.len)
        }
    } else {
        let mut w = BufWriter::new(body_buf);
        w.push_bytes(b"{\"error\":\"not_found\"}");
        (404, b"Not Found", b"application/json", w.len)
    };

    push_req_log(st, logs, status, method, path);
    build_http_response(resp_buf, status, reason, ctype, &body_buf[..body_len])
}

fn close_active_conn(st: &mut State) {
    if st.conn_id > 0 {
        unsafe {
            let _ = local_close_conn(st.conn_id);
        }
        st.conn_id = 0;
    }
    st.req_len = 0;
    st.idle_frames = 0;
}

fn reset_listener(st: &mut State, new_status: ListenStatus, err: i64) {
    close_active_conn(st);
    if st.listener_id > 0 {
        unsafe {
            let _ = local_close_listener(st.listener_id);
        }
        st.listener_id = 0;
    }
    if st.status != new_status || st.last_listen_err != err {
        st.status = new_status;
        st.last_listen_err = err;
        st.dirty = true;
    }
    st.retry_cooldown = RETRY_INTERVAL_FRAMES;
}

fn step_server(st: &mut State) {
    if st.listener_id <= 0 {
        if st.retry_cooldown > 0 {
            st.retry_cooldown -= 1;
            return;
        }
        let rc = unsafe {
            local_listen(
                BIND_HOST.as_ptr() as i32,
                BIND_HOST.len() as i32,
                DEFAULT_PORT,
            )
        };
        if rc > 0 {
            st.listener_id = rc;
            st.status = ListenStatus::Listening;
            st.last_listen_err = 0;
            st.retry_cooldown = 0;
            st.dirty = true;
            log_str(b"devserver:listening 127.0.0.1:7788");
        } else if rc == ERR_CONSENT_REQUIRED {
            reset_listener(st, ListenStatus::WaitingConsent, rc);
        } else {
            reset_listener(st, ListenStatus::Blocked, rc);
        }
        return;
    }

    if st.conn_id <= 0 {
        let cid = unsafe { local_accept(st.listener_id) };
        if cid > 0 {
            st.conn_id = cid;
            st.req_len = 0;
            st.idle_frames = 0;
        } else if cid == ERR_CLOSED || cid == ERR_STALE_GEN || cid == ERR_FORBIDDEN || cid == -1 {
            reset_listener(st, ListenStatus::WaitingConsent, cid);
        }
        return;
    }

    let req_buf = unsafe { &mut *REQ_BUF.0.get() };
    let cap = req_buf.len().saturating_sub(st.req_len);
    if cap == 0 {
        let resp_buf = unsafe { &mut *RESP_BUF.0.get() };
        let b = b"{\"error\":\"request_too_large\"}";
        let n = build_http_response(resp_buf, 413, b"Payload Too Large", b"application/json", b);
        unsafe {
            let _ = local_send(st.conn_id, resp_buf.as_ptr() as i32, n as i32);
        }
        close_active_conn(st);
        return;
    }

    let n = unsafe {
        local_recv(
            st.conn_id,
            req_buf.as_mut_ptr().add(st.req_len) as i32,
            cap as i32,
        )
    };
    if n > 0 {
        st.req_len += n as usize;
        st.idle_frames = 0;
    } else if n == 0 {
        st.idle_frames = st.idle_frames.saturating_add(1);
        if st.idle_frames >= MAX_IDLE_FRAMES {
            close_active_conn(st);
            return;
        }
    } else if n == ERR_CLOSED as i32 || n == ERR_STALE_GEN as i32 || n == ERR_FORBIDDEN as i32 {
        reset_listener(st, ListenStatus::Blocked, n as i64);
        return;
    } else {
        close_active_conn(st);
        return;
    }

    let req_slice = &req_buf[..st.req_len];
    if let Some(hdr_end) = find_header_end(req_slice) {
        let content_len = match parse_content_length(&req_slice[..hdr_end]) {
            Some(cl) => cl,
            None => {
                let resp_buf = unsafe { &mut *RESP_BUF.0.get() };
                let b = b"{\"error\":\"invalid_content_length\"}";
                let rn = build_http_response(resp_buf, 400, b"Bad Request", b"application/json", b);
                unsafe {
                    let _ = local_send(st.conn_id, resp_buf.as_ptr() as i32, rn as i32);
                }
                close_active_conn(st);
                return;
            }
        };
        if st.req_len >= hdr_end.saturating_add(content_len) {
            let total = hdr_end.saturating_add(content_len).min(st.req_len);
            let resp_len = handle_request(st, &req_slice[..total]);
            let resp_buf = unsafe { &*RESP_BUF.0.get() };
            let sent = unsafe { local_send(st.conn_id, resp_buf.as_ptr() as i32, resp_len as i32) };
            if sent == ERR_CLOSED as i32
                || sent == ERR_STALE_GEN as i32
                || sent == ERR_FORBIDDEN as i32
            {
                reset_listener(st, ListenStatus::Blocked, sent as i64);
            } else {
                close_active_conn(st);
            }
        }
    }
}

fn fill_rect(fb: &mut [u32], fb_w: usize, fb_h: usize, x: i32, y: i32, w: i32, h: i32, col: u32) {
    let x0 = x.max(0) as usize;
    let y0 = y.max(0) as usize;
    let x1 = (x + w).max(0).min(fb_w as i32) as usize;
    let y1 = (y + h).max(0).min(fb_h as i32) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let start = y0 * fb_w + x0;
    let width = x1 - x0;
    fb[start..start + width].fill(col);
    let mut row = y0 + 1;
    while row < y1 {
        fb.copy_within(start..start + width, row * fb_w + x0);
        row += 1;
    }
}

fn glyph_for(ch: u8) -> [u8; 8] {
    match ch {
        b' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        b'!' => [0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x18, 0x00],
        b'"' => [0x66, 0x66, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00],
        b'(' => [0x0C, 0x18, 0x30, 0x30, 0x30, 0x18, 0x0C, 0x00],
        b')' => [0x30, 0x18, 0x0C, 0x0C, 0x0C, 0x18, 0x30, 0x00],
        b'+' => [0x00, 0x18, 0x18, 0x7E, 0x18, 0x18, 0x00, 0x00],
        b',' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x30],
        b'-' => [0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00],
        b'.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x00],
        b'/' => [0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x00, 0x00],
        b':' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00, 0x00],
        b'=' => [0x00, 0x00, 0x7E, 0x00, 0x7E, 0x00, 0x00, 0x00],
        b'[' => [0x3C, 0x30, 0x30, 0x30, 0x30, 0x30, 0x3C, 0x00],
        b']' => [0x3C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x3C, 0x00],
        b'_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x00],
        b'0' => [0x3C, 0x66, 0x6E, 0x76, 0x66, 0x66, 0x3C, 0x00],
        b'1' => [0x18, 0x38, 0x18, 0x18, 0x18, 0x18, 0x7E, 0x00],
        b'2' => [0x3C, 0x66, 0x06, 0x1C, 0x30, 0x60, 0x7E, 0x00],
        b'3' => [0x3C, 0x66, 0x06, 0x1C, 0x06, 0x66, 0x3C, 0x00],
        b'4' => [0x0C, 0x1C, 0x3C, 0x6C, 0x7E, 0x0C, 0x0C, 0x00],
        b'5' => [0x7E, 0x60, 0x7C, 0x06, 0x06, 0x66, 0x3C, 0x00],
        b'6' => [0x3C, 0x60, 0x60, 0x7C, 0x66, 0x66, 0x3C, 0x00],
        b'7' => [0x7E, 0x06, 0x0C, 0x18, 0x30, 0x30, 0x30, 0x00],
        b'8' => [0x3C, 0x66, 0x66, 0x3C, 0x66, 0x66, 0x3C, 0x00],
        b'9' => [0x3C, 0x66, 0x66, 0x3E, 0x06, 0x06, 0x3C, 0x00],
        b'A' => [0x18, 0x3C, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x00],
        b'B' => [0x7C, 0x66, 0x66, 0x7C, 0x66, 0x66, 0x7C, 0x00],
        b'C' => [0x3C, 0x66, 0x60, 0x60, 0x60, 0x66, 0x3C, 0x00],
        b'D' => [0x78, 0x6C, 0x66, 0x66, 0x66, 0x6C, 0x78, 0x00],
        b'E' => [0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x7E, 0x00],
        b'F' => [0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x60, 0x00],
        b'G' => [0x3C, 0x66, 0x60, 0x6E, 0x66, 0x66, 0x3E, 0x00],
        b'H' => [0x66, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x66, 0x00],
        b'I' => [0x3C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        b'J' => [0x1E, 0x0C, 0x0C, 0x0C, 0x6C, 0x6C, 0x38, 0x00],
        b'K' => [0x66, 0x6C, 0x78, 0x70, 0x78, 0x6C, 0x66, 0x00],
        b'L' => [0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x7E, 0x00],
        b'M' => [0x63, 0x77, 0x7F, 0x6B, 0x63, 0x63, 0x63, 0x00],
        b'N' => [0x66, 0x76, 0x7E, 0x7E, 0x6E, 0x66, 0x66, 0x00],
        b'O' => [0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00],
        b'P' => [0x7C, 0x66, 0x66, 0x7C, 0x60, 0x60, 0x60, 0x00],
        b'Q' => [0x3C, 0x66, 0x66, 0x66, 0x6A, 0x6C, 0x36, 0x00],
        b'R' => [0x7C, 0x66, 0x66, 0x7C, 0x6C, 0x66, 0x66, 0x00],
        b'S' => [0x3C, 0x66, 0x60, 0x3C, 0x06, 0x66, 0x3C, 0x00],
        b'T' => [0x7E, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00],
        b'U' => [0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00],
        b'V' => [0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x18, 0x00],
        b'W' => [0x63, 0x63, 0x63, 0x6B, 0x7F, 0x77, 0x63, 0x00],
        b'X' => [0x66, 0x66, 0x3C, 0x18, 0x3C, 0x66, 0x66, 0x00],
        b'Y' => [0x66, 0x66, 0x66, 0x3C, 0x18, 0x18, 0x18, 0x00],
        b'Z' => [0x7E, 0x06, 0x0C, 0x18, 0x30, 0x60, 0x7E, 0x00],
        b'a'..=b'z' => glyph_for(ch - 32),
        _ => [0x7E, 0x42, 0x42, 0x42, 0x42, 0x42, 0x7E, 0x00],
    }
}

fn draw_text(
    fb: &mut [u32],
    fb_w: usize,
    fb_h: usize,
    mut x: i32,
    y: i32,
    text: &[u8],
    scale: i32,
    col: u32,
    max_x: i32,
) {
    let step = 8 * scale;
    for &b in text {
        if x + step > max_x {
            break;
        }
        let bits = glyph_for(b);
        let mut row = 0i32;
        while row < 8 {
            let mask = bits[row as usize];
            if mask != 0 {
                let py = y + row * scale;
                if py >= 0 && py < fb_h as i32 {
                    let mut bit = 0i32;
                    while bit < 8 {
                        if (mask & (0x80 >> bit)) != 0 {
                            let px = x + bit * scale;
                            if scale == 1 {
                                if px >= 0 && px < fb_w as i32 {
                                    fb[py as usize * fb_w + px as usize] = col;
                                }
                            } else {
                                fill_rect(fb, fb_w, fb_h, px, py, scale, scale, col);
                            }
                        }
                        bit += 1;
                    }
                }
            }
            row += 1;
        }
        x += step;
    }
}

fn draw_border(fb: &mut [u32], fb_w: usize, fb_h: usize, x: i32, y: i32, w: i32, h: i32, col: u32) {
    fill_rect(fb, fb_w, fb_h, x, y, w, 1, col);
    fill_rect(fb, fb_w, fb_h, x, y + h - 1, w, 1, col);
    fill_rect(fb, fb_w, fb_h, x, y, 1, h, col);
    fill_rect(fb, fb_w, fb_h, x + w - 1, y, 1, h, col);
}

fn render(st: &State) {
    let fb = unsafe { &mut *FB.0.get() };
    let entries = unsafe { &*ENTRIES.0.get() };
    let logs = unsafe { &*REQ_LOGS.0.get() };
    let w = st.w.min(MAX_W);
    let h = st.h.min(MAX_H);
    let wi = w as i32;
    let hi = h as i32;

    fill_rect(fb, w, h, 0, 0, wi, hi, COL_BG);

    // Cabecera con badge de estado inequívoco.
    fill_rect(fb, w, h, 0, 0, wi, 54, COL_HEADER);
    fill_rect(fb, w, h, 0, 53, wi, 1, COL_BORDER);
    draw_text(
        fb,
        w,
        h,
        16,
        12,
        b"WASOS DEV SERVER",
        2,
        COL_WHITE,
        wi - 200,
    );
    draw_text(
        fb,
        w,
        h,
        16,
        34,
        b"127.0.0.1:7788  KV EFIMERO EN RAM  0 DISCO",
        1,
        COL_MUTED,
        wi - 200,
    );

    let (badge_col, badge_text): (u32, &[u8]) = match st.status {
        ListenStatus::WaitingConsent => (COL_AMBER, b"ESPERANDO PERMISO"),
        ListenStatus::Listening => (COL_GREEN, b"ESCUCHANDO 7788"),
        ListenStatus::Blocked => (COL_RED, b"BLOQUEADO / AIR01"),
    };
    let bx = (wi - 176).max(16);
    fill_rect(fb, w, h, bx, 14, 160, 26, badge_col);
    draw_text(fb, w, h, bx + 10, 23, badge_text, 1, COL_WHITE, bx + 156);

    // Barra de métricas.
    let mut metrics = [0u8; 96];
    let mlen = {
        let mut mw = BufWriter::new(&mut metrics);
        mw.push_bytes(b"REQS: ");
        mw.push_u32(st.total_requests);
        mw.push_bytes(b"   CLAVES: ");
        mw.push_u32(kv_count(entries) as u32);
        mw.push_bytes(b"/");
        mw.push_u32(MAX_ENTRIES as u32);
        mw.push_bytes(b"   PUT:");
        mw.push_u32(st.total_puts);
        mw.push_bytes(b" GET:");
        mw.push_u32(st.total_gets);
        mw.push_bytes(b" DEL:");
        mw.push_u32(st.total_deletes);
        mw.len
    };
    fill_rect(fb, w, h, 16, 66, wi - 32, 28, COL_PANEL);
    draw_border(fb, w, h, 16, 66, wi - 32, 28, COL_BORDER);
    draw_text(fb, w, h, 26, 76, &metrics[..mlen], 1, COL_ACCENT, wi - 26);

    // Dos paneles: almacén KV en RAM e inspector de últimas peticiones HTTP.
    let top = 108;
    let panel_h = (hi - top - 16).max(80);
    let half_w = ((wi - 44) / 2).max(120);
    let right_x = 16 + half_w + 12;

    fill_rect(fb, w, h, 16, top, half_w, panel_h, COL_PANEL);
    draw_border(fb, w, h, 16, top, half_w, panel_h, COL_BORDER);
    draw_text(
        fb,
        w,
        h,
        26,
        top + 10,
        b"ALMACEN KV EN RAM",
        1,
        COL_WHITE,
        16 + half_w - 8,
    );
    fill_rect(fb, w, h, 24, top + 24, half_w - 16, 1, COL_BORDER);

    let mut y = top + 34;
    let mut shown = 0usize;
    let mut i = 0usize;
    while i < MAX_ENTRIES && y + 14 < top + panel_h {
        if entries[i].used {
            let mut row_buf = [0u8; 64];
            let rlen = {
                let mut rw = BufWriter::new(&mut row_buf);
                rw.push_bytes(&entries[i].key[..entries[i].key_len]);
                rw.push_bytes(b" = ");
                rw.push_bytes(&entries[i].val[..entries[i].val_len]);
                rw.len
            };
            draw_text(
                fb,
                w,
                h,
                26,
                y,
                &row_buf[..rlen],
                1,
                COL_WHITE,
                16 + half_w - 10,
            );
            y += 16;
            shown += 1;
        }
        i += 1;
    }
    if shown == 0 {
        draw_text(fb, w, h, 26, y, b"(vacio)", 1, COL_MUTED, 16 + half_w - 10);
    }

    fill_rect(fb, w, h, right_x, top, half_w, panel_h, COL_PANEL);
    draw_border(fb, w, h, right_x, top, half_w, panel_h, COL_BORDER);
    draw_text(
        fb,
        w,
        h,
        right_x + 10,
        top + 10,
        b"ULTIMAS PETICIONES HTTP",
        1,
        COL_WHITE,
        right_x + half_w - 8,
    );
    fill_rect(fb, w, h, right_x + 8, top + 24, half_w - 16, 1, COL_BORDER);

    let mut ly = top + 34;
    if st.log_count == 0 {
        draw_text(
            fb,
            w,
            h,
            right_x + 10,
            ly,
            b"(sin trafico)",
            1,
            COL_MUTED,
            right_x + half_w - 10,
        );
    } else {
        let mut idx = 0usize;
        while idx < st.log_count && ly + 14 < top + panel_h {
            let slot = (st.log_head + LOG_ROWS - 1 - idx) % LOG_ROWS;
            let entry = &logs[slot];
            let col = if entry.status >= 400 {
                COL_RED
            } else if entry.status >= 200 {
                COL_GREEN
            } else {
                COL_MUTED
            };
            draw_text(
                fb,
                w,
                h,
                right_x + 10,
                ly,
                &entry.text[..entry.len],
                1,
                col,
                right_x + half_w - 10,
            );
            ly += 16;
            idx += 1;
        }
    }

    unsafe {
        let _ = surface_present(fb.as_ptr() as i32, w as i32, h as i32);
    }
}

fn poll_input(st: &mut State) {
    let ev = unsafe { &mut *EV_BUF.0.get() };
    loop {
        let n = unsafe { input_poll(ev.as_mut_ptr() as i32) };
        if n <= 0 {
            break;
        }
        let kind = i32::from_le_bytes([ev[0], ev[1], ev[2], ev[3]]);
        if kind == EV_RESIZE {
            let nw =
                i32::from_le_bytes([ev[4], ev[5], ev[6], ev[7]]).clamp(320, MAX_W as i32) as usize;
            let nh = i32::from_le_bytes([ev[8], ev[9], ev[10], ev[11]]).clamp(240, MAX_H as i32)
                as usize;
            if nw != st.w || nh != st.h {
                st.w = nw;
                st.h = nh;
                st.dirty = true;
            }
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(w: i32, h: i32) {
    let st = unsafe { &mut *STATE.0.get() };
    st.w = w.clamp(320, MAX_W as i32) as usize;
    st.h = h.clamp(240, MAX_H as i32) as usize;
    st.dirty = true;
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_dt_ms: i32) {
    let st = unsafe { &mut *STATE.0.get() };
    poll_input(st);
    step_server(st);
    if st.dirty {
        render(st);
        st.dirty = false;
    }
}
