//! Parity tests for the Rust-over-C11-ABI embedder: every behavior the Blood library offers a host,
//! exercised through `psychoscript_blood::Runtime` and nothing else.

use psychoscript_blood::serde_json::{self, Value as Json, json};
use psychoscript_blood::{
    HostError, HostFunction, HostValue, Limits, Runtime, Session, Translate, TranslateFunctions,
    abi_version, from_bytes, reference_tools_namespace, to_bytes,
};

/// A successful outcome's value.
fn value(outcome: &psychoscript_blood::Outcome) -> Json {
    match &outcome.result {
        Ok(value) => value.clone(),
        Err(diagnostic) => panic!("the run failed: {diagnostic}"),
    }
}

/// A failed outcome's diagnostic.
fn error(outcome: &psychoscript_blood::Outcome) -> psychoscript_blood::Diagnostic {
    match &outcome.result {
        Ok(value) => panic!("the run succeeded with {value}"),
        Err(diagnostic) => diagnostic.clone(),
    }
}

/// JSON equality where numbers compare by value, so `3` equals `3.0`: an outcome's `Number(20.0)`
/// equals `json!(20)`'s `Number(20)`, as `conformance.rs`'s `same` does.
fn same(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Number(x), Json::Number(y)) => x.as_f64() == y.as_f64(),
        (Json::Array(x), Json::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y))
        }
        (Json::Object(x), Json::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|((kx, vx), (ky, vy))| kx == ky && same(vx, vy))
        }
        _ => a == b,
    }
}

/// Asserts two JSON values are the same in `same`'s sense, showing both when they are not.
#[track_caller]
fn assert_same(actual: &Json, expected: &Json) {
    assert!(
        same(actual, expected),
        "expected {expected}\n     got {actual}"
    );
}

fn tool_runtime() -> Runtime {
    Runtime::new().namespace("tools", reference_tools_namespace())
}

#[test]
fn abi_version_is_one() {
    assert_eq!(abi_version(), 1);
}

#[test]
fn sync_host_function() {
    let double = HostFunction::new(|args, _| {
        Ok(HostValue::from(
            args.first().and_then(HostValue::as_f64).unwrap_or(0.0) * 2.0,
        ))
    })
    .length(1);
    let runtime = Runtime::new().host_fn("double", double);
    assert_same(&value(&runtime.execute("return double(21)")), &json!(42.0));
    assert_same(
        &value(&runtime.execute("return [double(1), double(2), double(3)].join(\",\")")),
        &json!("2,4,6"),
    );
}

#[test]
fn async_host_function() {
    let greet = HostFunction::new_async(|args| async move {
        let name = args
            .first()
            .and_then(HostValue::as_str)
            .unwrap_or("world")
            .to_owned();
        Ok(HostValue::from(format!("hello {name}")))
    })
    .length(1);
    let runtime = Runtime::new().host_fn("greet", greet);
    assert_same(
        &value(&runtime.execute("return await greet(\"blood\")")),
        &json!("hello blood"),
    );
    assert_same(
        &value(&runtime.execute("return await greet().then((v) => v.toUpperCase())")),
        &json!("HELLO WORLD"),
    );
}

#[test]
fn async_host_function_failure_rejects() {
    let refuse = HostFunction::new_async(|_| async { Err(HostError::not_found("nothing to see")) });
    let runtime = Runtime::new().host_fn("refuse", refuse);
    let outcome =
        runtime.execute("try { await refuse() } catch (e) { return [e.name, e.message] }");
    assert_same(&value(&outcome), &json!(["Error", "nothing to see"]));
}

