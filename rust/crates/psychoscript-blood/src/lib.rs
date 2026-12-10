//! A Rust embedder for the PsychoScript runtime the Blood side of this repository builds:
//! `blood/bin/libpsychoscript_blood.dylib`, through the C11 ABI in
//! `blood/psychoscript/src/abi.blood` (see `blood/ARCHITECTURE.md`, Wave 4).
//!
//! Nothing here depends on the `psychoscript` crate: every program this crate runs, every value it
//! hands a host function and every snapshot it saves crosses the `ps_*` C ABI, and nothing else.
//!
//! ```no_run
//! use psychoscript_blood::{HostFunction, HostValue, Runtime, reference_tools_namespace};
//!
//! let double = HostFunction::new(|args, _| {
//!     Ok(HostValue::from(args.first().and_then(HostValue::as_f64).unwrap_or(0.0) * 2.0))
//! });
//! let runtime = Runtime::new()
//!     .host_fn("double", double)
//!     .namespace("tools", reference_tools_namespace());
//! let outcome = runtime.execute("return double(21)");
//! assert_eq!(outcome.result.unwrap(), 42.0);
//! ```
//!
//! Host work is a `Future` for an async host function and a closure for a synchronous one. A
//! synchronous host function borrows a typed-array argument's bytes for the call (a [`TypedArray`]),
//! with no copy; an async or durable one gets the program's values as copies. A durable host function
//! suspends the run (`execute_resumable`) until the host answers it with [`Runtime::resume_call`],
//! and a suspended run can be saved with [`Runtime::to_bytes`] and picked up in another process of
//! the same build with [`Runtime::from_bytes`].

pub mod ffi;

/// The JSON crate an outcome's values are: `serde_json::Value`, with object keys in the order the
/// program wrote them.
pub use serde_json::{self, Map, Value as Json};

use std::cell::RefCell;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

/// The ABI version the linked `libpsychoscript_blood` implements.
pub fn abi_version() -> u32 {
    unsafe { ffi::ps_abi_version() }
}

// ---------------------------------------------------------------------------
// Outcomes and diagnostics
// ---------------------------------------------------------------------------

/// What a run may spend, as [`Runtime::limits`] takes it. `None` leaves a limit unset (the
/// runtime's default), as the reference's `Limits` does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    /// The longest the run may take, in milliseconds.
    pub timeout_ms: Option<u64>,
    /// The most bytes of logs and value JSON the outcome may carry.
    pub max_output_bytes: Option<usize>,
    /// The most bytes the run's reachable heap may hold.
    pub max_heap_bytes: Option<u64>,
    /// The deepest nesting a value may have where it crosses between the program and the host.
    pub max_value_depth: Option<usize>,
    /// The most bytes of source code a compile or an execute accepts (256 KiB by default).
    pub max_source_bytes: Option<usize>,
    /// The longest stretch of compute between awaits the host may run.
    pub slice_ms: Option<u64>,
    /// The most steps (loop back-edges, calls and jobs) the run may take.
    pub max_steps: Option<u64>,
}

/// How a host call translates program functions that cross it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranslateFunctions {
    /// A function crossing to the host fails the call (`InvalidDataValue`).
    #[default]
    Error,
    /// The property holding it is left out.
    Drop,
    /// It crosses as the text `"<function>"`.
    Mark,
    /// It crosses as its source text.
    Source,
}

impl TranslateFunctions {
    fn code(self) -> u32 {
        match self {
            TranslateFunctions::Error => 0,
            TranslateFunctions::Drop => 1,
            TranslateFunctions::Mark => 2,
            TranslateFunctions::Source => 3,
        }
    }
}

/// How a host call treats a promise in its arguments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranslatePromises {
    /// An un-awaited promise fails the call.
    #[default]
    Error,
    /// The arguments await their promises first.
    Await,
}

impl TranslatePromises {
    fn code(self) -> u32 {
        match self {
            TranslatePromises::Error => 0,
            TranslatePromises::Await => 1,
        }
    }
}

/// The translation rules of host calls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Translate {
    /// What a function in an argument or a return value becomes.
    pub functions: TranslateFunctions,
    /// Whether an argument's promise is awaited.
    pub promises: TranslatePromises,
}

/// A failure: the reference's `Diagnostic`, with the kind's name, the message (which for a thrown
/// error carries its stack) and where it happened when the runtime knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// The kind's name: `"ParseError"`, `"StepExceeded"`, a host failure's kind (`"NotFound"`), and
    /// so on.
    pub kind: String,
    /// The message, or an error's stack.
    pub message: String,
    /// The 1-based line and column where it happened, when the runtime located it.
    pub location: Option<(u32, u32)>,
}

impl Diagnostic {
    /// A diagnostic with a kind's name and a message, not located.
    pub fn new(kind: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
            location: None,
        }
    }

    /// The diagnostic an outcome envelope's error fields name.
    fn from_json(value: &Json) -> Self {
        let fields = value
            .get("error")
            .and_then(Json::as_object)
            .or_else(|| value.as_object());
        let fields = match fields {
            Some(fields) => fields,
            None => return Diagnostic::new("ExecutionFailure", value.to_string()),
        };
        let kind = fields
            .get("kind")
            .and_then(Json::as_str)
            .unwrap_or("ExecutionFailure")
            .to_owned();
        let message = fields
            .get("message")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_owned();
        let line = fields.get("line").and_then(Json::as_u64).unwrap_or(0);
        let col = fields.get("col").and_then(Json::as_u64).unwrap_or(0);
        let location = if line >= 1 && col >= 1 {
            Some((line as u32, col as u32))
        } else {
            None
        };
        Self {
            kind,
            message,
            location,
        }
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)?;
        if let Some((line, col)) = self.location {
            write!(f, " (line {line}, column {col})")?;
        }
        Ok(())
    }
}

impl std::error::Error for Diagnostic {}

/// A host call a suspended run waits for: its id, its path and the arguments it was called with.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingCall {
    /// The id to answer with [`Runtime::resume_call`].
    pub call_id: u64,
    /// The host function's name, or a namespace call's dotted path.
    pub path: String,
    /// The call's arguments as JSON.
    pub args: Json,
}

/// What a run produced: its value or failure, the logs and warnings it made, and whether it
/// suspended on a durable host call.
#[derive(Clone, Debug)]
pub struct Outcome {
    /// The program's value, or what ended it.
    pub result: Result<Json, Diagnostic>,
    /// What the program logged, in order.
    pub logs: Vec<String>,
    /// Warnings the run collected.
    pub warnings: Vec<Diagnostic>,
    /// Whether `max_output_bytes` cut logs or warnings.
    pub truncated: bool,
    /// The metadata the program set, or `null`.
    pub metadata: Json,
    /// Whether the run stopped on a durable host call (see [`Outcome::pending`]).
    pub suspended: bool,
    /// The host call the run waits for while suspended.
    pub pending: Option<PendingCall>,
}

impl Outcome {
    /// The program's value, when it succeeded.
    pub fn value(&self) -> Option<&Json> {
        self.result.as_ref().ok()
    }

    /// The failure that ended the run, when it failed.
    pub fn error(&self) -> Option<&Diagnostic> {
        self.result.as_ref().err()
    }

    /// An outcome with no logs, warnings or metadata that failed with `kind` and `message`.
    fn failure(kind: &str, message: impl Into<String>) -> Self {
        Self {
            result: Err(Diagnostic::new(kind, message)),
            logs: Vec::new(),
            warnings: Vec::new(),
            truncated: false,
            metadata: Json::Null,
            suspended: false,
            pending: None,
        }
    }
}

/// A resumable execution: [`Runtime::run`]'s handle on an outcome, with the suspended run still
/// inside the runtime ready to be resumed or saved.
#[derive(Clone, Debug)]
pub struct Run {
    outcome: Outcome,
}

impl Run {
    /// The outcome the run stopped at (a value, a failure, or a suspension).
    pub fn outcome(&self) -> &Outcome {
        &self.outcome
    }

    /// Takes the outcome.
    pub fn into_outcome(self) -> Outcome {
        self.outcome
    }

    /// Whether the run suspended on a durable host call.
    pub fn suspended(&self) -> bool {
        self.outcome.suspended
    }

    /// The call the run waits for, while suspended.
    pub fn pending(&self) -> Option<&PendingCall> {
        self.outcome.pending.as_ref()
    }
}

// ---------------------------------------------------------------------------
// Values crossing the ABI
// ---------------------------------------------------------------------------

