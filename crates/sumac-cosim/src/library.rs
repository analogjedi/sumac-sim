/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Engines in shared libraries, through the C interface that
//! `include/sumac_cosim.h` describes.

use crate::engine::{Change, CosimEngine, Dir, EngineError, EngineInfo, Kind, Logic, Outcome, Port, Probes, Value};
use crate::error::Error;
use crate::time::Tick;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::{Mutex, PoisonError};

/// The types and constants of `include/sumac_cosim.h`, which explains them.
/// Engines written in Rust and built as shared libraries need these; the loader
/// uses them too.
pub mod ffi {
    use std::ffi::{c_char, c_int, c_void};

    pub const ABI_VERSION: u32 = 1;

    pub const OK: c_int = 0;
    pub const FINISHED: c_int = 1;
    pub const EUNSUPPORTED: c_int = -1;
    pub const EMODEL: c_int = -2;
    pub const EUSAGE: c_int = -3;

    pub const IN: u32 = 0;
    pub const OUT: u32 = 1;
    pub const INOUT: u32 = 2;
    pub const LOGIC: u32 = 0;
    pub const REAL: u32 = 1;

    pub const CAP_LOOKAHEAD: u32 = 1;
    pub const CAP_RESETTABLE: u32 = 2;
    pub const CAP_FOUR_STATE: u32 = 4;
    pub const CAP_PROBES: u32 = 8;

