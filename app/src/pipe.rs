// Taken from coucou-windows (MIT, © 2026 Louis Raillé): src-tauri/src/pipe.rs, with a callback instead of Tauri's events.

// The relay server for nimbus-hook.
//
// The named pipe `\\.\pipe\nimbus-<sid>`, one instance per connection. Every
// hook event goes to the app as `Event::Hook`. `PermissionRequest` is the only
// one that keeps its connection open: it waits for the island's decision and
// writes it back on the same connection, which is how approving from the
// island works.
//
// The agent is never blocked by us. Three things guarantee it:
//   * nimbus-hook gives the connection 300 ms and exits cleanly if we are closed;
//   * we only wait for a human once the island has *confirmed* the card is on
//     screen (`acknowledge`), so an island that cannot show it costs a few
//     hundred milliseconds, not two minutes;
//   * whatever happens we drop the connection after the decision timeout, and
//     the terminal takes over.
//
// What we write back is the bare word `allow` or `deny`, or, when the request
// was Claude Code asking a question, `{"answers":{…}}` with what was picked on
// the island. Turning either into the documented hookSpecificOutput JSON is
// nimbus-hook's job, so the wire format the agents expect lives in exactly one
// place.
//
// The pipe runs on its own thread with a tokio runtime, and the app's callback
// is called there: the app hands each event on to its UI thread itself.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::mpsc;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::log;

/// Slightly under nimbus-hook's own 110 s wait, so we always answer first.
const DECISION_TIMEOUT: Duration = Duration::from_secs(108);
/// How long the island gets to say "the card is up". Without it, an island
/// that cannot show the card would leave the agent staring at a prompt nobody
/// can see for nearly two minutes.
const ACK_TIMEOUT: Duration = Duration::from_millis(800);
const MAX_PAYLOAD: usize = 1 << 20;

/// What the pipe tells the app.
pub enum Event {
    /// A hook payload. A `PermissionRequest` carries a `request_id`, which the
    /// island acknowledges or declines within 800 ms.
    Hook(Value),
    /// The relay stopped waiting on this request without a decision: a card
    /// still up for it would answer nothing.
    ApprovalGone(#[cfg_attr(not(test), expect(dead_code, reason = "the island's cards come in step 2c"))] String),
}

type Sink = Arc<dyn Fn(Event) + Send + Sync>;

/// What the island can say about a permission request.
enum Reply {
    /// The card is on screen and a human can act on it.
    Ack,
    /// A human clicked: `allow` or `deny`, or a question's answers.
    Decision(String),
    /// Nobody can act on it.
    Decline,
}

/// Permission requests the island has been told about.
static PENDING: LazyLock<Mutex<HashMap<String, mpsc::Sender<Reply>>>> = LazyLock::new(Default::default);

static COUNTER: AtomicU64 = AtomicU64::new(1);

/// `\\.\pipe\nimbus-<sid>`: must match nimbus-hook's `pipe_path()` exactly.
fn pipe_name() -> String {
    let key = current_user_sid().unwrap_or_else(|| std::env::var("USERNAME").unwrap_or_else(|_| "user".into()));
    format!(r"\\.\pipe\nimbus-{key}")
}

/// Starts the pipe on a thread of its own. `sink` hears every event, on that
/// thread.
pub fn start(sink: impl Fn(Event) + Send + Sync + 'static) {
    let sink: Sink = Arc::new(sink);
    let spawned = std::thread::Builder::new().name("pipe".into()).spawn(move || {
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(r) => r,
            Err(err) => {
                log::line(format!("cannot start the relay pipe: {err}"));
                return;
            }
        };
        runtime.block_on(async move {
            let name = pipe_name();
            // first_pipe_instance also means we refuse to join a pipe somebody
            // else already owns under our name, rather than serving on top of it.
            let first = match ServerOptions::new().first_pipe_instance(true).create(&name) {
                Ok(s) => s,
                Err(err) => {
                    log::line(format!("cannot open the relay pipe: {err}"));
                    return;
                }
            };
            serve(first, name, move |pipe| {
                tokio::spawn(handle(sink.clone(), pipe));
            })
            .await;
        });
    });
    if let Err(err) = spawned {
        log::line(format!("cannot start the relay pipe: {err}"));
    }
}

