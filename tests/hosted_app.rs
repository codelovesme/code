// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! A program holding *other programs* in memory: linking them while it runs,
//! talking to each one separately, and stopping them so their memory comes
//! back.
//!
//! The guest here is an ordinary application. Nothing in its source says it
//! is a guest, and the same file is built twice — once as a `.so` a host
//! links, once as a program that runs on its own — so "hosting changed
//! nothing about it" is a comparison rather than a claim.
//!
//! `tests/runtime_link_basic.code` and `tests/runtime_link_failures.code`
//! cover the statement itself against hand-written modules, in both output
//! modes, and are the cheaper place to add a case. What needs a Rust test is
//! only what needs a *build*: a guest compiled from `.code`, and the leak
//! check that proves stopping it gave the memory back.

#![cfg(all(feature = "llvm", feature = "native-modules"))]

#[path = "support/modules.rs"]
mod modules;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// An application that owns heap blocks — `greeting` and `history` both do,
/// and that is the point rather than decoration. A guest whose whole world
/// is literals owns nothing, so releasing it would prove nothing: the leak
/// check below can only see blocks that were really allocated.
const GUEST_SOURCE: &str = r#"greeting = "hello " + ""
history = [1, 2, 3]
name = "gu" + "est"

Ping { who ∈ String } =>
    return Pong { text = greeting + who, seen = history }
"#;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-hosted-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    dir
}

fn build(dir: &Path, name: &str, source: &str, target: code::BuildTarget, out: &str) -> PathBuf {
    let path = dir.join(format!("{name}.code"));
    fs::write(&path, source).expect("write source");
    let artifact = dir.join(out);
    code::compile_file(&path, target, &artifact, false)
        .unwrap_or_else(|e| panic!("build {name} for {target:?}: {e}"));
    artifact
}

/// Builds one real module and puts it where a guest can `link` it.
///
/// Built here rather than taken from `tests/native_modules/`, because what is
/// there is put there by `run_language_tests.rs` — a different test binary,
/// which may not have run yet. Depending on it made these tests pass locally
/// (where an earlier full run had left the files behind) and fail on CI,
/// where the two suites start together. `cargo`'s own lock serialises the
/// overlapping builds.
fn module(stem: &str, dest: &Path) {
    let built = modules::build_so(stem);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).expect("create module directory");
    }
    modules::place(&built, dest)
        .unwrap_or_else(|e| panic!("cannot copy {} to {}: {e}", built.display(), dest.display()));
}