/// A typed array the program lent to a synchronous host call: its element kind (an `ffi::ELEM_*`
/// value) and its bytes, read in place and valid only for the duration of the call. Elements are
/// little-endian.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypedArray<'a> {
    /// The element kind: `ffi::ELEM_F32` for a `Float32Array`, and so on.
    pub elem_kind: u32,
    /// The view's bytes, without a copy.
    pub bytes: &'a [u8],
}

impl<'a> TypedArray<'a> {
    /// A view of `bytes` as elements of `elem_kind`.
    pub fn new(elem_kind: u32, bytes: &'a [u8]) -> Self {
        Self { elem_kind, bytes }
    }

    /// The element kind's name (`"Float32Array"`, `"Uint8Array"`, `"ArrayBuffer"`, ...).
    pub fn kind_name(&self) -> &'static str {
        elem_name(self.elem_kind)
    }

    /// The number of bytes in the view.
    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    /// The number of elements in the view.
    pub fn len(&self) -> usize {
        let width = elem_width(self.elem_kind);
        self.bytes
            .len()
            .checked_div(width)
            .unwrap_or(self.bytes.len())
    }

    /// Whether the view holds no elements.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A value a host function takes or gives, as the ABI carries it: JSON data, or a typed array's bytes.
#[derive(Clone, Debug, PartialEq)]
pub enum HostValue {
    /// `null`.
    Null,
    /// A boolean.
    Bool(bool),
    /// A number.
    Number(f64),
    /// A string.
    String(String),
    /// An array.
    Array(Vec<HostValue>),
    /// An object, its fields in the program's order.
    Object(Vec<(String, HostValue)>),
    /// A typed array's bytes, little-endian: `elem_kind` is an `ffi::ELEM_*` value.
    TypedBytes {
        /// The element kind.
        elem_kind: u32,
        /// The view's bytes.
        bytes: Vec<u8>,
    },
}

impl HostValue {
    /// An object from its fields, in order.
    pub fn object<K: Into<String>>(fields: impl IntoIterator<Item = (K, HostValue)>) -> Self {
        HostValue::Object(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    /// An array from its items.
    pub fn array(items: impl IntoIterator<Item = HostValue>) -> Self {
        HostValue::Array(items.into_iter().collect())
    }

    /// The value as a number, when it is one.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            HostValue::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// The value as a string, when it is one.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            HostValue::String(s) => Some(s),
            _ => None,
        }
    }

    /// The value as data. A typed array crosses as its numeric-keyed object form, as the program's
    /// own `JSON.stringify` writes it; a non-finite number crosses as `null`.
    pub fn to_json(&self) -> Json {
        match self {
            HostValue::Null => Json::Null,
            HostValue::Bool(b) => Json::Bool(*b),
            HostValue::Number(n) => match serde_json::Number::from_f64(*n) {
                Some(n) => Json::Number(n),
                None => Json::Null,
            },
            HostValue::String(s) => Json::String(s.clone()),
            HostValue::Array(items) => Json::Array(items.iter().map(HostValue::to_json).collect()),
            HostValue::Object(fields) => {
                let mut map = Map::new();
                for (key, value) in fields {
                    map.insert(key.clone(), value.to_json());
                }
                Json::Object(map)
            }
            HostValue::TypedBytes { elem_kind, bytes } => typed_json(*elem_kind, bytes),
        }
    }

    /// The value a JSON value names, recognizing the typed-array marker the runtime uses for a copy.
    pub fn from_json(value: &Json) -> Self {
        match value {
            Json::Null => HostValue::Null,
            Json::Bool(b) => HostValue::Bool(*b),
            Json::Number(n) => HostValue::Number(n.as_f64().unwrap_or(f64::NAN)),
            Json::String(s) => HostValue::String(s.clone()),
            Json::Array(items) => {
                HostValue::Array(items.iter().map(HostValue::from_json).collect())
            }
            Json::Object(map) => match typed_marker(map) {
                Some((elem_kind, bytes)) => HostValue::TypedBytes { elem_kind, bytes },
                None => HostValue::Object(
                    map.iter()
                        .map(|(k, v)| (k.clone(), HostValue::from_json(v)))
                        .collect(),
                ),
            },
        }
    }
}

impl From<()> for HostValue {
    fn from(_: ()) -> Self {
        HostValue::Null
    }
}

impl From<bool> for HostValue {
    fn from(value: bool) -> Self {
        HostValue::Bool(value)
    }
}

impl From<f64> for HostValue {
    fn from(value: f64) -> Self {
        HostValue::Number(value)
    }
}

impl From<f32> for HostValue {
    fn from(value: f32) -> Self {
        HostValue::Number(value as f64)
    }
}

impl From<i64> for HostValue {
    fn from(value: i64) -> Self {
        HostValue::Number(value as f64)
    }
}

impl From<i32> for HostValue {
    fn from(value: i32) -> Self {
        HostValue::Number(value as f64)
    }
}

impl From<u64> for HostValue {
    fn from(value: u64) -> Self {
        HostValue::Number(value as f64)
    }
}

impl From<u32> for HostValue {
    fn from(value: u32) -> Self {
        HostValue::Number(value as f64)
    }
}

impl From<&str> for HostValue {
    fn from(value: &str) -> Self {
        HostValue::String(value.to_owned())
    }
}

impl From<String> for HostValue {
    fn from(value: String) -> Self {
        HostValue::String(value)
    }
}

impl From<Vec<HostValue>> for HostValue {
    fn from(value: Vec<HostValue>) -> Self {
        HostValue::Array(value)
    }
}

impl From<Json> for HostValue {
    fn from(value: Json) -> Self {
        HostValue::from_json(&value)
    }
}

/// A failure a host function raises: the kind's name (a host failure's, such as `"NotFound"`, or
/// `"TypeError"`) and its message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostError {
    /// The kind the failure names.
    pub kind: String,
    /// Its message.
    pub message: String,
}

impl HostError {
    /// A failure of `kind` with `message`.
    pub fn new(kind: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
        }
    }

    /// The host failure `HostFailure`.
    pub fn host(message: impl Into<String>) -> Self {
        Self::new("HostFailure", message)
    }

    /// The host failure `NotFound`.
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new("NotFound", message)
    }

    /// A `TypeError`.
    pub fn type_error(message: impl Into<String>) -> Self {
        Self::new("TypeError", message)
    }

    /// A `RangeError`.
    pub fn range(message: impl Into<String>) -> Self {
        Self::new("RangeError", message)
    }

    /// An `Error`.
    pub fn generic(message: impl Into<String>) -> Self {
        Self::new("Error", message)
    }
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)
    }
}

impl std::error::Error for HostError {}

/// A future a host function returns: its answer, or what it failed with.
pub type HostFuture = Pin<Box<dyn Future<Output = Result<HostValue, HostError>> + Send + 'static>>;

/// A synchronous host function body.
pub type SyncHostFn = Box<
    dyn for<'a> Fn(Vec<HostValue>, Option<TypedArray<'a>>) -> Result<HostValue, HostError>
        + Send
        + Sync,
>;
/// An asynchronous host function body.
pub type AsyncHostFn = Arc<dyn Fn(Vec<HostValue>) -> HostFuture + Send + Sync>;

/// A host function: one body, synchronous or asynchronous, and whether calling it suspends the run.
///
/// A synchronous body gets a typed array's bytes borrowed for the call; an asynchronous one gets
/// copies and runs on the calling thread when the program calls it.
pub struct HostFunction {
    /// The synchronous body, when there is one.
    pub sync: Option<SyncHostFn>,
    /// The asynchronous body, when there is one.
    pub async_fn: Option<AsyncHostFn>,
    /// Whether the call suspends the run for [`Runtime::resume_call`] to answer.
    pub durable: bool,
    /// The `length` the function reports.
    pub length: u32,
}

impl HostFunction {
    /// A synchronous host function.
    pub fn new<F>(f: F) -> Self
    where
        F: for<'a> Fn(Vec<HostValue>, Option<TypedArray<'a>>) -> Result<HostValue, HostError>
            + Send
            + Sync
            + 'static,
    {
        Self {
            sync: Some(Box::new(f)),
            async_fn: None,
            durable: false,
            length: 0,
        }
    }

    /// An asynchronous host function.
    pub fn new_async<F, Fut>(f: F) -> Self
    where
        F: Fn(Vec<HostValue>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<HostValue, HostError>> + Send + 'static,
    {
        let f = Arc::new(f);
        Self {
            sync: None,
            async_fn: Some(Arc::new(move |args| -> HostFuture { Box::pin(f(args)) })),
            durable: false,
            length: 0,
        }
    }

    /// Marks the function durable: calling it suspends a resumable run, and the host answers the
    /// pending call with [`Runtime::resume_call`]. A durable function's body is not run.
    pub fn durable(mut self) -> Self {
        self.durable = true;
        self
    }

    /// Sets the `length` the function reports.
    pub fn length(mut self, length: u32) -> Self {
        self.length = length;
        self
    }
}