#[test]
fn durable_host_call_suspends_and_resumes() {
    let job = HostFunction::new(|_, _| Ok(HostValue::Null))
        .durable()
        .length(1);
    let runtime = Runtime::new().host_fn("job", job);
    let outcome =
        runtime.execute_resumable("const answer = await job({ n: 5 })\nreturn answer * 2");
    assert!(outcome.suspended, "the run should suspend: {outcome:?}");
    let pending = outcome.pending.expect("a pending call");
    assert!(pending.path.ends_with("job"), "path: {}", pending.path);
    assert_same(&pending.args, &json!([{ "n": 5 }]));
    let resumed = runtime.resume_call(pending.call_id, Ok(json!(10)));
    assert!(!resumed.suspended);
    assert_same(&value(&resumed), &json!(20.0));
    assert_eq!(runtime.pending_call(), None);
}

#[test]
fn durable_host_call_can_fail() {
    let job = HostFunction::new(|_, _| Ok(HostValue::Null)).durable();
    let runtime = Runtime::new().host_fn("job", job);
    let outcome = runtime.execute_resumable("return await job()");
    let pending = outcome.pending.expect("a pending call");
    let resumed = runtime.resume_call(
        pending.call_id,
        Err(HostError::not_found("no result today")),
    );
    let diagnostic = error(&resumed);
    assert_eq!(diagnostic.kind, "NotFound");
    assert!(diagnostic.message.contains("no result today"));
}

#[test]
fn zero_copy_typed_array_lending() {
    let digest = HostFunction::new(|_, lent| {
        let typed = lent.expect("a lent typed array");
        assert_eq!(typed.kind_name(), "Float32Array");
        assert_eq!(typed.len(), 3);
        assert_eq!(typed.byte_len(), 12);
        Ok(HostValue::from(
            typed.bytes.iter().map(|byte| *byte as u64).sum::<u64>() as f64,
        ))
    });
    let runtime = Runtime::new().host_fn("digest", digest);
    assert_same(
        &value(&runtime.execute("const v = new Float32Array([1, 2, 3])\nreturn digest(v)")),
        &json!(383.0),
    );

    let tools = tool_runtime();
    assert_same(
        &value(&tools.execute("const v = new Float32Array([1, 2, 3])\nreturn tools.upload(v)")),
        &json!(383.0),
    );
    assert_same(
        &value(&tools.execute("return tools.upload(new Uint8Array([1, 2, 3]))")),
        &json!(6.0),
    );
    assert_same(
        &value(&tools.execute("return tools.upload([1, 2, 3])")),
        &json!(383.0),
    );
}

#[test]
fn tools_namespace_matches_the_reference() {
    let runtime = tool_runtime();
    assert_same(
        &value(&runtime.execute("return [Object.keys(tools), Object.keys(tools.git)]")),
        &json!([["echo", "fail", "git", "upload"], ["status"]]),
    );
    assert_same(
        &value(&runtime.execute(
            "return [await tools.echo({ id: 7 }), await tools.echo(1), (await tools.git.status({})).branch]"
        )),
        &json!([7, null, "main"]),
    );
    assert_same(
        &value(&runtime.execute("return await tools.nope({}).catch((e) => [e.name, e.message])")),
        &json!(["Error", "No function at tools.nope."]),
    );
    assert_eq!(
        error(&runtime.execute("return await tools.fail({})")).kind,
        "HostFailure"
    );
}

#[test]
fn thrown_errors_carry_kind_message_and_location() {
    let runtime = Runtime::new();
    let outcome = runtime.execute("const x = 1\nthrow new Error(\"boom\")");
    let diagnostic = error(&outcome);
    assert_eq!(diagnostic.kind, "ExecutionFailure");
    assert!(
        diagnostic.message.contains("boom"),
        "{}",
        diagnostic.message
    );
    let (line, column) = diagnostic.location.expect("a located failure");
    assert_eq!(line, 2, "the throw is on line 2: {diagnostic}");
    assert!(column >= 1, "a 1-based column: {diagnostic}");

    let syntax = runtime.execute("return (");
    assert_eq!(error(&syntax).kind, "ParseError");
}