fn stderr_of(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Runs `dir/main.code` both ways with the leak check on, and requires both
/// to succeed. The program asserts for itself, so success is the whole
/// result — and running it in both modes is what keeps the two backends'
/// answers from drifting apart. Unchecked, as `compile_file` below is: one of
/// them asks for a handler that is not there, to see null.
fn run_both_ways(dir: &Path, what: &str) {
    let interpreted = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("run")
        .arg("--no-check")
        .arg("main.code")
        .current_dir(dir)
        .env("CODE_CHECK_LEAKS", "1")
        .output()
        .expect("spawn code run");
    assert!(
        interpreted.status.success(),
        "interpreted: {what}\n{}",
        stderr_of(&interpreted)
    );

    let exe = dir.join("main");
    code::compile_file(&dir.join("main.code"), code::BuildTarget::Exe, &exe, false)
        .expect("compile the host");
    let compiled = Command::new(&exe)
        .current_dir(dir)
        .env("CODE_CHECK_LEAKS", "1")
        .output()
        .expect("run the compiled host");
    assert!(
        compiled.status.success(),
        "compiled: {what}\n{}",
        stderr_of(&compiled)
    );
}

/// The same application, hosted and standalone, answers the same thing.
///
/// This is the constraint the whole design exists to meet: an application
/// must not have to know where it is running. The standalone half runs the
/// guest's own source as a program that asks itself; the hosted half never
/// touches that source again, only the `.so` built from it.
#[test]
fn a_guest_answers_the_same_hosted_or_alone() {
    let dir = temp_dir("same");
    build(
        &dir,
        "guest",
        GUEST_SOURCE,
        code::BuildTarget::Shared,
        "guest.so",
    );

    // Standalone: the guest's own source, plus the question, run as one
    // ordinary program.
    let alone = dir.join("alone.code");
    fs::write(
        &alone,
        format!("{GUEST_SOURCE}\nsend Ping {{ who = \"world\" }} to this get r\nassert r.text = \"hello world\"\nassert r.seen = [1, 2, 3]\n"),
    )
    .expect("write standalone");
    let out = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("run")
        .arg("alone.code")
        .current_dir(&dir)
        .output()
        .expect("spawn code run");
    assert!(
        out.status.success(),
        "the guest does not pass its own test standalone:\n{}",
        stderr_of(&out)
    );

    // Hosted: the same expectations, asked through a host that linked the
    // `.so` while it was running.
    fs::write(
        dir.join("main.code"),
        r#"Ask { path ∈ String } =>
    link path as app
    send Ping { who = "world" } to app get r
    unlink app
    return r

send Ask { path = "guest.so" } to this get r
assert r.text = "hello world"
assert r.seen = [1, 2, 3]
"#,
    )
    .expect("write host");
    run_both_ways(
        &dir,
        "a hosted guest answered differently than it does alone",
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Stopping an application gives its memory back.
///
/// `CODE_CHECK_LEAKS=1` is what makes this a check. A guest carries its own
/// copy of the runtime with its own block counter, and `unlink` runs the
/// guest's release point — which ends in the guest's *own* `code_check_leaks`
/// — before unloading it. So a guest that still owned anything would end the
/// run right there, naming the blocks. Both output modes, because the two
/// backends reach that release point by different routes.
#[test]
fn stopping_a_guest_reclaims_its_memory() {
    let dir = temp_dir("memory");
    build(
        &dir,
        "guest",
        GUEST_SOURCE,
        code::BuildTarget::Shared,
        "guest.so",
    );
    fs::write(
        dir.join("main.code"),
        r#"| Started and stopped repeatedly: if stopping leaked, doing it many
| times is where it would show.
Cycle { path ∈ String } =>
    link path as app
    send Ping { who = "x" } to app get r
    unlink app
    return r

loop i over [1, 2, 3, 4, 5]
    send Cycle { path = "guest.so" } to this get r
    assert r.text = "hello x"
"#,
    )
    .expect("write host");
    run_both_ways(&dir, "a stopped guest did not give its memory back");

    let _ = fs::remove_dir_all(&dir);
}

/// Two applications at once, each its own address, each stopped on its own.
///
/// Two *files*, deliberately: the dynamic loader hands back the same mapping
/// for a path already open, so linking one file twice is one module under
/// two names (which `tests/runtime_link_basic.code` covers). Separate guests
/// are separate modules, and this is where "the host talks to each one
/// separately" is actually tested.
#[test]
fn two_guests_are_held_and_stopped_independently() {
    let dir = temp_dir("two");
    build(
        &dir,
        "guest_a",
        GUEST_SOURCE,
        code::BuildTarget::Shared,
        "a.so",
    );
    build(
        &dir,
        "guest_b",
        GUEST_SOURCE,
        code::BuildTarget::Shared,
        "b.so",
    );
    fs::write(
        dir.join("main.code"),
        r#"a = null
b = null

Start { } =>
    link "a.so" as one
    a = one
    link "b.so" as two
    b = two
    return Started { }

AskA { who ∈ String } =>
    send Ping { who = who } to a get r
    return r

AskB { who ∈ String } =>
    send Ping { who = who } to b get r
    return r

StopA { } =>
    unlink a
    return Stopped { }

send Start { } to this get s
assert s._class = "Started"

send AskA { who = "one" } to this get ra
assert ra.text = "hello one"
send AskB { who = "two" } to this get rb
assert rb.text = "hello two"

| Separate files, so separate modules: the two addresses are not equal.
assert not a = b

send StopA { } to this get stopped
assert stopped._class = "Stopped"

| Stopping one leaves the other exactly as it was.
send AskB { who = "still" } to this get alive
assert alive.text = "hello still"

| And the stopped one is stopped.
send AskA { who = "gone" } to this get after
assert after ∈ Exception
"#,
    )
    .expect("write host");
    run_both_ways(&dir, "two guests did not stay independent");

    let _ = fs::remove_dir_all(&dir);
}

/// A guest left running when the host ends still reaches its release point.
///
/// The host never says `unlink`. Under `CODE_CHECK_LEAKS=1` the guest's own
/// counter is checked from inside that release point, so if the end-of-program
/// sweep skipped it the run would fail here — which is exactly what it did
/// before the sweep existed.
#[test]
fn a_guest_still_linked_at_exit_is_released_anyway() {
    let dir = temp_dir("exit");
    build(
        &dir,
        "guest",
        GUEST_SOURCE,
        code::BuildTarget::Shared,
        "guest.so",
    );
    fs::write(
        dir.join("main.code"),
        r#"app = null

Start { } =>
    link "guest.so" as a
    app = a
    return Started { }

send Start { } to this get s
assert s._class = "Started"
send Ping { who = "x" } to app get r
assert r.text = "hello x"
"#,
    )
    .expect("write host");
    run_both_ways(&dir, "a guest still linked at exit was never released");

    let _ = fs::remove_dir_all(&dir);
}

/// A guest gets the *host's* modules, not its own.
///
/// This is the constraint the whole design exists for. The guest links an
/// module by name and uses it, exactly as it would running alone — and
/// what it reaches is whatever the host chose to put there. The numbers are
/// picked so the two are impossible to confuse: the real module doubles, the
/// host's stand-in multiplies by ten.
#[test]
fn a_guest_reaches_the_hosts_modules_not_its_own() {
    let dir = temp_dir("offer");
    module("test_math", &dir.join("native_modules/test_math.so"));

    const GUEST: &str = r#"link "native_modules/test_math.so" as m

Work { value ∈ Number } =>
    send Double { value = value } to m get d
    return Done { value = d.value }
"#;
    build(&dir, "guest", GUEST, code::BuildTarget::Shared, "guest.so");

    // Alone, the guest reaches the real module: 3 doubled is 6.
    fs::write(
        dir.join("alone.code"),
        format!("{GUEST}\nsend Work {{ value = 3 }} to this get r\nassert r.value = 6\n"),
    )
    .expect("write standalone");
    let out = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("run")
        .arg("alone.code")
        .current_dir(&dir)
        .output()
        .expect("spawn code run");
    assert!(
        out.status.success(),
        "the guest does not reach the real module when alone:\n{}",
        stderr_of(&out)
    );

    // Hosted, the same source reaches the host's stand-in instead: 3 becomes
    // 30. The guest's own line is unchanged and it never learns the
    // difference.
    fs::write(
        dir.join("main.code"),
        r#"Offer { app ∈ String, name ∈ String } =>
    if name = "test_math",  return Offered { }
    return Denied { }

Module { app ∈ String, name ∈ String, particle ∈ Particle } =>
    if particle._class = "Double",  return DoubleResult { value = particle.value * 10 }
    return Denied { }

Run { } =>
    link "./guest.so" as app
    send Work { value = 3 } to app get r
    unlink app
    return r

send Run { } to this get r
assert r.value = 30
"#,
    )
    .expect("write host");
    run_both_ways(
        &dir,
        "a hosted guest reached its own module, not the host's",
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A host that refuses a module survives refusing it.
///
/// The obvious reading of "strict" would be to fail the guest's `link`. That
/// cannot be it: a guest's top-level `link` failing ends the guest, and a
/// fatal error inside a module ends the process it was loaded into — so a
/// host would be killed by its own policy, by a guest it deliberately said no
/// to. Measured, before this behaved otherwise.
///
/// So a refused module is one that refuses. The guest links it and finds
/// out on first use, the way it would find out about an unreachable network.
#[test]
fn a_refused_module_refuses_rather_than_ending_the_host() {
    let dir = temp_dir("refused");
    module("test_math", &dir.join("native_modules/test_math.so"));

    build(
        &dir,
        "guest",
        r#"link "native_modules/test_math.so" as m

Work { value ∈ Number } =>
    send Double { value = value } to m get d
    if d ∈ Exception, return Done { answer = "Exception", message = d.message }
    return Done { answer = d._class, message = null }
"#,
        code::BuildTarget::Shared,
        "guest.so",
    );
    fs::write(
        dir.join("main.code"),
        r#"| Offers nothing at all.
Offer { app ∈ String, name ∈ String } =>
    return Denied { }

Run { } =>
    link "./guest.so" as app
    send Work { value = 3 } to app get r
    unlink app
    return r

| The host is still here to ask, which is the point.
send Run { } to this get r
assert r._class = "Done"
assert r.answer = "Exception"
assert r.message = "module 'test_math' is not offered by the host"
"#,
    )
    .expect("write host");
    run_both_ways(&dir, "a refused module did not refuse cleanly");

    let _ = fs::remove_dir_all(&dir);
}

/// A host may answer differently for different guests, and one guest stopped
/// does not disturb the next one started.
///
/// The `app` field is what makes the first half possible: it says which guest
/// is asking, so telling them apart needs no machinery beyond an `if`. The
/// second half is the case that took longest to get right — a guest opened
/// after another was stopped used to inherit the stopped one's world, because
/// a field added to the module handle was left uninitialised on one of its
/// three construction paths.
#[test]
fn a_host_may_offer_one_guest_what_it_denies_another() {
    let dir = temp_dir("perguest");
    module("test_math", &dir.join("native_modules/test_math.so"));

    const ASKS: &str = r#"link "native_modules/test_math.so" as m

Work { value ∈ Number } =>
    send Double { value = value } to m get d
    if d ∈ Exception, return Done { answer = "Exception" }
    return Done { answer = d._class }
"#;
    build(
        &dir,
        "trusted",
        ASKS,
        code::BuildTarget::Shared,
        "trusted.so",
    );
    build(&dir, "other", ASKS, code::BuildTarget::Shared, "other.so");

    fs::write(
        dir.join("main.code"),
        r#"Offer { app ∈ String, name ∈ String } =>
    if app = "./trusted.so",  return Offered { }
    return Denied { }

Module { app ∈ String, name ∈ String, particle ∈ Particle } =>
    return DoubleResult { value = 1 }

Ask { path ∈ String } =>
    link path as a
    send Work { value = 3 } to a get r
    unlink a
    return r

send Ask { path = "./trusted.so" } to this get yes
assert yes.answer = "DoubleResult"

| Started after the first was stopped, and answered for itself.
send Ask { path = "./other.so" } to this get no
assert no.answer = "Exception"
"#,
    )
    .expect("write host");
    run_both_ways(&dir, "the host could not tell its guests apart");

    let _ = fs::remove_dir_all(&dir);
}

/// The name a host matches on is the module's, not the file's.
///
/// A guest is compiled against whatever path its module resolver produced,
/// and in a real project that is a versioned, platform-suffixed asset deep
/// under `.code/modules/`. A host handler saying `if name = "test_math"` has
/// to keep working across all of it — otherwise every host would be matching
/// on someone else's deployment layout.
///
/// Found by hosting a real application: it asked for
/// `net_server-linux-x86_64` and was refused by a host that offers
/// `net_server`.
#[test]
fn a_host_sees_an_module_by_name_whatever_path_the_guest_carries() {
    let dir = temp_dir("naming");
    let nested = dir.join(".code/modules/test_math/9.9.9");
    module("test_math", &nested.join("test_math-linux-x86_64.so"));

    build(
        &dir,
        "guest",
        r#"link ".code/modules/test_math/9.9.9/test_math-linux-x86_64.so" as m

Work { value ∈ Number } =>
    send Double { value = value } to m get d
    return Done { value = d.value }
"#,
        code::BuildTarget::Shared,
        "guest.so",
    );
    fs::write(
        dir.join("main.code"),
        r#"| Matches the plain name, and never sees the version or the platform.
Offer { app ∈ String, name ∈ String } =>
    if name = "test_math",  return Offered { }
    return Denied { }

Module { app ∈ String, name ∈ String, particle ∈ Particle } =>
    if name = "test_math",  return DoubleResult { value = particle.value * 10 }
    return Denied { }

Run { } =>
    link "./guest.so" as app
    send Work { value = 3 } to app get r
    unlink app
    return r

send Run { } to this get r
assert r.value = 30
"#,
    )
    .expect("write host");
    run_both_ways(&dir, "the host did not recognise the module by name");

    let _ = fs::remove_dir_all(&dir);
}

/// A guest owns its own modules, and hears what they say.
///
/// Two things at once, and they are the same thing. The host installs itself
/// on every guest, but a host with no `Offer` handler furnishes nothing — so
/// the guest opens its own module, its own file, its own settings, just as
/// it would running alone.
///
/// And then it hears it. A module may speak without being asked, into a
/// queue that a *program's* loop empties — but a guest is a library whose
/// stream ran once and returned, so nothing of its own would ever empty it.
/// Its pushes ring the host's bell instead, and the host's own drain hands
/// the guest its turn. One loop, no polling, and nothing at all while
/// everyone is idle.
///
/// A refused port is the cheapest way to make a module speak: no network
/// is needed, and `http_client` reports the refusal as an `Exception` it
/// pushes rather than as the answer it returns.
#[test]
fn a_guest_owns_its_modules_and_hears_them() {
    let dir = temp_dir("owned");
    module("http_client", &dir.join("native_modules/http_client.so"));

    build(
        &dir,
        "guest",
        r#"link "native_modules/http_client.so" as web

heard = false

Work { } =>
    send Get { url = "http://127.0.0.1:1/" } to web get r
    return Done { ok = r.ok }

Heard { } =>
    return Answer { heard = heard }

Exception { source ∈ String ∪ Null, message ∈ String, … } =>
    heard = true
    return Noted
"#,
        code::BuildTarget::Shared,
        "guest.so",
    );
    fs::write(
        dir.join("main.code"),
        r#"| A host that offers nothing: no `Offer` handler at all, so the guest
| below opens its own module rather than being furnished one.
app = null

Start { } =>
    link "./guest.so" as a
    app = a
    return Started { }

Work { } =>
    send Work { } to app get done
    return done

Ask { } =>
    send Heard { } to app get a
    return a

send Start { } to this get s
assert s._class = "Started"

| Its own module answered — a refused connection, not a refusal to lend.
send Work { } to this get done
assert not done.ok

| And between these two statements this program drained, guests included.
send Ask { } to this get answer
assert answer.heard
"#,
    )
    .expect("write host");
    run_both_ways(&dir, "a guest did not own or did not hear its own module");

    let _ = fs::remove_dir_all(&dir);
}

/// An application that is still working cannot be unloaded, and says so.
///
/// Unmapping code a thread is running in is not a risk to weigh, it is a
/// crash. So `unlink` asks first — and the question is `code_abi.h` item 8,
/// the same one that keeps a program alive past its last statement, asked of
/// a held application rather than of a module. Its answer is computed
/// from the modules it holds, exactly as a program computes its own.
///
/// It refuses rather than skipping silently, and that matters: told nothing,
/// a host would mark something stopped that is still answering on its own
/// port.
///
/// Then the other half. Only the application knows what it opened, so it is
/// told to close and does it itself — the host never touches a module it
/// did not lend. `Stop` answers only after the accepting thread has turned
/// its own answer to no, so the host can unload immediately after `Closing`
/// returns instead of racing the thread it was told had stopped.
#[test]
fn an_application_that_is_still_working_is_not_unloaded() {
    let dir = temp_dir("working");
    module("net_server", &dir.join("native_modules/net_server.so"));

    build(
        &dir,
        "guest",
        r#"| An application that owns a real door, and knows how to shut it.
link "native_modules/net_server.so" as door

Impulse { particle ∈ Particle, … } =>
    return Pong { }

Wake { } =>
    return Awake { }

| What a host says when it is stopping this application. Only this
| application knows what it opened, so only it can close it.
Closing { } =>
    send Stop { } to door get s
    return Closed { ok = s.ok }

send Config { port = 0 } to door get c
send Listen { } to door get l
assert l.ok
"#,
        code::BuildTarget::Shared,
        "guest.so",
    );
    fs::write(
        dir.join("main.code"),
        r#"app = null

Start { } =>
    link "./guest.so" as a
    app = a
    send Wake { } to a
    return Started { }

TryStop { } =>
    unlink app
    return Stopped { }

Close { } =>
    send Closing { } to app get c
    return c

send Start { } to this get s
assert s._class = "Started"

| Its door is open, so unloading it is refused — and answered, not ignored.
send TryStop { } to this get refused
assert refused ∈ Exception

| Told to close, it closes what it opened.
send Close { } to this get closed
assert closed.ok

| Its answer means stopped, so it is unloadable on the next statement.
send TryStop { } to this get done
assert done._class = "Stopped"
"#,
    )
    .expect("write host");
    run_both_ways(
        &dir,
        "an application was unloaded while still working, or never became stoppable",
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A stopped application starts again, and comes back new.
///
/// Stopping is release *and* unload: everything it owned is freed and its
/// code is unmapped. So starting it again is not resuming anything — it is a
/// fresh instance from the same file, counting from the beginning.
///
/// That it works at all is the per-link image: each `link` loads from its own
/// copy in memory, so a second one is a genuinely different object to the
/// loader and runs its own top level. Before that, a released library linked
/// again did not initialise, and went on using what the release had just
/// freed.
///
/// The counter is the whole test. Survived state would show up as a count
/// that kept climbing; a fresh instance counts from one.
#[test]
fn a_stopped_application_starts_again_and_comes_back_new() {
    let dir = temp_dir("restart");
    build(
        &dir,
        "guest",
        r#"| State of its own, so a restart can be told from a survival.
seen = 0
greeting = "hello " + ""

Work { } =>
    seen = seen + 1
    return Done { seen = seen, greeting = greeting }
"#,
        code::BuildTarget::Shared,
        "guest.so",
    );
    fs::write(
        dir.join("main.code"),
        r#"app = null

Start { } =>
    link "./guest.so" as a
    app = a
    return Started { }

Ask { } =>
    send Work { } to app get r
    return r

Stop { } =>
    unlink app
    return Stopped { }

send Start { } to this
send Ask { } to this
send Ask { } to this get twice
assert twice.seen = 2

send Stop { } to this get s
assert s._class = "Stopped"

| Same file, started again — and it must come back from the beginning.
send Start { } to this
send Ask { } to this get again
assert again.seen = 1
assert again.greeting = "hello "

| And it is still a working application, not a husk.
send Ask { } to this get more
assert more.seen = 2
"#,
    )
    .expect("write host");
    run_both_ways(
        &dir,
        "a stopped application did not start again, or came back carrying state",
    );

    let _ = fs::remove_dir_all(&dir);
}

/// An application can ask which kind of build it is, and pick its door from
/// the answer.
///
/// Not a question about hosting — a `--target shared` build says yes whoever
/// links it — but it is what makes one source hostable. A door of your own
/// leaves a thread running past the release point, and a module with such a
/// thread can never be unloaded. Two builds would solve that and break the
/// rule the rest of this file defends; `Linked` makes it one build instead.
///
/// The guest below asks and *records* the answer rather than acting on it, so
/// the test can read back what it was told. Built as a program it must say no
/// in both output modes; the same source built `--target shared` must say
/// yes.
#[test]
fn an_application_can_ask_which_kind_of_build_it_is() {
    let dir = temp_dir("hosted");

    // The question, asked at the top level — before any handler runs, which
    // is where an application would really ask it, on its way to choosing a
    // door.
    const ASKS: &str = r#"send Linked to core get where
door = "net_server"
if where.value,  door = "membrane"

Where { } =>
    return Answer { held = where.value, door = door }
"#;

    build(&dir, "guest", ASKS, code::BuildTarget::Shared, "guest.so");

    // Alone: no, and it reaches for a real port.
    let alone = dir.join("alone.code");
    fs::write(
        &alone,
        format!(
            "{ASKS}\nsend Where to this get a\nassert not a.held\nassert a.door = \"net_server\"\n"
        ),
    )
    .expect("write standalone");
    let out = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("run")
        .arg("alone.code")
        .current_dir(&dir)
        .output()
        .expect("spawn code run");
    assert!(
        out.status.success(),
        "a program build thinks it was linked:\n{}",
        stderr_of(&out)
    );

    // Linked: yes, from the same file — and it picks the other door. Asked
    // twice around an `unlink`, because a second link of the same file must
    // still get it right.
    fs::write(
        dir.join("main.code"),
        r#"Ask { } =>
    link "guest.so" as app
    send Where { } to app get a
    unlink app
    return a

send Ask { } to this get first
assert first.held
assert first.door = "membrane"

send Ask { } to this get second
assert second.held
assert second.door = "membrane"
"#,
    )
    .expect("write host");
    run_both_ways(&dir, "a linked module does not know that it was linked");

    let _ = fs::remove_dir_all(&dir);
}

/// A guest with a real door of its own, and a host that has none, keeps the
/// host's own process alive — under the interpreter, not only compiled.
///
/// `keep_alive`'s whole job is to hold a program open for exactly as long as
/// something linked still expects to speak (`interpreter.rs::any_module_serving`).
/// A module linked at the top level is always asked; a module linked *while
/// the program runs* — the only way to hold a guest at all — was asked only
/// if it also had an inbound queue toward its host, which most guests do not
/// need: this one owns its door and answers callers directly, the way
/// `host`'s own README says an application may. So a host whose one reason
/// to stay open is a held guest like that ended the moment its own top level
/// finished, its guest's listening thread torn down with it — while the
/// exact same source, compiled, stayed open, because `runtime.c`'s
/// `code_runtime_any_serving` asks every runtime-linked module unconditionally.
///
/// Proven from outside the process: the guest prints the port it actually
/// bound (`0` asks the OS for one), and once that line is read this connects
/// a real socket to it — which only succeeds if the process is still there,
/// still accepting, well after the host's last statement ran.
#[test]
fn a_held_guests_own_door_keeps_a_doorless_host_alive() {
    let dir = temp_dir("doorless-host");
    module("net_server", &dir.join("native_modules/net_server.so"));
    module("console", &dir.join("native_modules/console.so"));

    build(
        &dir,
        "guest",
        r#"link "native_modules/net_server.so" as door
link "native_modules/console.so" as con

Impulse { particle ∈ Particle, … } =>
    return Pong { }

Poke { } =>
    return Up { }

send Config { host = "127.0.0.1", port = 0 } to door get c
assert c.ok
send Listen { } to door get l
assert l.ok
send Print { value = "PORT " + l.port } to con
"#,
        code::BuildTarget::Shared,
        "guest.so",
    );

    // Nothing here opens a door of its own — the only thing that could keep
    // this process open past its last statement is the guest it holds. The
    // link happens inside a handler and the path is a variable, not a
    // top-level literal: that is what makes this the *runtime*-link form
    // (`ast::Stmt::LinkRuntime`) rather than an ordinary static module link,
    // and hosting a `.code` guest — running its top level, giving it this
    // program's own modules to ask for — only happens on that path.
    fs::write(
        dir.join("main.code"),
        r#"Attach { path ∈ String } =>
    link path as opened
    | A `.code` library's top level is lazy — it runs on the first dispatch
    | or the first read of an exported value, not on `link` itself (see
    | `NativeModule::host`'s doc comment). So this pokes it once, which
    | makes a just-attached application actually run its top level.
    send Poke { } to opened
    return Attached { }

p = "./guest.so"
send Attach { path = p } to this get r
assert r._class = "Attached"
"#,
    )
    .expect("write host");

    type Spawn = (&'static str, Box<dyn Fn() -> std::process::Child>);
    let spawns: Vec<Spawn> = vec![
        (
            "interpreted",
            Box::new({
                let dir = dir.clone();
                move || {
                    Command::new(env!("CARGO_BIN_EXE_code"))
                        .arg("run")
                        .arg("main.code")
                        .current_dir(&dir)
                        .stdout(std::process::Stdio::piped())
                        .stderr(std::process::Stdio::piped())
                        .spawn()
                        .expect("spawn code run")
                }
            }),
        ),
        (
            "compiled",
            Box::new({
                let dir = dir.clone();
                move || {
                    let exe = dir.join("main");
                    code::compile_file(&dir.join("main.code"), code::BuildTarget::Exe, &exe, false)
                        .expect("compile the host");
                    Command::new(&exe)
                        .current_dir(&dir)
                        .stdout(std::process::Stdio::piped())
                        .stderr(std::process::Stdio::piped())
                        .spawn()
                        .expect("run the compiled host")
                }
            }),
        ),
    ];
    for (label, spawn) in &spawns {
        let mut child = spawn();
        let mut out = std::io::BufReader::new(child.stdout.take().expect("piped stdout"));
        let port: u16 = {
            use std::io::BufRead;
            let mut line = String::new();
            let mut found = None;
            for _ in 0..50 {
                line.clear();
                if out.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                if let Some(rest) = line.trim().strip_prefix("PORT ") {
                    found = rest.parse().ok();
                    break;
                }
            }
            found.unwrap_or_else(|| panic!("{label}: guest never printed its port"))
        };

        // Not the instant the line arrived — a moment after, so a process
        // that only *happened* not to have exited yet cannot pass by luck.
        std::thread::sleep(std::time::Duration::from_millis(200));

        let reached = std::net::TcpStream::connect(("127.0.0.1", port)).is_ok();

        let _ = child.kill();
        let _ = child.wait();

        assert!(
            reached,
            "{label}: a doorless host did not stay open for its held guest's own door — \
             the guest's listener was gone by the time this connected to port {port}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// A linked module, while being dispatched into, may ask its base a
/// question through a furnished module — and that question re-enters the
/// base's `Module` handler, which is the one that reached the linked module
/// in the first place.
///
/// One entry is not a loop. The base's `Module` is on the stack because it
/// is relaying a request into one linked module; that module asks the base
/// to note something; `Module` runs again, for a different linked module's
/// question, and answers. What bounds it is depth: a request bouncing
/// between two linked modules through the base runs `Module` once per hop,
/// and past `MOST_LIVE` live invocations the emit is refused, as an
/// `Exception` that every frame above unwinds with.
#[test]
fn a_linked_module_may_ask_its_base_while_the_base_is_inside_it() {
    let dir = temp_dir("askback");
    module("test_math", &dir.join("native_modules/test_math.so"));

    // A module that, when worked, tells its base something through the
    // furnished module — and, when asked to bounce, sends the base's
    // request straight back at whoever sent it.
    const NOTING: &str = r#"link "native_modules/test_math.so" as m

Work { value ∈ Number } =>
    send Note { text = "working" } to m get noted
    return Done { value = value, noted = noted }

Bounce { via ∈ String, next ∈ Any } =>
    send Relay { app = via, then = next } to m get back
    if back ∈ Exception, return Bounced { back = back }
    return Bounced { back = back }
"#;
    build(&dir, "a", NOTING, code::BuildTarget::Shared, "a.so");
    build(&dir, "b", NOTING, code::BuildTarget::Shared, "b.so");

    fs::write(
        dir.join("main.code"),
        r#"notes = []
a = null
b = null

Offer { app ∈ String, name ∈ String } =>
    if name = "test_math",  return Offered { }
    return Denied { }

| `Module` is what reaches a linked module (`Relay`) and what it reaches
| back through (`Note`) — on the stack twice, on purpose.
Module { app ∈ String, name ∈ String, particle ∈ Particle } =>
    if particle._class = "Note"
        notes += [app + ": " + particle.text]
        return Noted { }
    if particle._class = "Relay"
        target = b
        if particle.app = "a", target = a
        if particle.then = null
            send Work { value = 1 } to target get worked
            return worked
        send Bounce { via = particle.then, next = particle.app } to target get bounced
        return bounced
    return Denied { }

Notes { } =>
    return Kept { notes = notes }

Hold { } =>
    link "./a.so" as held_a
    link "./b.so" as held_b
    a = held_a
    b = held_b
    return Held { }

Let { } =>
    unlink a
    unlink b
    return Let { }

send Hold { } to this

| The base's Module relays into a; a notes back through the base's Module.
send Relay { app = "a" } to this get direct
assert direct ∈ Exception
send Module { app = "./a.so", name = "test_math", particle = Relay { app = "a" } } to this get relayed
assert relayed ∈ Done
assert relayed.noted ∈ Noted
send Notes { } to this get kept
assert kept.notes = ["./a.so: working"]

| A loop: Module → a → Module → b → Module → a → … Every hop is another
| live `Module`, so the bound stops it — as an answer, not a crash — and
| everything above unwinds with that answer inside.
send Module { app = "./a.so", name = "test_math", particle = Relay { app = "a", then = "b" } } to this get looped
assert looped ∈ Bounced
walk = looped
hops = 0
loop
    if walk ∉ Bounced, break
    walk = walk.back
    hops += 1
assert walk ∈ Exception
assert hops > 10

send Let { } to this
"#,
    )
    .expect("write host");
    run_both_ways(&dir, "a linked module could not ask its base back");

    let _ = fs::remove_dir_all(&dir);
}

/// `code_abi.h` item 14 inside a hosted application. The
/// guest opens its own `interpreter`, and a program it loads with `host =
/// true` reaches the *guest's* handlers, never the host's, although the
/// host opened the guest and is its base in turn.
#[test]
fn a_plasmid_in_a_hosted_application_asks_the_application() {
    let dir = temp_dir("plasmid");
    module("interpreter", &dir.join("native_modules/interpreter.so"));

    const GUEST: &str = r#"link "native_modules/interpreter.so" as plasmid

Offer { app ∈ String, name ∈ String } =>
    if name = "notes", return Offered
    return Refused

Module { app ∈ String, name ∈ String, particle ∈ Particle } =>
    return Noted { by = "guest", app = app, text = particle.text }

Work { } =>
    rule = "Say { text ∈ String } =>\n    send Note { text = text } to notes get noted\n    return noted\n"
    send Load { source = rule, name = "sayer", host = true } to plasmid get loaded
    send Send { id = loaded.id, particle = Say { text = "hi" } } to plasmid get said
    send Unload { id = loaded.id } to plasmid
    return said
"#;
    build(&dir, "guest", GUEST, code::BuildTarget::Shared, "guest.so");

    fs::write(
        dir.join("main.code"),
        r#"Module { app ∈ String, name ∈ String, particle ∈ Particle } =>
    return Noted { by = "host" }

Run { } =>
    link "./guest.so" as app
    send Work { } to app get r
    unlink app
    return r

send Run { } to this get r
assert r.by = "guest"
assert r.app = "sayer"
assert r.text = "hi"
"#,
    )
    .expect("write host");
    run_both_ways(
        &dir,
        "a hosted application's plasmid did not reach the application",
    );

    let _ = fs::remove_dir_all(&dir);
}