/// A namespace's key function: the names under a dotted path.
pub type NamespaceKeys = Box<dyn Fn(&str) -> Result<Vec<String>, HostError> + Send + Sync>;
/// A namespace's call function: the call at a dotted path.
pub type NamespaceCall = Box<
    dyn for<'a> Fn(&str, Vec<HostValue>, Option<TypedArray<'a>>) -> Result<HostValue, HostError>
        + Send
        + Sync,
>;

/// A lazy host namespace, such as the conformance `tools`: `keys` names the members under a dotted
/// path, and `call` runs the function at a dotted path.
///
/// A path is relative to the namespace: `""` is the namespace itself, `"git"` its `git` member and
/// `"git.status"` the `status` under it.
pub struct Namespace {
    /// The names under a path; an empty list for a function's path.
    pub keys: NamespaceKeys,
    /// The call at a path. A synchronous call lends a typed array's bytes, like [`HostFunction::new`].
    pub call: NamespaceCall,
}

impl Namespace {
    /// A namespace from its key and call closures.
    pub fn new<K, C>(keys: K, call: C) -> Self
    where
        K: Fn(&str) -> Result<Vec<String>, HostError> + Send + Sync + 'static,
        C: for<'a> Fn(&str, Vec<HostValue>, Option<TypedArray<'a>>) -> Result<HostValue, HostError>
            + Send
            + Sync
            + 'static,
    {
        Self {
            keys: Box::new(keys),
            call: Box::new(call),
        }
    }
}

// ---------------------------------------------------------------------------
// The runtime
// ---------------------------------------------------------------------------

/// The output buffer a call starts with; a larger outcome asks for the real size and reads the last
/// outcome again rather than running anything twice.
const OUT_BUF_INITIAL: usize = 64 * 1024;
/// How many times a buffer too small is grown before the call gives up.
const GROW_ATTEMPTS: usize = 4;

/// The largest answer a callback caches for Blood's retry. Blood never retries past 16 MiB (and
/// refuses an answer above the run's heap budget first), so a larger answer would never be read back.
const CACHE_MAX_BYTES: usize = 16 * 1024 * 1024;

/// FNV-1a's 64-bit offset basis and prime, for the `keys` answers a path names.
const FNV_OFFSET: u64 = 0x0000_cbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// What a callback's oversized answer is cached as, so Blood's retry with a bigger buffer reads the
/// answer instead of running the host body a second time: the call it answered, and its JSON bytes.
type AnswerCache = Mutex<Option<(u64, Vec<u8>)>>;

struct HostBinding {
    function: HostFunction,
    /// The answer a call asked more room for, waiting for Blood to repeat the same `call_id`.
    cache: AnswerCache,
    /// The run's `timeout_ms` budget in milliseconds, `0` for none. Shared with `Handle` so a limit
    /// installed after the function was registered still bounds the async call it drives.
    timeout_ms: Arc<AtomicU64>,
}

struct NamespaceBinding {
    name: String,
    namespace: Namespace,
    /// The last oversized answer (a `keys` list or a `call` value), served to Blood's retry.
    cache: AnswerCache,
}

/// One handle to a `PsRuntime`, and the boxed Rust callbacks its registrations point at. The
/// callbacks' boxes must outlive the runtime, and are dropped after it is freed.
struct Handle {
    rt: u64,
    // Boxed, so each binding's address (the callback's `user_data`) never moves when a later
    // registration grows the vector.
    #[allow(clippy::vec_box)]
    host_fns: RefCell<Vec<Box<HostBinding>>>,
    #[allow(clippy::vec_box)]
    namespaces: RefCell<Vec<Box<NamespaceBinding>>>,
    /// The run's `timeout_ms` budget in milliseconds, `0` for none, shared with every binding so an
    /// async host call parks against the same deadline the Blood VM enforces.
    timeout_ms: Arc<AtomicU64>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        if self.rt != 0 {
            unsafe { ffi::ps_runtime_free(self.rt) };
        }
        // The callback boxes drop after this body runs: the runtime is already freed.
    }
}

/// A PsychoScript runtime: budgets, translation rules, host functions, namespaces, compiled programs
/// and at most one live run or session, all inside the Blood library.
///
/// It is not `Send` or `Sync`: one thread claims the handle for the duration of a call. Give each
/// thread its own runtime (see `tests/parity.rs`).
pub struct Runtime {
    handle: Rc<Handle>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Runtime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runtime")
            .field("handle", &self.handle.rt)
            .finish()
    }
}

impl Runtime {
    /// A fresh runtime with the runtime's default budgets, no host registrations and no compiled
    /// programs.
    ///
    /// # Panics
    /// When the Blood library cannot make a handle.
    pub fn new() -> Self {
        match Self::try_new() {
            Ok(runtime) => runtime,
            Err(message) => panic!("psychoscript-blood: {message}"),
        }
    }

    /// A fresh runtime, or why the Blood library refused to make one.
    pub fn try_new() -> Result<Self, String> {
        let rt = unsafe { ffi::ps_runtime_new() };
        if rt == 0 {
            return Err("the runtime could not be created".to_owned());
        }
        Ok(Self {
            handle: Rc::new(Handle {
                rt,
                host_fns: RefCell::new(Vec::new()),
                namespaces: RefCell::new(Vec::new()),
                timeout_ms: Arc::new(AtomicU64::new(0)),
            }),
        })
    }

    /// The `PsRuntime` handle the ABI names.
    pub fn raw(&self) -> u64 {
        self.handle.rt
    }

    /// Installs `limits` for every later run.
    ///
    /// # Panics
    /// When the runtime refuses them (a value that is zero or out of range).
    pub fn limits(self, limits: Limits) -> Self {
        if let Err(message) = self.try_limits(limits) {
            panic!("psychoscript-blood: limits refused: {message}");
        }
        self
    }

    /// Installs `limits`, or says why the runtime refused them.
    pub fn try_limits(&self, limits: Limits) -> Result<(), String> {
        let mut flags = 0u32;
        let mut depth = 0u32;
        if limits.max_steps.is_some() {
            flags |= ffi::LIMIT_MAX_STEPS;
        }
        if limits.timeout_ms.is_some() {
            flags |= ffi::LIMIT_TIMEOUT_MS;
        }
        if limits.max_heap_bytes.is_some() {
            flags |= ffi::LIMIT_MAX_HEAP_BYTES;
        }
        if let Some(value) = limits.max_value_depth {
            let value = u32::try_from(value).map_err(|_| "max_value_depth does not fit in u32")?;
            flags |= ffi::LIMIT_MAX_VALUE_DEPTH;
            depth = value;
        }
        if limits.max_output_bytes.is_some() {
            flags |= ffi::LIMIT_MAX_OUTPUT_BYTES;
        }
        if limits.max_source_bytes.is_some() {
            flags |= ffi::LIMIT_MAX_SOURCE_BYTES;
        }
        if limits.slice_ms.is_some() {
            flags |= ffi::LIMIT_SLICE_MS;
        }
        let code = unsafe {
            ffi::ps_runtime_set_limits(
                self.raw(),
                flags,
                limits.max_steps.unwrap_or(0),
                limits.timeout_ms.unwrap_or(0),
                limits.max_heap_bytes.unwrap_or(0),
                depth,
                limits.max_output_bytes.map(|n| n as u64).unwrap_or(0),
                limits.max_source_bytes.map(|n| n as u64).unwrap_or(0),
                limits.slice_ms.unwrap_or(0),
            )
        };
        let accepted = abi_result(code as i64);
        if accepted.is_ok() {
            // The Blood VM enforces `timeout_ms` on its own; an async host body runs outside it, so
            // the same deadline bounds `block_on_with_timeout`.
            self.handle
                .timeout_ms
                .store(limits.timeout_ms.unwrap_or(0), Ordering::Relaxed);
        }
        accepted
    }