#[test]
fn max_steps_limit() {
    let runtime = Runtime::new().limits(Limits {
        max_steps: Some(1_000),
        ..Limits::default()
    });
    let diagnostic = error(&runtime.execute("let i = 0\nwhile (true) { i += 1 }"));
    assert_eq!(diagnostic.kind, "StepExceeded");
}

#[test]
fn timeout_limit() {
    let runtime = Runtime::new().limits(Limits {
        timeout_ms: Some(50),
        ..Limits::default()
    });
    let diagnostic = error(&runtime.execute("let i = 0\nwhile (true) { i += 1 }"));
    assert_eq!(diagnostic.kind, "TimeoutExceeded");
}

#[test]
fn slice_limit() {
    let runtime = Runtime::new().limits(Limits {
        slice_ms: Some(5),
        ..Limits::default()
    });
    let diagnostic =
        error(&runtime.execute("let i = 0\nwhile (i < 100000000) { i += 1 }\nreturn i"));
    assert_eq!(diagnostic.kind, "SliceExceeded");
}

#[test]
fn max_heap_limit() {
    let runtime = Runtime::new().limits(Limits {
        max_heap_bytes: Some(1 << 20),
        ..Limits::default()
    });
    let diagnostic = error(
        &runtime.execute("const kept = []\nwhile (true) { kept.push(new Array(1000).fill(0)) }"),
    );
    assert_eq!(diagnostic.kind, "MemoryLimitExceeded");
}

#[test]
fn max_value_depth_limit() {
    let runtime = Runtime::new().limits(Limits {
        max_value_depth: Some(4),
        ..Limits::default()
    });
    let diagnostic =
        error(&runtime.execute(
            "let nested = []\nfor (let i = 0; i < 20; i++) nested = [nested]\nreturn nested",
        ));
    assert_eq!(diagnostic.kind, "ExecutionFailure");
    assert!(
        diagnostic.message.contains("depth"),
        "message: {}",
        diagnostic.message
    );
}

#[test]
fn max_output_bytes_limit() {
    let runtime = Runtime::new().limits(Limits {
        max_output_bytes: Some(64),
        ..Limits::default()
    });
    let outcome =
        runtime.execute("for (let i = 0; i < 100; i++) console.log(\"x\".repeat(40))\nreturn 1");
    assert!(outcome.truncated, "the output should be truncated");
}

#[test]
fn max_source_bytes_limit() {
    let runtime = Runtime::new().limits(Limits {
        max_source_bytes: Some(16),
        ..Limits::default()
    });
    let diagnostic = error(&runtime.execute("return 1 + 1 + 1 + 1 + 1 + 1"));
    assert_eq!(diagnostic.kind, "ParseError");
    assert!(
        diagnostic.message.contains("larger"),
        "message: {}",
        diagnostic.message
    );
}

#[test]
fn gc_stress_and_weakmap_ephemerons() {
    let runtime = Runtime::new();
    let outcome = runtime.execute(
        "const wm = new WeakMap()\n\
         const key = {}\n\
         wm.set(key, { v: 7 })\n\
         let sink = 0\n\
         for (let i = 0; i < 20000; i++) {\n\
           const scratch = { i }\n\
           wm.set(scratch, i)\n\
           if (i % 2 === 0) sink += wm.get(key).v\n\
         }\n\
         return [sink, wm.has(key), wm.get(key).v]",
    );
    assert_same(&value(&outcome), &json!([70000, true, 7]));
    assert!(runtime.heap_bytes() > 0);
    let after = runtime.gc_collect();
    assert!(after > 0, "the heap should hold the live key");
}

#[test]
fn typed_arrays_dataview_arraybuffer_and_buffer() {
    let runtime = Runtime::new();
    let outcome = runtime.execute(
        "const buffer = new ArrayBuffer(8)\n\
         const view = new DataView(buffer)\n\
         view.setUint32(0, 0x01020304, true)\n\
         const bytes = new Uint8Array(buffer)\n\
         const f = new Float32Array([1.5, -2.5])\n\
         const b = Buffer.from([1, 2, 3])\n\
         return [view.getUint32(0, true), bytes[0], Array.from(bytes).join(\",\"), f[1], f.length, b.length]",
    );
    assert_same(
        &value(&outcome),
        &json!([16909060, 4, "4,3,2,1,0,0,0,0", -2.5, 2, 3]),
    );
}