/// Listens on the pipe `name`, from its `first` instance on, and hands every
/// relay that connects to `connected`. It never gives up: with no instance
/// listening, every relay finds the pipe busy and exits, and the island hears
/// nothing until Nimbus starts again.
async fn serve(mut server: NamedPipeServer, name: String, mut connected: impl FnMut(NamedPipeServer)) {
    loop {
        let result = server.connect().await;
        // Listen on a fresh instance either way: a connected one goes to its
        // task, and one whose connect failed may well fail every time after.
        let next = loop {
            match ServerOptions::new().create(&name) {
                Ok(s) => break s,
                Err(err) => {
                    log::line(format!("cannot reopen the relay pipe: {err}"));
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        };
        let previous = std::mem::replace(&mut server, next);
        match result {
            Ok(()) => connected(previous),
            Err(err) => {
                log::line(format!("a relay could not connect: {err}"));
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

async fn handle(sink: Sink, mut pipe: NamedPipeServer) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.contains(&b'\n') || buf.len() > MAX_PAYLOAD {
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let line = match buf.iter().position(|b| *b == b'\n') {
        Some(i) => &buf[..i],
        None => &buf[..],
    };
    let Ok(mut payload) = serde_json::from_slice::<Value>(line) else { return };
    if !payload.is_object() {
        return;
    }

    let event = payload.get("hook_event_name").and_then(Value::as_str).unwrap_or_default().to_string();

    if event != "PermissionRequest" {
        log::line(format!("hook {event}"));
        sink(Event::Hook(payload));
        let _ = pipe.disconnect();
        return;
    }

    let id = format!("{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed));
    let (tx, mut rx) = mpsc::channel::<Reply>(4);
    PENDING.lock().unwrap().insert(id.clone(), tx);
    payload["request_id"] = json!(id);
    log::line(format!("hook PermissionRequest id={id}"));
    sink(Event::Hook(payload));

    let decision = tokio::select! {
        decision = wait_for_decision(&id, &mut rx) => decision,
        () = relay_gone(&mut pipe) => {
            log::line(format!("hook id={id} relay gone, it no longer waits"));
            None
        }
    };
    PENDING.lock().unwrap().remove(&id);

    match decision {
        Some(d) => {
            let _ = pipe.write_all(format!("{d}\n").as_bytes()).await;
            let _ = pipe.flush().await;
        }
        // No decision: say nothing at all. nimbus-hook then writes nothing to
        // stdout and the agent asks in the terminal, exactly as if Nimbus were
        // closed. The island is told: a card still up would answer nothing, and
        // would hand every other request back to its terminal.
        None => sink(Event::ApprovalGone(id)),
    }
    let _ = pipe.disconnect();
}

/// Ends when the relay hangs up. It sends nothing after its request and keeps
/// its end open until it has its answer, so a hang-up means it stopped waiting:
/// its own 110 s ran out, or its agent ended it.
async fn relay_gone(pipe: &mut NamedPipeServer) {
    let mut byte = [0u8; 1];
    while let Ok(1..) = pipe.read(&mut byte).await {}
}

/// Two waits: a short one for "the card is up", then the long one for a human.
async fn wait_for_decision(id: &str, rx: &mut mpsc::Receiver<Reply>) -> Option<String> {
    match tokio::time::timeout(ACK_TIMEOUT, rx.recv()).await {
        Ok(Some(Reply::Ack)) => {}
        // A click that beats the ack is still a click.
        Ok(Some(Reply::Decision(d))) => {
            log::line(format!("hook id={id} answered {}", loggable(&d)));
            return Some(d);
        }
        Ok(Some(Reply::Decline)) => {
            log::line(format!("hook id={id} not shown, terminal takes over"));
            return None;
        }
        Ok(None) => return None,
        Err(_) => {
            log::line(format!("hook id={id} island never acknowledged, terminal takes over"));
            return None;
        }
    }

    match tokio::time::timeout(DECISION_TIMEOUT, rx.recv()).await {
        Ok(Some(Reply::Decision(d))) => {
            log::line(format!("hook id={id} answered {}", loggable(&d)));
            Some(d)
        }
        Ok(Some(Reply::Decline)) => {
            log::line(format!("hook id={id} released without a decision"));
            None
        }
        _ => {
            log::line(format!("hook id={id} timed out, terminal takes over"));
            None
        }
    }
}

/// The log says a question was answered, never with what.
fn loggable(decision: &str) -> &str {
    if decision.starts_with('{') { "a question" } else { decision }
}

fn send(request_id: &str, reply: Reply, keep: bool) {
    let sender = {
        let mut map = PENDING.lock().unwrap();
        if keep { map.get(request_id).cloned() } else { map.remove(request_id) }
    };
    match sender {
        Some(tx) => {
            let _ = tx.try_send(reply);
        }
        None => log::line(format!("reply for id={request_id}, no pending request")),
    }
}

/// The island has the card on screen; the long wait may begin.
#[cfg_attr(not(test), expect(dead_code, reason = "the island's cards come in step 2c"))]
pub fn acknowledge(request_id: &str) {
    send(request_id, Reply::Ack, true);
}

/// Nobody can act on this one: the terminal takes over at once.
pub fn decline(request_id: &str) {
    log::line(format!("decline id={request_id}"));
    send(request_id, Reply::Decline, false);
}

/// The island's Allow / Deny. Only ever a bare word: turning it into the
/// agent's JSON is nimbus-hook's job.
#[cfg_attr(not(test), expect(dead_code, reason = "the island's cards come in step 2c"))]
pub fn answer(request_id: &str, decision: &str) {
    let word = match decision {
        "allow" | "always" => "allow",
        _ => "deny",
    };
    log::line(format!("decision id={request_id} {word}"));
    send(request_id, Reply::Decision(word.to_string()), false);
}

/// An option picked for a question Claude Code asked. `answers` maps each
/// question's text to the chosen label, which is the shape AskUserQuestion
/// takes them in.
#[cfg_attr(not(test), expect(dead_code, reason = "the island's cards come in step 2c"))]
pub fn answer_question(request_id: &str, answers: &HashMap<String, Value>) {
    log::line(format!("decision id={request_id} answered a question"));
    // One line: the relay reads up to the first newline.
    let line = json!({ "answers": answers }).to_string();
    send(request_id, Reply::Decision(line), false);
}

/// The SID of the account this process runs as, as `S-1-5-21-…`. nimbus-hook
/// computes the same string for the pipe's name (hook/src/win.rs).
fn current_user_sid() -> Option<String> {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }

        // First call sizes the buffer, second fills it. u64s keep the
        // TOKEN_USER at the buffer's start aligned.
        let mut needed = 0u32;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
        if needed == 0 {
            CloseHandle(token);
            return None;
        }
        let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), needed, &mut needed) != 0;
        CloseHandle(token);
        if !ok {
            return None;
        }

        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut text = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return None;
        }
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let sid = String::from_utf16(std::slice::from_raw_parts(text, len)).ok();
        LocalFree(text.cast());
        sid
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};

    fn test_pipe(test: &str) -> String {
        format!(r"\\.\pipe\nimbus-test-{test}-{}", std::process::id())
    }

    /// Opens the pipe as a relay would, waiting for a free instance.
    async fn relay(name: &str) -> NamedPipeClient {
        loop {
            if let Ok(client) = ClientOptions::new().open(name) {
                return client;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn a_relay_that_hangs_up_before_it_is_served_leaves_the_pipe_to_the_next() {
        let name = test_pipe("hangup");
        let first = ServerOptions::new().first_pipe_instance(true).create(&name).unwrap();
        // Connects and hangs up before the server listens. Windows then fails
        // that instance's connect with ERROR_NO_DATA; tokio counts it as
        // connected, so its task gets it and reads nothing.
        drop(ClientOptions::new().open(&name).unwrap());

        let (tx, mut rx) = mpsc::unbounded_channel();
        let server = tokio::spawn(serve(first, name.clone(), move |pipe| {
            let _ = tx.send(pipe);
        }));
        let heard = tokio::time::timeout(Duration::from_secs(2), async {
            let mut client = relay(&name).await;
            client.write_all(b"hello\n").await.unwrap();
            loop {
                let mut pipe: NamedPipeServer = rx.recv().await?;
                let mut buf = [0u8; 16];
                if let Ok(n @ 1..) = pipe.read(&mut buf).await {
                    return Some(buf[..n].to_vec());
                }
            }
        })
        .await;
        server.abort();
        assert_eq!(heard, Ok(Some(b"hello\n".to_vec())), "the next relay was never heard");
    }

    #[tokio::test]
    async fn a_relay_is_gone_once_it_hangs_up_and_not_before() {
        let name = test_pipe("gone");
        let mut server = ServerOptions::new().first_pipe_instance(true).create(&name).unwrap();
        let client = ClientOptions::new().open(&name).unwrap();
        server.connect().await.unwrap();
        let waiting = tokio::time::timeout(Duration::from_millis(100), relay_gone(&mut server)).await;
        assert!(waiting.is_err(), "a relay still waiting for its answer is not gone");
        drop(client);
        let gone = tokio::time::timeout(Duration::from_secs(1), relay_gone(&mut server)).await;
        assert!(gone.is_ok(), "a relay that hung up is gone");
    }

    /// Hands a PermissionRequest through `handle` to `island`, which answers it
    /// as the app would; returns what the relay read back and the app's notices.
    async fn permission_request(test: &str, island: fn(&str)) -> (Vec<u8>, Vec<String>) {
        let name = test_pipe(test);
        let server = ServerOptions::new().first_pipe_instance(true).create(&name).unwrap();
        let mut client = ClientOptions::new().open(&name).unwrap();
        server.connect().await.unwrap();

        let (tx, mut rx) = mpsc::unbounded_channel();
        let sink: Sink = Arc::new(move |event| match event {
            Event::Hook(payload) => island(payload["request_id"].as_str().unwrap()),
            Event::ApprovalGone(id) => {
                let _ = tx.send(id);
            }
        });
        let task = tokio::spawn(handle(sink, server));

        client.write_all(b"{\"hook_event_name\":\"PermissionRequest\"}\n").await.unwrap();
        let mut heard = Vec::new();
        let read = tokio::time::timeout(Duration::from_secs(1), client.read_to_end(&mut heard)).await;
        assert!(read.is_ok(), "the relay was kept waiting");
        task.await.unwrap();
        let mut gone = Vec::new();
        while let Ok(id) = rx.try_recv() {
            gone.push(id);
        }
        (heard, gone)
    }

    #[tokio::test]
    async fn a_declined_request_gets_no_answer_and_its_card_is_gone() {
        let (heard, gone) = permission_request("declined", decline).await;
        assert!(heard.is_empty(), "a decline wrote {heard:?}");
        assert_eq!(gone.len(), 1, "the island hears the request is gone");
    }

    #[tokio::test]
    async fn an_acknowledged_request_gets_the_click() {
        let (heard, gone) = permission_request("answered", |id| {
            acknowledge(id);
            answer(id, "always");
        })
        .await;
        assert_eq!(heard, b"allow\n");
        assert!(gone.is_empty());
    }

    #[tokio::test]
    async fn a_question_is_answered_on_one_line() {
        let (heard, _) = permission_request("question", |id| {
            acknowledge(id);
            answer_question(id, &HashMap::from([("Which one?".to_string(), json!("B"))]));
        })
        .await;
        assert_eq!(heard, b"{\"answers\":{\"Which one?\":\"B\"}}\n");
    }
}