    /// Sets how host calls translate program functions and promises.
    ///
    /// # Panics
    /// When the runtime refuses the rules.
    pub fn translate(self, translate: Translate) -> Self {
        if let Err(message) = self.try_translate(translate) {
            panic!("psychoscript-blood: translate refused: {message}");
        }
        self
    }

    /// Sets the translation rules, or says why the runtime refused them.
    pub fn try_translate(&self, translate: Translate) -> Result<(), String> {
        let code = unsafe {
            ffi::ps_runtime_set_translate(
                self.raw(),
                translate.functions.code(),
                translate.promises.code(),
            )
        };
        abi_result(code as i64)
    }

    /// Registers `function` as the global `name` every later run installs.
    ///
    /// # Panics
    /// When the runtime refuses the registration (a closed handle, an empty name).
    pub fn host_fn(self, name: &str, function: HostFunction) -> Self {
        if let Err(message) = self.try_host_fn(name, function) {
            panic!("psychoscript-blood: host function {name:?} refused: {message}");
        }
        self
    }

    /// Registers a host function, or says why the runtime refused it.
    pub fn try_host_fn(&self, name: &str, function: HostFunction) -> Result<(), String> {
        // `HOST_FLAG_IDEMPOTENT` lets Blood repeat a call whose answer needed more room than its
        // buffer. The answer cache serves that repeat, so the body runs exactly once: the flag
        // describes the retry, not the host's own side effects.
        let flags = ffi::HOST_FLAG_IDEMPOTENT
            | if function.durable {
                ffi::HOST_FLAG_DURABLE | ffi::HOST_FLAG_ASYNC
            } else if function.async_fn.is_some() {
                ffi::HOST_FLAG_ASYNC
            } else {
                ffi::HOST_FLAG_SYNC
            };
        let length = function.length;
        let binding = Box::new(HostBinding {
            function,
            cache: Mutex::new(None),
            timeout_ms: Arc::clone(&self.handle.timeout_ms),
        });
        let user_data = (&*binding as *const HostBinding) as usize as u64;
        let callback = host_invoke_trampoline as *const () as usize as u64;
        let code = unsafe {
            ffi::ps_runtime_register_host_fn(
                self.raw(),
                name.as_ptr(),
                name.len(),
                length,
                flags,
                callback,
                user_data,
            )
        };
        abi_result(code as i64)?;
        self.handle.host_fns.borrow_mut().push(binding);
        Ok(())
    }

    /// Registers `namespace` as the global `name` every later run installs.
    ///
    /// # Panics
    /// When the runtime refuses the registration.
    pub fn namespace(self, name: &str, namespace: Namespace) -> Self {
        if let Err(message) = self.try_namespace(name, namespace) {
            panic!("psychoscript-blood: namespace {name:?} refused: {message}");
        }
        self
    }

    /// Registers a namespace, or says why the runtime refused it.
    pub fn try_namespace(&self, name: &str, namespace: Namespace) -> Result<(), String> {
        let binding = Box::new(NamespaceBinding {
            name: name.to_owned(),
            namespace,
            cache: Mutex::new(None),
        });
        let user_data = (&*binding as *const NamespaceBinding) as usize as u64;
        let keys = ns_keys_trampoline as *const () as usize as u64;
        let call = ns_call_trampoline as *const () as usize as u64;
        let code = unsafe {
            ffi::ps_runtime_register_namespace(
                self.raw(),
                name.as_ptr(),
                name.len(),
                keys,
                call,
                call,
                user_data,
            )
        };
        abi_result(code as i64)?;
        self.handle.namespaces.borrow_mut().push(binding);
        Ok(())
    }

    /// Installs the static bindings (a JSON object) every later run installs as globals.
    ///
    /// # Panics
    /// When the value is not an object or the runtime refuses it.
    pub fn bindings(self, bindings: impl Into<Json>) -> Self {
        let json = bindings.into();
        assert!(
            json.is_object(),
            "psychoscript-blood: bindings must be a JSON object"
        );
        let text = serde_json::to_string(&json).expect("a JSON value serializes");
        let code =
            unsafe { ffi::ps_runtime_set_bindings_json(self.raw(), text.as_ptr(), text.len()) };
        assert_eq!(code, 0, "psychoscript-blood: bindings refused: {code}");
        self
    }

    /// Runs `source` once on a fresh VM.
    pub fn execute(&self, source: &str) -> Outcome {
        match self.try_execute(source) {
            Ok(outcome) => outcome,
            Err(message) => Outcome::failure("ExecutionFailure", message),
        }
    }

    /// Runs `source` once, or says why the ABI refused the call.
    pub fn try_execute(&self, source: &str) -> Result<Outcome, String> {
        let bytes = source.as_bytes();
        self.eval_outcome(|out, len| unsafe {
            ffi::ps_runtime_eval(self.raw(), bytes.as_ptr(), bytes.len(), out, len)
        })
    }

    /// Runs `source` as [`Runtime::execute`] and wraps the outcome in a [`Run`].
    pub fn run(&self, source: &str) -> Run {
        Run {
            outcome: self.execute(source),
        }
    }

    /// Compiles `source` into a program image this runtime can run again.
    pub fn compile(&self, source: &str) -> Result<Program, Diagnostic> {
        let bytes = source.as_bytes();
        let code = unsafe { ffi::ps_runtime_compile(self.raw(), bytes.as_ptr(), bytes.len()) };
        if code >= 0 {
            return Ok(Program {
                id: code as u32,
                runtime: self.raw(),
            });
        }
        if code == ffi::PS_ERR_ARG
            && let Ok(outcome) = self.last_outcome()
            && let Err(diagnostic) = outcome.result
        {
            return Err(diagnostic);
        }
        Err(Diagnostic::new("ExecutionFailure", abi_message(code)))
    }

    /// Runs compiled program `program` on a fresh VM.
    pub fn execute_compiled(&self, program: &Program) -> Outcome {
        if program.runtime != self.raw() {
            return Outcome::failure(
                "ExecutionFailure",
                "the program was compiled by another runtime",
            );
        }
        let id = program.id;
        match self.eval_outcome(|out, len| unsafe {
            ffi::ps_runtime_eval_compiled(self.raw(), id, out, len)
        }) {
            Ok(outcome) => outcome,
            Err(message) => Outcome::failure("ExecutionFailure", message),
        }
    }

    /// Runs `source`, suspending on a durable host call instead of failing it.
    ///
    /// A suspended run is answered with [`Runtime::resume_call`], saved with [`Runtime::to_bytes`],
    /// or dropped.
    pub fn execute_resumable(&self, source: &str) -> Outcome {
        let bytes = source.as_bytes();
        match self.eval_outcome(|out, len| unsafe {
            ffi::ps_runtime_eval_resumable(self.raw(), bytes.as_ptr(), bytes.len(), out, len)
        }) {
            Ok(outcome) => outcome,
            Err(message) => Outcome::failure("ExecutionFailure", message),
        }
    }

    /// The host call the suspended run waits for, when there is one.
    pub fn pending_call(&self) -> Option<PendingCall> {
        let bytes = self
            .read_bytes(|out, len| unsafe { ffi::ps_runtime_pending_call(self.raw(), out, len) })
            .ok()?;
        if bytes.is_empty() {
            return None;
        }
        let json: Json = serde_json::from_slice(&bytes).ok()?;
        parse_pending(&json)
    }

    /// Answers the suspended run's call `call_id` and continues it: `Ok` is the call's value,
    /// `Err` is what it failed with.
    pub fn resume_call(&self, call_id: u64, result: Result<Json, HostError>) -> Outcome {
        let (is_err, kind, payload) = match result {
            Ok(value) => (
                0u32,
                String::new(),
                serde_json::to_string(&value).unwrap_or_default(),
            ),
            Err(error) => (
                1u32,
                error.kind.clone(),
                serde_json::to_string(&error.message).unwrap_or_default(),
            ),
        };
        let kind_bytes = kind.as_bytes();
        let value_bytes = payload.as_bytes();
        match self.eval_outcome(|out, len| unsafe {
            ffi::ps_runtime_resume_call(
                self.raw(),
                call_id,
                is_err,
                kind_bytes.as_ptr(),
                kind_bytes.len(),
                value_bytes.as_ptr(),
                value_bytes.len(),
                out,
                len,
            )
        }) {
            Ok(outcome) => outcome,
            Err(message) => Outcome::failure("ExecutionFailure", message),
        }
    }