#[test]
fn suspend_snapshot_resume_across_runtimes() {
    let job = HostFunction::new(|_, _| Ok(HostValue::Null)).durable();
    let runtime = Runtime::new().host_fn("job", job);
    let outcome = runtime.execute_resumable(
        "const first = await job({ step: 1 })\nconst second = await job({ step: 2 })\nreturn first + second",
    );
    assert!(outcome.suspended);
    let pending = outcome.pending.clone().expect("a pending call");
    let bytes = to_bytes(&runtime).expect("the suspended run saves");
    drop(runtime);

    let job = HostFunction::new(|_, _| Ok(HostValue::Null)).durable();
    let mut restored = Runtime::new().host_fn("job", job);
    from_bytes(&mut restored, &bytes).expect("the run restores");
    let pending_again = restored.pending_call().expect("the call is still pending");
    assert_eq!(pending_again.call_id, pending.call_id);
    assert_same(&pending_again.args, &pending.args);
    let first = restored.resume_call(pending.call_id, Ok(json!(4)));
    assert!(first.suspended, "the second call should suspend");
    let second = first.pending.expect("a second pending call");
    let finished = restored.resume_call(second.call_id, Ok(json!(6)));
    assert_same(&value(&finished), &json!(10.0));
}

#[test]
fn session_calls_and_modules() {
    let runtime = Runtime::new();
    let (session, outcome) =
        runtime.session("let n = 0\nreturn { inc: () => ++n, get: () => n, add: (a, b) => a + b }");
    assert!(outcome.result.is_ok(), "session start: {outcome:?}");
    assert_same(&value(&session.call("add", &json!([2, 3]))), &json!(5.0));
    assert_same(&value(&session.call("inc", &json!([]))), &json!(1.0));
    assert_same(&value(&session.call("inc", &json!([]))), &json!(2.0));
    assert_same(&value(&session.call("get", &json!([]))), &json!(2.0));
    let module = session.eval_module("module.ps", "const twice = 2 * 2\nreturn twice");
    assert!(module.result.is_ok(), "module: {module:?}");
    assert_same(&value(&session.call("get", &json!([]))), &json!(2.0));
}

#[test]
fn session_snapshot_roundtrip() {
    let runtime = Runtime::new();
    let (session, _) = runtime.session("let n = 0\nreturn { inc: () => ++n, get: () => n }");
    assert_same(&value(&session.call("inc", &json!([]))), &json!(1.0));
    assert_same(&value(&session.call("inc", &json!([]))), &json!(2.0));
    let bytes = session.to_bytes().expect("the session saves");
    drop(session);
    drop(runtime);
    let restored = Session::from_bytes(&bytes).expect("the session restores");
    assert_same(&value(&restored.call("get", &json!([]))), &json!(2.0));
    assert_same(&value(&restored.call("inc", &json!([]))), &json!(3.0));
}

#[test]
fn compiled_program_runs_repeatedly() {
    let runtime = Runtime::new();
    let program = runtime
        .compile("let s = 0\nfor (let i = 0; i < 10; i++) s += i\nreturn s")
        .expect("the program compiles");
    assert_same(&value(&runtime.execute_compiled(&program)), &json!(45.0));
    assert_same(&value(&runtime.execute_compiled(&program)), &json!(45.0));
    let broken = runtime.compile("return (");
    assert!(broken.is_err());
    assert_eq!(broken.err().unwrap().kind, "ParseError");
}