    pub const INFO: c_int = 0;
    pub const WARNING: c_int = 1;
    pub const ERROR: c_int = 2;

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    pub struct Port {
        pub name: *const c_char,
        pub dir: u32,
        pub kind: u32,
        pub width: u32,
        pub phase: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    pub struct Change {
        pub id: u32,
        pub logic: u32,
        pub real: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    pub struct Result {
        pub tick: u64,
        pub next_event: u64,
        pub n_changes: u32,
        pub changes: *const Change,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    pub struct Host {
        pub struct_size: u32,
        pub ctx: *mut c_void,
        pub log: extern "C" fn(*mut c_void, c_int, *const c_char),
        pub probe_open: extern "C" fn(*mut c_void, *const c_char) -> c_int,
        pub probe_read: extern "C" fn(*mut c_void, c_int, *mut f64) -> c_int,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    pub struct Config {
        pub struct_size: u32,
        pub argc: u32,
        pub argv: *const *const c_char,
        pub seed: u64,
    }

    pub type Create = unsafe extern "C" fn(*const Host, *const Config) -> *mut c_void;
    pub type Destroy = unsafe extern "C" fn(*mut c_void);
    pub type Ports = unsafe extern "C" fn(*mut c_void, *mut *const Port, *mut u32) -> c_int;
    pub type Precision = unsafe extern "C" fn(*mut c_void) -> u64;
    pub type Start = unsafe extern "C" fn(*mut c_void, *const Change, u32, *mut Result) -> c_int;
    pub type Advance = unsafe extern "C" fn(*mut c_void, u64, *mut Result) -> c_int;
    pub type Exchange = unsafe extern "C" fn(*mut c_void, u64, *const Change, u32, *mut Result) -> c_int;
    pub type LastError = unsafe extern "C" fn(*mut c_void) -> *const c_char;
    pub type Finish = unsafe extern "C" fn(*mut c_void) -> c_int;
    pub type Watch = unsafe extern "C" fn(*mut c_void, *const u32, u32);
    pub type Save = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut usize) -> c_int;
    pub type Restore = unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> c_int;

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    pub struct EngineVtbl {
        pub abi_version: u32,
        pub struct_size: u32,
        pub caps: u32,
        pub reserved: u32,
        pub create: Option<Create>,
        pub destroy: Option<Destroy>,
        pub ports: Option<Ports>,
        pub precision: Option<Precision>,
        pub start: Option<Start>,
        pub advance: Option<Advance>,
        pub exchange: Option<Exchange>,
        pub last_error: Option<LastError>,
        pub finish: Option<Finish>,
        pub watch: Option<Watch>,
        pub save: Option<Save>,
        pub restore: Option<Restore>,
    }

    /// The function a library exports, under the name `sumac_cosim_entry`.
    pub type Entry = unsafe extern "C" fn(u32) -> *const EngineVtbl;
}

/// How serious a message of an engine is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// Receives the messages of an engine.
pub type LogSink = Rc<dyn Fn(Severity, &str)>;

/// What an engine in a library is given when it is created.
#[derive(Clone, Default)]
pub struct LibraryOptions {
    /// Options for the model, such as plusargs.
    pub args: Vec<String>,
    /// For random numbers of the model.
    pub seed: u64,
    /// Without this, messages of the engine go to standard error.
    pub log: Option<LogSink>,
}

/// An engine in a shared library.
///
/// The library stays loaded until the program ends, because nobody can tell
/// whether it still has threads or exit handlers.
pub struct Library {
    path: String,
    options: LibraryOptions,
    table: Table,
    /// What the engine can call. It keeps the addresses of both, so they have a
    /// place of their own that stays when this is moved.
    context: Rc<Context>,
    host: Rc<ffi::Host>,
    engine: *mut c_void,
    info: EngineInfo,
    /// Kind of each signal.
    kinds: Vec<Kind>,
    /// Outputs that are connected, once this is known.
    watched: Option<Vec<u32>>,
}

/// The functions of a library, checked for completeness.
#[derive(Clone, Copy)]
struct Table {
    caps: u32,
    create: ffi::Create,
    destroy: ffi::Destroy,
    ports: ffi::Ports,
    precision: ffi::Precision,
    start: ffi::Start,
    advance: ffi::Advance,
    exchange: ffi::Exchange,
    last_error: ffi::LastError,
    finish: Option<ffi::Finish>,
    watch: Option<ffi::Watch>,
    save: Option<ffi::Save>,
    restore: Option<ffi::Restore>,
}

/// The other end of `fc_host`.
struct Context {
    path: String,
    log: Option<LogSink>,
    /// The last error message, to explain a failure for which there is no engine
    /// to ask.
    trouble: RefCell<String>,
    probes: Option<Rc<Probes>>,
}

extern "C" fn log(ctx: *mut c_void, severity: c_int, message: *const c_char) {
    // Safety: `ctx` is the context of the engine that calls, which outlives it.
    let context = unsafe { &*(ctx as *const Context) };
    // Safety: the interface demands text that ends in a zero.
    let text = unsafe { text(message) }.unwrap_or_default();
    let severity = match severity {
        ffi::INFO => Severity::Info,
        ffi::WARNING => Severity::Warning,
        // Something unknown is better taken too seriously than not enough.
        _ => Severity::Error,
    };
    if severity == Severity::Error {
        context.trouble.replace(text.clone());
    }
    match &context.log {
        Some(log) => log(severity, &text),
        None => eprintln!("{}: {}", context.path, text.trim_end()),
    }
}

extern "C" fn probe_open(ctx: *mut c_void, node: *const c_char) -> c_int {
    // Safety: as in `log`.
    let (context, node) = unsafe { (&*(ctx as *const Context), text(node)) };
    match (&context.probes, node) {
        (Some(probes), Some(node)) => probes.open(&node) as c_int,
        _ => ffi::EUSAGE,
    }
}

extern "C" fn probe_read(ctx: *mut c_void, probe: c_int, value: *mut f64) -> c_int {
    // Safety: as in `log`.
    let context = unsafe { &*(ctx as *const Context) };
    let known = context.probes.as_ref().zip(usize::try_from(probe).ok());
    match known.and_then(|(probes, k)| probes.read(k)) {
        Some(v) if !value.is_null() => {
            // Safety: the engine gave this address for the result.
            unsafe { *value = v };
            ffi::OK
        }
        _ => ffi::EUSAGE,
    }
}

/// # Safety
/// `s` is null or the address of text that ends in a zero.
unsafe fn text(s: *const c_char) -> Option<String> {
    (!s.is_null()).then(|| CStr::from_ptr(s).to_string_lossy().into_owned())
}

mod dl {
    use std::ffi::{c_char, c_int, c_void};
    // Older versions of the C library on Linux keep these in a library of their own.
    #[cfg_attr(target_os = "linux", link(name = "dl"))]
    extern "C" {
        pub fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
        pub fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
        pub fn dlerror() -> *const c_char;
    }
    /// Resolve everything now, so that a missing function shows at once.
    pub const NOW: c_int = 2;
    /// Keep the names of one engine out of the sight of others.
    #[cfg(target_vendor = "apple")]
    pub const LOCAL: c_int = 4;
    #[cfg(not(target_vendor = "apple"))]
    pub const LOCAL: c_int = 0;
}

impl Library {
    /// Load a library and create an engine. The path is taken as it is: no other
    /// directories are searched.
    pub fn open(path: impl AsRef<Path>, options: LibraryOptions) -> Result<Library, Error> {
        let path = path.as_ref();
        let refuse = |why: String| Error::Setup(format!("{}: {why}", path.display()));
        // A bare name would send `dlopen` searching elsewhere.
        let place = path.canonicalize().map_err(|e| refuse(e.to_string()))?;
        let place = CString::new(place.as_os_str().as_bytes()).expect("paths of existing files contain no zero");
        // Safety: this runs code of the library, which the user asked for.
        let table = unsafe { Table::load(&place) }.map_err(refuse)?;

        let probes = (table.caps & ffi::CAP_PROBES != 0).then(Rc::default);
        let name = path.display().to_string();
        let context = Context { path: name.clone(), log: options.log.clone(), trouble: RefCell::default(), probes };
        let context = Rc::new(context);
        let host = Rc::new(ffi::Host {
            struct_size: size_of::<ffi::Host>() as u32,
            ctx: Rc::as_ptr(&context) as *mut c_void,
            log,
            probe_open,
            probe_read,
        });
        let has = |cap: u32| table.caps & cap != 0;
        let info = EngineInfo {
            ports: Vec::new(),
            precision: 1,
            lookahead: has(ffi::CAP_LOOKAHEAD),
            resettable: has(ffi::CAP_RESETTABLE),
            four_state: has(ffi::CAP_FOUR_STATE),
        };
        let mut l = Library {
            path: name,
            options,
            table,
            context,
            host,
            engine: null_mut(),
            info,
            kinds: Vec::new(),
            watched: None,
        };
        l.create().map_err(|e| Error::Setup(format!("{}: {e}", l.path)))?;
        (l.info.ports, l.info.precision) = l.describe().map_err(|e| Error::Setup(format!("{}: {e}", l.path)))?;
        l.kinds = l.info.ports.iter().flat_map(|p| std::iter::repeat_n(p.kind, p.width as usize)).collect();
        Ok(l)
    }

    fn create(&mut self) -> Result<(), EngineError> {
        let args = self.options.args.iter().map(|a| CString::new(a.as_str()));
        let args: Vec<CString> =
            args.collect::<Result<_, _>>().map_err(|_| EngineError::Failed("an argument contains a zero byte".into()))?;
        let argv: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
        let config = ffi::Config {
            struct_size: size_of::<ffi::Config>() as u32,
            argc: argv.len() as u32,
            argv: argv.as_ptr(),
            seed: self.options.seed,
        };
        self.context.trouble.borrow_mut().clear();
        // Safety: host and context live as long as the engine, the rest is only
        // needed during the call.
        self.engine = unsafe { (self.table.create)(Rc::as_ptr(&self.host), &config) };
        if self.engine.is_null() {
            let why = self.context.trouble.borrow();
            let why = if why.is_empty() { "it does not say why" } else { why.as_str() };
            return Err(EngineError::Failed(format!("the engine could not be created: {why}")));
        }
        self.tell_watched();
        Ok(())
    }
    fn tell_watched(&self) {
        if let (Some(watch), Some(ids)) = (self.table.watch, &self.watched) {
            // Safety: the engine exists, and the array has this length.
            unsafe { watch(self.engine, ids.as_ptr(), ids.len() as u32) }
        }
    }

    fn destroy(&mut self) {
        let engine = std::mem::replace(&mut self.engine, null_mut());
        if !engine.is_null() {
            // Safety: it came from `create` and is not used again.
            unsafe { (self.table.destroy)(engine) }
        }
    }

    /// Ask the engine for its ports and its unit of time.
    fn describe(&self) -> Result<(Vec<Port>, Tick), EngineError> {
        let (mut list, mut count) = (null(), 0);
        // Safety: the engine exists, and both results have a place.
        self.check(unsafe { (self.table.ports)(self.engine, &mut list, &mut count) })?;
        let failed = |why: String| Err(EngineError::Failed(why));
        if list.is_null() && count > 0 {
            return failed(format!("it has {count} ports, but does not say which"));
        }
        // Safety: the interface promises an array of this length.
        let list = if count == 0 { &[] } else { unsafe { std::slice::from_raw_parts(list, count as usize) } };
        let mut ports = Vec::new();
        for (k, p) in list.iter().enumerate() {
            // Safety: names are text or null.
            let Some(name) = (unsafe { text(p.name) }) else {
                return failed(format!("port {k} has no name"));
            };
            let dir = match p.dir {
                ffi::IN => Dir::In,
                ffi::OUT => Dir::Out,
                ffi::INOUT => Dir::InOut,
                other => return failed(format!("port '{name}' has the unknown direction {other}")),
            };
            let kind = match p.kind {
                ffi::LOGIC => Kind::Logic,
                ffi::REAL if p.width == 1 => Kind::Real,
                ffi::REAL => return failed(format!("port '{name}' is real, but {} signals wide", p.width)),
                other => return failed(format!("port '{name}' is of the unknown kind {other}")),
            };
            ports.push(Port::new(name, dir, kind, p.width).phase(p.phase));
        }
        // Safety: the engine exists.
        Ok((ports, unsafe { (self.table.precision)(self.engine) }))
    }

    /// Turn a return value into an error, with the words of the engine if it has
    /// any. Returns whether the model has ended the simulation.
    fn check(&self, code: c_int) -> Result<bool, EngineError> {
        match code {
            ffi::OK => return Ok(false),
            ffi::FINISHED => return Ok(true),
            2.. => return Err(EngineError::Failed(format!("it returned {code}, which has no meaning"))),
            _ => {}
        }
        // Safety: the engine exists; the text is copied at once.
        let why = unsafe { text((self.table.last_error)(self.engine)) }.filter(|t| !t.is_empty());
        Err(EngineError::Failed(why.unwrap_or_else(|| {
            let meaning = match code {
                ffi::EUNSUPPORTED => "it cannot do what it was asked",
                ffi::EMODEL => "the model failed",
                ffi::EUSAGE => "it found the call senseless",
                _ => "it failed",
            };
            format!("{meaning} (error {code}, without explanation)")
        })))
    }

    /// Run one request and translate its result.
    fn run(
        &mut self,
        out: &mut Vec<Change>,
        request: impl FnOnce(&Table, *mut c_void, *mut ffi::Result) -> c_int,
    ) -> Result<Outcome, EngineError> {
        let mut r = ffi::Result { tick: 0, next_event: 0, n_changes: 0, changes: null() };
        let finished = self.check(request(&self.table, self.engine, &mut r))?;
        if r.changes.is_null() && r.n_changes > 0 {
            return Err(EngineError::Failed(format!("it reports {} changes, but not which", r.n_changes)));
        }
        // Safety: the interface promises an array of this length, valid until the
        // next call.
        let changes =
            if r.n_changes == 0 { &[] } else { unsafe { std::slice::from_raw_parts(r.changes, r.n_changes as usize) } };
        for c in changes {
            let value = if self.kinds.get(c.id as usize) == Some(&Kind::Real) {
                Value::Real(c.real)
            } else {
                let v = Logic::from_code(c.logic);
                Value::Logic(v.ok_or_else(|| {
                    EngineError::Failed(format!("it set signal {} to {}, which is no logic value", c.id, c.logic))
                })?)
            };
            out.push(Change { id: c.id, value });
        }
        Ok(Outcome { tick: r.tick, next_event: r.next_event, finished })
    }
}

fn translate(changes: &[Change]) -> Vec<ffi::Change> {
    let one = |c: &Change| match c.value {
        Value::Logic(v) => ffi::Change { id: c.id, logic: v as u32, real: 0.0 },
        Value::Real(v) => ffi::Change { id: c.id, logic: 0, real: v },
    };
    changes.iter().map(one).collect()
}

// Safety of the calls below: the engine exists from `create` on, every array is
// passed with its length, and results are taken before the next call.
impl CosimEngine for Library {
    fn info(&self) -> &EngineInfo {
        &self.info
    }
    fn start(&mut self, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        let inputs = translate(inputs);
        self.run(out, |t, e, r| unsafe { (t.start)(e, inputs.as_ptr(), inputs.len() as u32, r) })
    }
    fn advance(&mut self, limit: Tick, out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        self.run(out, |t, e, r| unsafe { (t.advance)(e, limit, r) })
    }
    fn exchange(&mut self, tick: Tick, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        let inputs = translate(inputs);
        self.run(out, |t, e, r| unsafe { (t.exchange)(e, tick, inputs.as_ptr(), inputs.len() as u32, r) })
    }
    fn watch(&mut self, outputs: &[u32]) {
        self.watched = Some(outputs.to_vec());
        self.tell_watched();
    }
    fn reset(&mut self) -> Result<(), EngineError> {
        if !self.info.resettable {
            return Err(EngineError::Unsupported("starting again"));
        }
        self.destroy();
        self.create()?;
        let (ports, precision) = self.describe()?;
        if (&ports, precision) != (&self.info.ports, self.info.precision) {
            return Err(EngineError::Failed("created again, it has other ports or another unit of time".into()));
        }
        Ok(())
    }
    fn save(&mut self, to: &mut dyn Write) -> Result<(), EngineError> {
        let save = self.table.save.ok_or(EngineError::Unsupported("saving the state"))?;
        let mut size = 0;
        self.check(unsafe { save(self.engine, null_mut(), &mut size) })?;
        let mut buffer = vec![0u8; size];
        self.check(unsafe { save(self.engine, buffer.as_mut_ptr().cast(), &mut size) })?;
        let used = buffer.get(..size).ok_or_else(|| {
            EngineError::Failed(format!("it saved {size} bytes after asking for room for {}", buffer.len()))
        })?;
        to.write_all(used).map_err(|e| EngineError::Failed(e.to_string()))
    }
    fn restore(&mut self, from: &mut dyn Read) -> Result<(), EngineError> {
        let restore = self.table.restore.ok_or(EngineError::Unsupported("restoring a saved state"))?;
        let mut buffer = Vec::new();
        from.read_to_end(&mut buffer).map_err(|e| EngineError::Failed(e.to_string()))?;
        self.check(unsafe { restore(self.engine, buffer.as_ptr().cast(), buffer.len()) }).map(|_| ())
    }
    fn finish(&mut self) -> Result<(), EngineError> {
        let Some(finish) = self.table.finish else { return Ok(()) };
        self.check(unsafe { finish(self.engine) }).map(|_| ())
    }
    fn probes(&self) -> Option<Rc<Probes>> {
        self.context.probes.clone()
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        self.destroy();
    }
}

/// Asks a library for its table, one library after another: that of a Python model starts the
/// interpreter now, and Python ends the process if two threads do so at once. It has no lock for
/// that, and the libraries share none. A model that opens another one while it is asked must not
/// wait for itself.
///
/// # Safety
/// This runs code of the library.
unsafe fn ask(entry: ffi::Entry) -> *const ffi::EngineVtbl {
    static TURN: Mutex<()> = Mutex::new(());
    thread_local!(static ASKING: Cell<bool> = const { Cell::new(false) });
    let nested = ASKING.replace(true);
    let _turn = (!nested).then(|| TURN.lock().unwrap_or_else(PoisonError::into_inner));
    let table = entry(ffi::ABI_VERSION);
    ASKING.set(nested);
    table
}

impl Table {
    /// # Safety
    /// Loading a library runs its code.
    unsafe fn load(path: &CStr) -> Result<Table, String> {
        let why = || text(dl::dlerror()).unwrap_or_else(|| "it cannot be loaded".into());
        let library = dl::dlopen(path.as_ptr(), dl::NOW | dl::LOCAL);
        if library.is_null() {
            return Err(why());
        }
        let entry = dl::dlsym(library, c"sumac_cosim_entry".as_ptr());
        if entry.is_null() {
            return Err(format!("this is not a co-simulation library: {}", why()));
        }
        let entry: ffi::Entry = std::mem::transmute(entry);
        let table = ask(entry);
        if table.is_null() {
            return Err(format!("it does not support version {} of the interface", ffi::ABI_VERSION));
        }
        // Versions first: they decide what the rest means.
        let (version, size) = ((*table).abi_version, (*table).struct_size as usize);
        if version != ffi::ABI_VERSION {
            return Err(format!("it uses version {version} of the interface, not {}", ffi::ABI_VERSION));
        }
        if size < std::mem::offset_of!(ffi::EngineVtbl, finish) || size > 1 << 16 {
            return Err(format!("its table of functions is {size} bytes long, which cannot be"));
        }
        // An older library may have a shorter table: what it lacks stays empty.
        let mut t = std::mem::MaybeUninit::<ffi::EngineVtbl>::zeroed();
        let known = size.min(size_of::<ffi::EngineVtbl>());
        std::ptr::copy_nonoverlapping(table.cast::<u8>(), t.as_mut_ptr().cast(), known);
        let t = t.assume_init();
        let missing = |what: &str| format!("its table of functions lacks '{what}'");
        Ok(Table {
            caps: t.caps,
            create: t.create.ok_or_else(|| missing("create"))?,
            destroy: t.destroy.ok_or_else(|| missing("destroy"))?,
            ports: t.ports.ok_or_else(|| missing("ports"))?,
            precision: t.precision.ok_or_else(|| missing("precision"))?,
            start: t.start.ok_or_else(|| missing("start"))?,
            advance: t.advance.ok_or_else(|| missing("advance"))?,
            exchange: t.exchange.ok_or_else(|| missing("exchange"))?,
            last_error: t.last_error.ok_or_else(|| missing("last_error"))?,
            finish: t.finish,
            watch: t.watch,
            save: t.save,
            restore: t.restore,
        })
    }
}