    /// The active run's snapshot bytes (`PSB1` wire format), for [`Runtime::from_bytes`].
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        self.read_bytes(|out, len| unsafe {
            ffi::ps_runtime_snapshot_to_bytes(self.raw(), out, len)
        })
    }

    /// Restores a run from [`Runtime::to_bytes`]'s bytes, re-attaching this runtime's host
    /// registrations.
    pub fn from_bytes(&mut self, bytes: &[u8]) -> Result<(), String> {
        let code =
            unsafe { ffi::ps_runtime_snapshot_from_bytes(self.raw(), bytes.as_ptr(), bytes.len()) };
        abi_result(code as i64)
    }

    /// Starts a session: runs `source`, whose top-level value becomes the exports [`Session`] calls
    /// functions on, and keeps the run.
    ///
    /// The returned outcome reports `null` on success: a session's result is callable state, not data.
    pub fn session(&self, source: &str) -> (Session, Outcome) {
        let bytes = source.as_bytes();
        let outcome = match self.eval_outcome(|out, len| unsafe {
            ffi::ps_session_start(self.raw(), bytes.as_ptr(), bytes.len(), out, len)
        }) {
            Ok(outcome) => outcome,
            Err(message) => Outcome::failure("ExecutionFailure", message),
        };
        (
            Session {
                handle: Rc::clone(&self.handle),
            },
            outcome,
        )
    }

    /// The bytes the active run's reachable heap occupies.
    pub fn heap_bytes(&self) -> u64 {
        unsafe { ffi::ps_runtime_heap_bytes(self.raw()) }
    }

    /// Collects the active run's garbage and answers the measured heap size afterwards.
    pub fn gc_collect(&self) -> u64 {
        unsafe { ffi::ps_runtime_gc_collect(self.raw()) }
    }

    /// The last outcome's envelope, without running anything.
    fn last_outcome(&self) -> Result<Outcome, String> {
        self.eval_outcome(|out, len| unsafe { ffi::ps_runtime_last_outcome(self.raw(), out, len) })
    }

    /// Calls `op` with a buffer and parses the outcome envelope it wrote, growing once through
    /// `ps_runtime_last_outcome` when the buffer was too small (never running anything twice).
    fn eval_outcome<F>(&self, mut op: F) -> Result<Outcome, String>
    where
        F: FnMut(*mut u8, usize) -> i64,
    {
        let mut buffer = vec![0u8; OUT_BUF_INITIAL];
        let mut code = op(buffer.as_mut_ptr(), buffer.len());
        for _ in 0..GROW_ATTEMPTS {
            if code < 0 {
                return Err(abi_message(code));
            }
            if (code as usize) <= buffer.len() {
                break;
            }
            buffer.resize(code as usize, 0);
            code = unsafe {
                ffi::ps_runtime_last_outcome(self.raw(), buffer.as_mut_ptr(), buffer.len())
            };
        }
        if code < 0 {
            return Err(abi_message(code));
        }
        let len = (code as usize).min(buffer.len());
        parse_envelope(&buffer[..len])
    }

    /// Runs `op`, growing its output buffer until everything fits.
    fn read_bytes<F>(&self, mut op: F) -> Result<Vec<u8>, String>
    where
        F: FnMut(*mut u8, usize) -> i64,
    {
        let mut buffer = vec![0u8; OUT_BUF_INITIAL];
        for _ in 0..GROW_ATTEMPTS {
            let code = op(buffer.as_mut_ptr(), buffer.len());
            if code < 0 {
                return Err(abi_message(code));
            }
            let needed = code as usize;
            if needed <= buffer.len() {
                buffer.truncate(needed);
                return Ok(buffer);
            }
            buffer.resize(needed, 0);
        }
        Err("the output did not fit in its buffer".to_owned())
    }
}

/// A compiled program image, from [`Runtime::compile`]. It belongs to the runtime that compiled it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Program {
    id: u32,
    runtime: u64,
}

impl Program {
    /// The program id the runtime stores it under.
    pub fn id(&self) -> u32 {
        self.id
    }
}

/// A session: a run kept between calls, whose exports [`Session::call`] runs. It shares its runtime's
/// handle with the [`Runtime`] that started it, and keeps the runtime alive while it lives.
#[derive(Clone)]
pub struct Session {
    handle: Rc<Handle>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("handle", &self.handle.rt)
            .finish()
    }
}

impl Session {
    /// Calls the export `name` with `args` (a JSON array).
    ///
    /// # Panics
    /// When `args` is not a JSON array.
    pub fn call(&self, name: &str, args: &Json) -> Outcome {
        assert!(
            args.is_array(),
            "psychoscript-blood: session arguments must be a JSON array"
        );
        let text = serde_json::to_string(args).expect("a JSON value serializes");
        let name = name.as_bytes();
        let text = text.as_bytes();
        match self.eval_outcome(|out, len| unsafe {
            ffi::ps_session_call(
                self.handle.rt,
                name.as_ptr(),
                name.len(),
                text.as_ptr(),
                text.len(),
                out,
                len,
            )
        }) {
            Ok(outcome) => outcome,
            Err(message) => Outcome::failure("ExecutionFailure", message),
        }
    }

    /// Calls `name` with arguments given as host values.
    pub fn call_values(&self, name: &str, args: impl IntoIterator<Item = HostValue>) -> Outcome {
        let args = Json::Array(args.into_iter().map(|value| value.to_json()).collect());
        self.call(name, &args)
    }

    /// Evaluates module `source` inside the session, keeping its heap and exports.
    pub fn eval_module(&self, name: &str, source: &str) -> Outcome {
        let name = name.as_bytes();
        let source = source.as_bytes();
        match self.eval_outcome(|out, len| unsafe {
            ffi::ps_session_eval_module(
                self.handle.rt,
                name.as_ptr(),
                name.len(),
                source.as_ptr(),
                source.len(),
                out,
                len,
            )
        }) {
            Ok(outcome) => outcome,
            Err(message) => Outcome::failure("ExecutionFailure", message),
        }
    }

    /// The session's state between calls, as [`Runtime::from_bytes`] restores it.
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        self.read_bytes(|out, len| unsafe {
            ffi::ps_runtime_snapshot_to_bytes(self.handle.rt, out, len)
        })
    }

    /// Restores a session from [`Session::to_bytes`]'s bytes in a fresh runtime.
    pub fn from_bytes(bytes: &[u8]) -> Result<Session, Diagnostic> {
        let mut runtime = Runtime::new();
        match runtime.from_bytes(bytes) {
            Ok(()) => Ok(Session {
                handle: Rc::clone(&runtime.handle),
            }),
            Err(message) => Err(Diagnostic::new("ExecutionFailure", message)),
        }
    }

    /// The bytes the session's reachable heap occupies.
    pub fn heap_bytes(&self) -> u64 {
        unsafe { ffi::ps_runtime_heap_bytes(self.handle.rt) }
    }

    fn eval_outcome<F>(&self, op: F) -> Result<Outcome, String>
    where
        F: FnMut(*mut u8, usize) -> i64,
    {
        let runtime = Runtime {
            handle: Rc::clone(&self.handle),
        };
        runtime.eval_outcome(op)
    }

    fn read_bytes<F>(&self, op: F) -> Result<Vec<u8>, String>
    where
        F: FnMut(*mut u8, usize) -> i64,
    {
        let runtime = Runtime {
            handle: Rc::clone(&self.handle),
        };
        runtime.read_bytes(op)
    }
}

/// [`Runtime::to_bytes`], as a free function.
pub fn to_bytes(runtime: &Runtime) -> Result<Vec<u8>, String> {
    runtime.to_bytes()
}

/// [`Runtime::from_bytes`], as a free function.
pub fn from_bytes(runtime: &mut Runtime, bytes: &[u8]) -> Result<(), String> {
    runtime.from_bytes(bytes)
}

// ---------------------------------------------------------------------------
// The conformance `tools` namespace
// ---------------------------------------------------------------------------