#[test]
fn bindings_install_globals() {
    let runtime = Runtime::new().bindings(json!({ "n": 2, "cfg": { "name": "demo" } }));
    assert_same(
        &value(&runtime.execute("return [n * 2, cfg.name.toUpperCase()]")),
        &json!([4, "DEMO"]),
    );
}

#[test]
fn translate_drops_functions() {
    let runtime = Runtime::new().translate(Translate {
        functions: TranslateFunctions::Drop,
        promises: Default::default(),
    });
    assert_same(
        &value(&runtime.execute("return { a: 1, f: () => 2 }")),
        &json!({ "a": 1 }),
    );
}

#[test]
fn four_threads_run_independently() {
    let handles: Vec<std::thread::JoinHandle<Json>> = (0..4)
        .map(|_| {
            std::thread::spawn(|| {
                let runtime = tool_runtime();
                let outcome = runtime.execute(
                    "let s = 0\nfor (let i = 0; i < 20000; i++) s += i\nreturn [s, await tools.echo({ id: 1 })]",
                );
                value(&outcome)
            })
        })
        .collect();
    for handle in handles {
        assert_same(
            &handle.join().expect("a thread panicked"),
            &json!([199990000, 1]),
        );
    }
}

#[test]
fn json_round_trip_and_order() {
    let runtime = Runtime::new();
    let outcome = runtime.execute("return { b: 1, a: [true, null, \"x\"], c: { d: 1.5 } }");
    let value = value(&outcome);
    let text = serde_json::to_string(&value).unwrap();
    assert_eq_keys(&text);
    assert_same(
        &value,
        &json!({ "b": 1, "a": [true, null, "x"], "c": { "d": 1.5 } }),
    );
}