/// The `tools` host namespace of `rust/conformance/reference.rs` and the Rust bench drivers:
///
/// - `keys("")` is `["echo", "fail", "git", "upload"]`, `keys("git")` is `["status"]`, and a
///   function's path names nothing; any other path fails with `NotFound` and
///   `No namespace at tools.<path>.`
/// - `echo` gives its first argument's own `id` when that argument is an object, else `null`.
/// - `fail` fails with the host failure `HostFailure` and `boom`.
/// - `git.status` gives `{branch: "main", dirty: true}`.
/// - `upload` sums the bytes of a typed array (read in place through [`TypedArray`]), or of a plain
///   array's numbers as float32 bytes, modulo 1000003.
/// - any other function path fails with `NotFound` and `No function at tools.<path>.`
pub fn reference_tools_namespace() -> Namespace {
    Namespace::new(
        |path| match path {
            "" => Ok(vec![
                "echo".to_owned(),
                "fail".to_owned(),
                "git".to_owned(),
                "upload".to_owned(),
            ]),
            "git" => Ok(vec!["status".to_owned()]),
            "echo" | "fail" | "upload" | "git.status" => Ok(Vec::new()),
            other => Err(HostError::not_found(format!(
                "No namespace at tools.{other}."
            ))),
        },
        |path, args, lent| match path {
            "echo" => Ok(match args.first() {
                Some(HostValue::Object(fields)) => fields
                    .iter()
                    .find(|(key, _)| key == "id")
                    .map_or(HostValue::Null, |(_, value)| value.clone()),
                _ => HostValue::Null,
            }),
            "fail" => Err(HostError::host("boom")),
            "git.status" => Ok(HostValue::object([
                ("branch", HostValue::from("main")),
                ("dirty", HostValue::Bool(true)),
            ])),
            "upload" => Ok(HostValue::Number(upload_sum(&args, lent) % 1_000_003.0)),
            other => Err(HostError::not_found(format!(
                "No function at tools.{other}."
            ))),
        },
    )
}

/// `tools.upload`'s sum: a lent typed array's bytes in place, else a typed-array copy, else a plain
/// array's numbers as little-endian float32.
fn upload_sum(args: &[HostValue], lent: Option<TypedArray<'_>>) -> f64 {
    if let Some(typed) = lent {
        return typed.bytes.iter().map(|byte| *byte as u64).sum::<u64>() as f64;
    }
    match args.first() {
        Some(HostValue::TypedBytes { bytes, .. }) => {
            bytes.iter().map(|byte| *byte as u64).sum::<u64>() as f64
        }
        Some(HostValue::Array(items)) => items
            .iter()
            .flat_map(|item| {
                let n = item.as_f64().unwrap_or(f64::NAN);
                (n as f32).to_le_bytes()
            })
            .map(|byte| byte as u64)
            .sum::<u64>() as f64,
        _ => 0.0,
    }
}

// ---------------------------------------------------------------------------
// The C callbacks
// ---------------------------------------------------------------------------

/// What a host function's body answered.
enum HostAnswer {
    Value(HostValue),
    Suspend,
}

/// Runs a host function's body: a durable function never runs, an async one is driven to its end
/// under the run's remaining `timeout_ms`, a sync one reads a lent typed array in place.
fn answer_host(
    function: &HostFunction,
    args: Vec<HostValue>,
    lent: Option<TypedArray<'_>>,
    timeout_ms: Option<u64>,
) -> Result<HostAnswer, HostError> {
    if function.durable {
        return Ok(HostAnswer::Suspend);
    }
    if let Some(body) = &function.async_fn {
        return Ok(HostAnswer::Value(block_on_with_timeout(
            body(args),
            timeout_ms,
        )??));
    }
    if let Some(body) = &function.sync {
        return Ok(HostAnswer::Value(body(args, lent)?));
    }
    Err(HostError::new(
        "TypeError",
        "This host function has no body.",
    ))
}

/// The `timeout_ms` a binding's async calls are bounded by, `None` when the run has no deadline.
fn binding_timeout(binding: &HostBinding) -> Option<u64> {
    match binding.timeout_ms.load(Ordering::Relaxed) {
        0 => None,
        millis => Some(millis),
    }
}

unsafe extern "C" fn host_invoke_trampoline(
    user_data: u64,
    call_id: u64,
    _path_ptr: *const u8,
    _path_len: usize,
    args_ptr: *const u8,
    args_len: usize,
    lent_ptr: *const u8,
    lent_len: usize,
    lent_elem_kind: u32,
    out_ptr: *mut u8,
    out_len: usize,
) -> i64 {
    // SAFETY: `out_ptr`/`out_len` is the buffer Blood owns for the duration of this call, and it is
    // also where a caught panic's message goes below.
    let out: &mut [u8] = unsafe { out_bytes(out_ptr, out_len) };
    // A host body is arbitrary Rust: a panic in it must become a callback error, never an unwind
    // across this `extern "C"` frame (which aborts the whole process).
    let answered = std::panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `user_data` is the `HostBinding` box `Runtime::try_host_fn` keeps alive for the
        // runtime's life; Blood passes back exactly what was registered, and never calls after the free.
        let binding: &HostBinding = unsafe { &*(user_data as *const HostBinding) };
        if let Some(bytes) = take_cached(&binding.cache, call_id, out.len()) {
            return write_out(out, &bytes, false);
        }
        let args: &[u8] = unsafe { view(args_ptr, args_len) };
        let mut values = parse_host_args(args);
        let lent = lend(lent_ptr, lent_len, lent_elem_kind);
        if let Some(typed) = lent {
            let copy = HostValue::TypedBytes {
                elem_kind: typed.elem_kind,
                bytes: typed.bytes.to_vec(),
            };
            if values.is_empty() {
                values.push(copy);
            } else {
                values[0] = copy;
            }
        }
        let timeout_ms = binding_timeout(binding);
        match answer_host(&binding.function, values, lent, timeout_ms) {
            Ok(HostAnswer::Suspend) => {
                clear_cached(&binding.cache);
                ffi::PS_CB_SUSPEND
            }
            Ok(HostAnswer::Value(value)) => {
                write_cached_json_out(out, &binding.cache, call_id, &value.to_json())
            }
            Err(error) => {
                clear_cached(&binding.cache);
                write_host_error(out, &error)
            }
        }
    }));
    match answered {
        Ok(code) => code,
        Err(payload) => write_host_panic(out, &payload),
    }
}

unsafe extern "C" fn ns_keys_trampoline(
    user_data: u64,
    path_ptr: *const u8,
    path_len: usize,
    out_ptr: *mut u8,
    out_len: usize,
) -> i64 {
    // SAFETY: as in `host_invoke_trampoline`: the namespace box outlives the registration.
    let out: &mut [u8] = unsafe { out_bytes(out_ptr, out_len) };
    let answered = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let binding: &NamespaceBinding = unsafe { &*(user_data as *const NamespaceBinding) };
        let raw: &[u8] = unsafe { view(path_ptr, path_len) };
        let raw_text = parse_path(raw);
        let path = relative_path(&binding.name, &raw_text);
        // `keys` has no call id in the ABI, so its answer is cached under the path it names.
        let key = keys_cache_key(path.as_bytes());
        if let Some(bytes) = take_cached(&binding.cache, key, out.len()) {
            return write_out(out, &bytes, false);
        }
        match (binding.namespace.keys)(path) {
            Ok(keys) => write_cached_json_out(
                out,
                &binding.cache,
                key,
                &Json::Array(keys.into_iter().map(Json::String).collect()),
            ),
            Err(error) => {
                clear_cached(&binding.cache);
                write_host_error(out, &error)
            }
        }
    }));
    match answered {
        Ok(code) => code,
        Err(payload) => write_host_panic(out, &payload),
    }
}

unsafe extern "C" fn ns_call_trampoline(
    user_data: u64,
    call_id: u64,
    path_ptr: *const u8,
    path_len: usize,
    args_ptr: *const u8,
    args_len: usize,
    lent_ptr: *const u8,
    lent_len: usize,
    lent_elem_kind: u32,
    out_ptr: *mut u8,
    out_len: usize,
) -> i64 {
    // SAFETY: as in `host_invoke_trampoline`.
    let out: &mut [u8] = unsafe { out_bytes(out_ptr, out_len) };
    let answered = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let binding: &NamespaceBinding = unsafe { &*(user_data as *const NamespaceBinding) };
        if let Some(bytes) = take_cached(&binding.cache, call_id, out.len()) {
            return write_out(out, &bytes, false);
        }
        let raw: &[u8] = unsafe { view(path_ptr, path_len) };
        let args: &[u8] = unsafe { view(args_ptr, args_len) };
        let raw_text = parse_path(raw);
        let path = relative_path(&binding.name, &raw_text).to_owned();
        let mut values = parse_host_args(args);
        let lent = lend(lent_ptr, lent_len, lent_elem_kind);
        if let Some(typed) = lent {
            let copy = HostValue::TypedBytes {
                elem_kind: typed.elem_kind,
                bytes: typed.bytes.to_vec(),
            };
            if values.is_empty() {
                values.push(copy);
            } else {
                values[0] = copy;
            }
        }
        match (binding.namespace.call)(&path, values, lent) {
            Ok(value) => write_cached_json_out(out, &binding.cache, call_id, &value.to_json()),
            Err(error) => {
                clear_cached(&binding.cache);
                write_host_error(out, &error)
            }
        }
    }));
    match answered {
        Ok(code) => code,
        Err(payload) => write_host_panic(out, &payload),
    }
}