/// Object keys keep the program's order, not serde_json's sorted order.
fn assert_eq_keys(text: &str) {
    assert_eq!(text, r#"{"b":1,"a":[true,null,"x"],"c":{"d":1.5}}"#);
}

#[test]
fn host_value_conversions() {
    let object = HostValue::object([
        ("n", HostValue::from(1.5)),
        ("s", HostValue::from("x")),
        ("b", HostValue::Bool(true)),
        ("a", HostValue::array([HostValue::Null])),
    ]);
    assert_same(
        &object.to_json(),
        &json!({ "n": 1.5, "s": "x", "b": true, "a": [null] }),
    );
    let typed = HostValue::TypedBytes {
        elem_kind: psychoscript_blood::ffi::ELEM_F32,
        bytes: vec![0, 0, 128, 63],
    };
    assert_same(&typed.to_json(), &json!({ "0": 1.0 }));
    assert_eq!(
        HostValue::from_json(&json!({ "$typed": ["Float32Array", [1, 2]] })),
        HostValue::TypedBytes {
            elem_kind: psychoscript_blood::ffi::ELEM_F32,
            bytes: vec![0, 0, 128, 63, 0, 0, 0, 64],
        }
    );
}

// ---------------------------------------------------------------------------
// Stage 2 Adversarial Security & DoS Regression Tests
// ---------------------------------------------------------------------------

fn fnv1a_u64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn wrap_psb1_snapshot(payload_json: &str) -> Vec<u8> {
    let payload = payload_json.as_bytes();
    let mut out = Vec::with_capacity(16 + payload.len());
    out.extend_from_slice(b"PSB1");
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&fnv1a_u64(payload).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

#[test]
fn panicking_host_callback_is_caught_safely() {
    let rt = Runtime::new().host_fn(
        "boom",
        HostFunction::new(|_args, _lent| -> Result<HostValue, HostError> {
            panic!("intentional host panic");
        }),
    );
    let out = rt.execute("return boom();");
    let err = out
        .result
        .expect_err("panicking host callback must return error, not abort");
    assert_eq!(err.kind, "ExecutionFailure");
    assert!(
        err.message.contains("panicked") || err.message.contains("intentional host panic"),
        "unexpected error message: {}",
        err.message
    );
}

#[test]
fn empty_uint8array_lends_as_some_empty_slice() {
    let seen = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen_flag = seen.clone();
    let rt = Runtime::new().host_fn(
        "inspect_empty",
        HostFunction::new(move |_args, lent| {
            let typed = lent.ok_or_else(|| HostError::new("TypeError", "expected lent slice"))?;
            assert_eq!(typed.elem_kind, 0);
            assert!(typed.bytes.is_empty());
            seen_flag.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(HostValue::Number(typed.bytes.len() as f64))
        }),
    );
    let out = rt.execute("return inspect_empty(new Uint8Array(0));");
    assert_same(&out.result.unwrap(), &json!(0));
    assert!(seen.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn hostile_snapshots_are_rejected_without_trapping() {
    // Take a real snapshot first to get valid baseline fields (builtin_watermark, str_base, source).
    let (session, start) = Runtime::new().session("let n = 1; return { get() { return n; } }");
    assert!(start.result.is_ok());
    let valid_bytes = session.to_bytes().expect("valid snapshot");
    let payload_str = std::str::from_utf8(&valid_bytes[16..]).expect("utf8 payload");

    // 1. Huge arena object id (OOM/hang vector)
    let huge_id = payload_str.replacen(
        "\"user_objs\":[",
        "\"user_objs\":[{\"id\":1099511627776,\"proto\":-1,\"flags\":0,\"kind\":0,\"alive\":true,\"props\":[]},",
        1,
    );
    assert!(
        Runtime::new()
            .from_bytes(&wrap_psb1_snapshot(&huge_id))
            .is_err()
    );

    // 2. Overflowing next_call_id (u64::MAX)
    let mut v: Json = serde_json::from_str(payload_str).unwrap();
    if let Some(obj) = v.as_object_mut() {
        obj.insert("next_call_id".to_owned(), json!(u64::MAX));
    }
    let bad_cid = wrap_psb1_snapshot(&serde_json::to_string(&v).unwrap());
    assert!(Runtime::new().from_bytes(&bad_cid).is_err());

    // 3. OOB TypedViewObj pointing at non-existent storage
    let oob_tv = payload_str.replacen(
        "\"user_objs\":[",
        "\"user_objs\":[{\"id\":9999,\"proto\":-1,\"flags\":0,\"kind\":14,\"alive\":true,\"props\":[],\"store_id\":999999,\"byte_offset\":0,\"byte_len\":64,\"elem_len\":16,\"elem_kind\":4,\"buffer_obj\":-1},",
        1,
    );
    assert!(
        Runtime::new()
            .from_bytes(&wrap_psb1_snapshot(&oob_tv))
            .is_err()
    );

    // 4. Cyclic prototype chain
    let cyclic = payload_str.replacen(
        "\"user_objs\":[",
        "\"user_objs\":[{\"id\":9001,\"proto\":9002,\"flags\":0,\"kind\":0,\"alive\":true,\"props\":[]},{\"id\":9002,\"proto\":9001,\"flags\":0,\"kind\":0,\"alive\":true,\"props\":[]},",
        1,
    );
    assert!(
        Runtime::new()
            .from_bytes(&wrap_psb1_snapshot(&cyclic))
            .is_err()
    );
}

#[test]
fn hostile_parser_and_compiler_dos_return_diagnostics() {
    let rt = Runtime::new();

    // Deeply nested array pattern: var [[[[...]]]] = 1
    let deep_pat = format!("var {}x{} = 1;", "[".repeat(400), "]".repeat(400));
    assert!(rt.execute(&deep_pat).result.is_err());

    // Deeply nested right-associative **
    let deep_pow = format!("return {}1;", "1**".repeat(400));
    assert!(rt.execute(&deep_pow).result.is_err());

    // Deeply chained `new new ...`
    let deep_new = format!("return {}Object();", "new ".repeat(400));
    assert!(rt.execute(&deep_new).result.is_err());

    // Deeply nested ternary `a?1:a?1:...`
    let deep_cond = format!("return {}0;", "true?1:".repeat(400));
    assert!(rt.execute(&deep_cond).result.is_err());

    // Exponential try/finally bytecode blowup (22 nested try/finally)
    let mut try_fin = String::from("let x = 0;");
    for _ in 0..22 {
        try_fin.push_str("try { ");
    }
    try_fin.push_str("x = 1;");
    for _ in 0..22 {
        try_fin.push_str(" } finally { x++; }");
    }
    try_fin.push_str("return x;");
    let _ = rt.execute(&try_fin); // must finish quickly with diagnostic or value, never OOM!

    // Deep member spine `a.a.a...`
    let deep_member = format!("let a = {{}}; return a{};", ".a".repeat(600));
    assert!(rt.execute(&deep_member).result.is_err());

    // Deep `Function.prototype.bind` chain (5000 links -> RangeError, never SIGSEGV!)
    let deep_bind = r#"
        let f = (x) => x + 1;
        for (let i = 0; i < 4200; i++) { f = f.bind(null); }
        try { f(1); return "no-throw"; } catch (e) { return e.name; }
    "#;
    let out = rt.execute(deep_bind);
    assert_same(&out.result.unwrap(), &json!("RangeError"));
}

#[test]
fn hostile_buffer_array_integrity_and_redos_do_not_trap() {
    let rt = Runtime::new();

    // Buffer.write oversize length clamped safely
    let w = rt.execute(
        "const b = Buffer.alloc(4); return [b.write('A'.repeat(100), 0, 100), b.toString('utf8')];",
    );
    assert_same(&w.result.unwrap(), &json!([4, "AAAA"]));

    // Buffer.readUInt8(2e19) throws RangeError instead of trapping
    let r = rt.execute(
        "try { Buffer.alloc(8).readUInt8(2e19); return 'no'; } catch (e) { return e.name; }",
    );
    assert_same(&r.result.unwrap(), &json!("RangeError"));

    // Buffer.toString with start > end returns "" safely
    let s = rt.execute("return Buffer.from('hello').toString('utf8', 5, 2);");
    assert_same(&s.result.unwrap(), &json!(""));

    // Frozen Object.defineProperty throws TypeError
    let f = rt.execute("const o = Object.freeze({ a: 1 }); try { Object.defineProperty(o, 'b', { value: 2 }); return 'no'; } catch (e) { return e.name; }");
    assert_same(&f.result.unwrap(), &json!("TypeError"));

    // Array.prototype.fill shrinking via valueOf does not trap OOB
    let af = rt.execute("const a = [1, 2, 3, 4, 5]; a.fill(9, { valueOf() { a.length = 1; return 0; } }, 5); return a.length;");
    assert_same(&af.result.unwrap(), &json!(1));

    // ReDoS catastrophic backtracking hits cumulative budget and throws catchable RangeError!
    let re = rt.execute(
        "try { /(a+)+$/.test('a'.repeat(30) + '!'); return 'no'; } catch (e) { return e.name; }",
    );
    assert_same(&re.result.unwrap(), &json!("RangeError"));
}

#[test]
fn failed_session_stays_poisoned_and_refuses_snapshot() {
    let (session, start) = Runtime::new()
        .limits(Limits {
            max_steps: Some(500),
            ..Limits::default()
        })
        .session("return { spin() { while (true) {} }, ok() { return 42; } }");
    assert!(start.result.is_ok());

    let killed = session.call("spin", &json!([]));
    let err1 = killed.result.expect_err("spin must hit StepExceeded");
    assert_eq!(err1.kind, "StepExceeded");

    // Subsequent call on the same session must stay permanently failed!
    let after = session.call("ok", &json!([]));
    let err2 = after.result.expect_err("failed session must stay failed");
    assert_eq!(err2.kind, "StepExceeded");

    // Snapshotting a failed session must be refused!
    assert!(session.to_bytes().is_err());
}