/// A typed array the program lent to a synchronous call, when it lent one. Blood passes
/// `ffi::HOST_NO_LEND_KIND` when it lent nothing.
fn lend<'a>(ptr: *const u8, len: usize, elem_kind: u32) -> Option<TypedArray<'a>> {
    if elem_kind == ffi::HOST_NO_LEND_KIND {
        return None;
    }
    // SAFETY: Blood lent `len` valid bytes at `ptr` for the duration of this callback.
    let bytes = unsafe { view(ptr, len) };
    Some(TypedArray::new(elem_kind, bytes))
}

/// The arguments a callback received, as host values. A malformed array is no arguments.
fn parse_host_args(bytes: &[u8]) -> Vec<HostValue> {
    match serde_json::from_slice::<Json>(bytes) {
        Ok(Json::Array(items)) => items.iter().map(HostValue::from_json).collect(),
        _ => Vec::new(),
    }
}

/// A namespace call's path: the dotted text Blood passes, or a JSON array of names.
fn parse_path(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    if text.starts_with('[')
        && let Ok(Json::Array(items)) = serde_json::from_str::<Json>(&text)
    {
        let names: Vec<&str> = items.iter().filter_map(Json::as_str).collect();
        return names.join(".");
    }
    text.into_owned()
}

/// A path relative to the namespace's name: Blood may pass the name first (`tools.git.status`) or
/// only the path (`git.status`).
fn relative_path<'a>(name: &str, path: &'a str) -> &'a str {
    if path == name {
        return "";
    }
    match path.strip_prefix(name) {
        Some(rest) => match rest.strip_prefix('.') {
            Some(rest) => rest,
            None => path,
        },
        None => path,
    }
}

/// Computes a stable cache key for `ns_keys` (which has no `call_id` in the C ABI).
fn keys_cache_key(path: &[u8]) -> u64 {
    let mut h: u64 = FNV_OFFSET;
    for &b in path {
        h ^= b as u64;
        h = h.wrapping_mul(FNV_PRIME);
    }
    h | (1u64 << 63)
}

/// Returns and removes a cached oversized response when `key` matches and `out_len` is big enough.
fn take_cached(cache: &AnswerCache, key: u64, out_len: usize) -> Option<Vec<u8>> {
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((cached_key, bytes)) = guard.as_ref()
        && *cached_key == key
        && bytes.len() <= out_len
    {
        return guard.take().map(|(_, b)| b);
    }
    None
}

fn clear_cached(cache: &AnswerCache) {
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    *guard = None;
}

/// Serializes `value` as JSON; if it overflows `out`, caches it under `key` so a retry avoids
/// double-executing the host closure.
fn write_cached_json_out(out: &mut [u8], cache: &AnswerCache, key: u64, value: &Json) -> i64 {
    let text = serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec());
    if text.len() > out.len() {
        let len = text.len() as i64;
        if text.len() <= CACHE_MAX_BYTES {
            let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Some((key, text));
        }
        return len;
    }
    clear_cached(cache);
    write_out(out, &text, false)
}

/// Converts a caught Rust panic payload into a `PS_CB_ERR_GENERIC` error message in `out`.
fn write_host_panic(out: &mut [u8], payload: &(dyn std::any::Any + Send)) -> i64 {
    let detail = if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_owned()
    };
    let msg = format!("Host callback panicked: {detail}");
    write_out(out, msg.as_bytes(), true);
    ffi::PS_CB_ERR_GENERIC
}

/// Drives an async host future to completion, bounded by `timeout_ms` when set.
fn block_on_with_timeout<F: Future>(
    future: F,
    timeout_ms: Option<u64>,
) -> Result<F::Output, HostError> {
    struct Unpark(std::thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker: std::task::Waker = Arc::new(Unpark(std::thread::current())).into();
    let mut context = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    let deadline =
        timeout_ms.map(|ms| std::time::Instant::now() + std::time::Duration::from_millis(ms));
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return Ok(value),
            Poll::Pending => match deadline {
                Some(dl) => {
                    let now = std::time::Instant::now();
                    if now >= dl {
                        return Err(HostError::new(
                            "TimeoutExceeded",
                            "Async host call timed out.",
                        ));
                    }
                    std::thread::park_timeout(dl.saturating_duration_since(now));
                }
                None => std::thread::park(),
            },
        }
    }
}

/// Writes a value's JSON into `out`, answers the whole length it needed.
#[allow(dead_code)]
fn write_json_out(out: &mut [u8], value: &Json) -> i64 {
    let text = serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec());
    write_out(out, &text, false)
}

/// Copies `text` into `out`, answers the whole length it needed.
fn write_out(out: &mut [u8], text: &[u8], nul: bool) -> i64 {
    let room = if nul {
        out.len().saturating_sub(1)
    } else {
        out.len()
    };
    let count = text.len().min(room);
    out[..count].copy_from_slice(&text[..count]);
    if nul && !out.is_empty() {
        out[count] = 0;
    }
    text.len() as i64
}

/// Writes a host error as the callback convention names it.
fn write_host_error(out: &mut [u8], error: &HostError) -> i64 {
    let message = error.message.as_bytes();
    match error.kind.as_str() {
        "HostFailure" => {
            write_out(out, message, true);
            ffi::PS_CB_ERR_HOST
        }
        "NotFound" => {
            write_out(out, message, true);
            ffi::PS_CB_ERR_NOT_FOUND
        }
        "TypeError" => {
            write_out(out, message, true);
            ffi::PS_CB_ERR_TYPE
        }
        "RangeError" => {
            write_out(out, message, true);
            ffi::PS_CB_ERR_RANGE
        }
        "Error" => {
            write_out(out, message, true);
            ffi::PS_CB_ERR_GENERIC
        }
        kind => {
            let text = format!("{kind}\n{}", error.message);
            write_out(out, text.as_bytes(), true);
            ffi::PS_CB_ERR_CUSTOM
        }
    }
}

/// A borrowed slice of `len` bytes at `ptr`, empty when `len` is 0.
unsafe fn view<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 || ptr.is_null() {
        &[]
    } else {
        // SAFETY: the caller guarantees that `ptr` names `len` readable bytes for `'a`.
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }
}

/// A borrowed mutable slice of `len` bytes at `ptr`, empty when `len` is 0.
unsafe fn out_bytes<'a>(ptr: *mut u8, len: usize) -> &'a mut [u8] {
    if len == 0 || ptr.is_null() {
        &mut []
    } else {
        // SAFETY: the caller guarantees that `ptr` names `len` writable bytes for `'a`.
        unsafe { std::slice::from_raw_parts_mut(ptr, len) }
    }
}

/// Drives a host function's future to its end on this thread, parking until it is woken.
#[allow(dead_code)]
fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker: std::task::Waker = Arc::new(Unpark(std::thread::current())).into();
    let mut context = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::park(),
        }
    }
}

// ---------------------------------------------------------------------------
// JSON helpers
// ---------------------------------------------------------------------------

/// The outcome envelope `runtime.blood` writes, read back into an [`Outcome`].
fn parse_envelope(bytes: &[u8]) -> Result<Outcome, String> {
    if bytes.is_empty() {
        return Err("the runtime wrote no outcome".to_owned());
    }
    let json: Json = serde_json::from_slice(bytes)
        .map_err(|error| format!("the outcome is not JSON: {error}"))?;
    let object = json
        .as_object()
        .ok_or_else(|| "the outcome is not a JSON object".to_owned())?;
    let ok = object.get("ok").and_then(Json::as_bool).unwrap_or(false);
    let suspended = object
        .get("suspended")
        .and_then(Json::as_bool)
        .unwrap_or(false);
    let logs = match object.get("logs") {
        Some(Json::Array(items)) => items
            .iter()
            .filter_map(Json::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    let warnings = match object.get("warnings") {
        Some(Json::Array(items)) => items.iter().map(Diagnostic::from_json).collect(),
        _ => Vec::new(),
    };
    let truncated = object
        .get("truncated")
        .and_then(Json::as_bool)
        .unwrap_or(false);
    let metadata = object.get("metadata").cloned().unwrap_or(Json::Null);
    let pending = object.get("pending").and_then(parse_pending);
    let result = if ok {
        Ok(object.get("value").cloned().unwrap_or(Json::Null))
    } else {
        Err(Diagnostic::from_json(&json))
    };
    Ok(Outcome {
        result,
        logs,
        warnings,
        truncated,
        metadata,
        suspended,
        pending,
    })
}

/// A `{"call_id":N,"path":"...","args":[...]}` pending call.
fn parse_pending(value: &Json) -> Option<PendingCall> {
    if value.is_null() {
        return None;
    }
    let object = value.as_object()?;
    Some(PendingCall {
        call_id: object.get("call_id").and_then(Json::as_u64)?,
        path: object
            .get("path")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_owned(),
        args: object.get("args").cloned().unwrap_or(Json::Null),
    })
}

/// A typed array's element kind's name.
fn elem_name(kind: u32) -> &'static str {
    match kind {
        ffi::ELEM_U8 => "Uint8Array",
        ffi::ELEM_U16 => "Uint16Array",
        ffi::ELEM_U32 => "Uint32Array",
        ffi::ELEM_I32 => "Int32Array",
        ffi::ELEM_F32 => "Float32Array",
        ffi::ELEM_F64 => "Float64Array",
        ffi::ELEM_ARRAY_BUFFER => "ArrayBuffer",
        ffi::ELEM_DATA_VIEW => "DataView",
        ffi::ELEM_I8 => "Int8Array",
        ffi::ELEM_U8C => "Uint8ClampedArray",
        ffi::ELEM_I16 => "Int16Array",
        ffi::ELEM_F16 => "Float16Array",
        ffi::ELEM_BIG_I64 => "BigInt64Array",
        ffi::ELEM_BIG_U64 => "BigUint64Array",
        _ => "Object",
    }
}

/// An element's width in bytes.
fn elem_width(kind: u32) -> usize {
    match kind {
        ffi::ELEM_U8 | ffi::ELEM_I8 | ffi::ELEM_U8C => 1,
        ffi::ELEM_U16 | ffi::ELEM_I16 | ffi::ELEM_F16 => 2,
        ffi::ELEM_U32 | ffi::ELEM_I32 | ffi::ELEM_F32 => 4,
        ffi::ELEM_F64 | ffi::ELEM_BIG_I64 | ffi::ELEM_BIG_U64 => 8,
        _ => 0,
    }
}

/// The element kind a name or a number names, when it names one.
fn elem_kind_of(value: &Json) -> Option<u32> {
    if let Some(number) = value.as_u64() {
        return u32::try_from(number)
            .ok()
            .filter(|kind| *kind <= ffi::ELEM_BIG_U64);
    }
    let name = value.as_str()?;
    let kind = match name {
        "Uint8Array" => ffi::ELEM_U8,
        "Uint16Array" => ffi::ELEM_U16,
        "Uint32Array" => ffi::ELEM_U32,
        "Int32Array" => ffi::ELEM_I32,
        "Float32Array" => ffi::ELEM_F32,
        "Float64Array" => ffi::ELEM_F64,
        "ArrayBuffer" => ffi::ELEM_ARRAY_BUFFER,
        "DataView" => ffi::ELEM_DATA_VIEW,
        "Int8Array" => ffi::ELEM_I8,
        "Uint8ClampedArray" => ffi::ELEM_U8C,
        "Int16Array" => ffi::ELEM_I16,
        "Float16Array" => ffi::ELEM_F16,
        "BigInt64Array" => ffi::ELEM_BIG_I64,
        "BigUint64Array" => ffi::ELEM_BIG_U64,
        _ => return None,
    };
    Some(kind)
}

/// A typed array a copy crosses as: `{"$typed": [<kind>, [<values>]]}` (or `"typed"`), as
/// `conformance/reference.rs`'s `describe` writes it.
fn typed_marker(map: &Map<String, Json>) -> Option<(u32, Vec<u8>)> {
    if map.len() != 1 {
        return None;
    }
    let (key, value) = map.iter().next()?;
    if key != "$typed" && key != "typed" {
        return None;
    }
    let pair = value.as_array()?;
    if pair.len() != 2 {
        return None;
    }
    let kind = elem_kind_of(&pair[0])?;
    let values = pair[1].as_array()?;
    let mut bytes = Vec::with_capacity(values.len() * elem_width(kind));
    for value in values {
        let number = value.as_f64()?;
        push_elem(&mut bytes, kind, number);
    }
    Some((kind, bytes))
}

/// A typed array as the numeric-keyed object its own `JSON.stringify` writes, or its byte list for
/// an ArrayBuffer and a DataView.
fn typed_json(kind: u32, bytes: &[u8]) -> Json {
    if kind == ffi::ELEM_ARRAY_BUFFER || kind == ffi::ELEM_DATA_VIEW {
        return Json::Array(bytes.iter().map(|byte| Json::from(*byte)).collect());
    }
    let width = elem_width(kind).max(1);
    let mut map = Map::new();
    let count = bytes.len() / width;
    for index in 0..count {
        let chunk = &bytes[index * width..(index + 1) * width];
        let number = read_elem(kind, chunk);
        map.insert(
            index.to_string(),
            match serde_json::Number::from_f64(number) {
                Some(number) => Json::Number(number),
                None => Json::Null,
            },
        );
    }
    Json::Object(map)
}

/// Reads one little-endian element.
fn read_elem(kind: u32, chunk: &[u8]) -> f64 {
    match kind {
        ffi::ELEM_F32 => f32::from_le_bytes(chunk.try_into().unwrap_or([0; 4])) as f64,
        ffi::ELEM_F64 => f64::from_le_bytes(chunk.try_into().unwrap_or([0; 8])),
        ffi::ELEM_I8 => chunk.first().map_or(0.0, |byte| *byte as i8 as f64),
        ffi::ELEM_U8 | ffi::ELEM_U8C => chunk.first().map_or(0.0, |byte| *byte as f64),
        ffi::ELEM_I16 => i16::from_le_bytes(chunk.try_into().unwrap_or([0; 2])) as f64,
        ffi::ELEM_U16 => u16::from_le_bytes(chunk.try_into().unwrap_or([0; 2])) as f64,
        ffi::ELEM_I32 => i32::from_le_bytes(chunk.try_into().unwrap_or([0; 4])) as f64,
        ffi::ELEM_U32 => u32::from_le_bytes(chunk.try_into().unwrap_or([0; 4])) as f64,
        _ => 0.0,
    }
}

/// Appends one little-endian element.
fn push_elem(bytes: &mut Vec<u8>, kind: u32, number: f64) {
    match kind {
        ffi::ELEM_F32 => bytes.extend_from_slice(&(number as f32).to_le_bytes()),
        ffi::ELEM_F64 => bytes.extend_from_slice(&number.to_le_bytes()),
        ffi::ELEM_I8 | ffi::ELEM_U8 | ffi::ELEM_U8C => bytes.push(number as i64 as u8),
        ffi::ELEM_I16 | ffi::ELEM_U16 | ffi::ELEM_F16 => {
            bytes.extend_from_slice(&(number as i64 as u16).to_le_bytes())
        }
        ffi::ELEM_I32 | ffi::ELEM_U32 => {
            bytes.extend_from_slice(&(number as i64 as u32).to_le_bytes())
        }
        ffi::ELEM_BIG_I64 | ffi::ELEM_BIG_U64 => {
            bytes.extend_from_slice(&(number as i64).to_le_bytes())
        }
        _ => {}
    }
}

/// A call's `PS_ERR_*` code, as an `Err`.
fn abi_result(code: i64) -> Result<(), String> {
    if code == 0 {
        Ok(())
    } else {
        Err(abi_message(code))
    }
}

/// What a `PS_ERR_*` code means.
fn abi_message(code: i64) -> String {
    match code {
        ffi::PS_ERR_HANDLE => "the runtime handle is invalid or closed".to_owned(),
        ffi::PS_ERR_BUSY => "the runtime is in use on another thread".to_owned(),
        ffi::PS_ERR_ARG => "an argument was refused".to_owned(),
        ffi::PS_ERR_STATE => "the runtime is not in a state this call allows".to_owned(),
        ffi::PS_ERR_OVERFLOW => "the output length does not fit in i64".to_owned(),
        other => format!("the runtime answered {other}"),
    }
}
