//! The application around the factory: it keeps the travelers, tells the
//! time, answers the network and runs the hooks as commands.
//!
//!   harness serve <config.json> [--db factory.db] [--port 7879] [--timeout 60]
//!                 [--name plant] [--orders <ws url> --topic <topic>]
//!                 [--state-dir ~/.factory] [--auth-header authorization]
//!   harness sign-in <url> [--state-dir ~/.factory]
//!   harness work  [--url <http://127.0.0.1:7879>] [--name loop] [--server <url>] [--state-dir ~/.factory] [--free mechanic=2 ...] [--until <file>]
//!
//! `serve` is the factory: one per project, beside the repository. `work` is a
//! loop that asks it for work and runs the steps.
//!
//! A project may be built in several places at once. Each is a plant, with its
//! own line and its own name. With `--orders` a plant joins a Phoenix channel
//! (`--topic`) on the server that keeps the order book, so that no two plants
//! take the same order. It takes every order it can make: what is worked is
//! limited by how many of each line there are, and the rest waits in stock.
//! Its port is written to `<db>.port`.
//!
//! `work` with no `--free` is every worker of the factory, one for each line it
//! works on. `--free` names the workers this loop is, and how many.
//! With `--until`, it takes nothing more once that file exists, and ends when the steps it is on are done:
//! touch the file to replace a busy loop without losing a step.
//!
//! On the channel the plant pushes `take` with what it holds, what it has
//! finished and that it wants another order, each time any of those change;
//! the reply is `{order, cancelled}`. It pushes `floor` as it joins: its stocks, its lines, and the piece of
//! work each traveler is. It pushes `event` for every change to a traveler, with the `piece` it is now, null
//! once it is at the end of its routing. The server pushes `order` when there is something to take and
//! `cancelled` with `keys`, `reorder` with `keys` for the order they are to be worked in, and `evidence` with a `key` and what someone outside said of that traveler.
//!
//! An order is a `kind`, a `key` and, where whoever ordered it said something, a `note`, kept on the traveler.
//! Each `take` says what the plant `makes`: the kinds its routings name.
//!
//! Messages are the server's: it keeps every one, and the plant keeps none. `POST /messages` sends one up
//! as `send` (`to`, `text`, and `from`, `reply_to` where it has them); a hook's answer may carry `messages`,
//! a step's or a message hook's. The server pushes each `message` for this plant, again at every join
//! until the plant pushes `read` with its id. One to a worker a loop works as is given to the `message`
//! hook. Messages are between workers: what a step's worker should know of its traveler is evidence on it.
//! Of the hook: what the hook replies is sent, and what it decides about a traveler it says
//! itself, as evidence with the traveler's `key`. A plant with no server has no messages. A plant whose channel is down is a plant the server
//! may give up on: it finds out what is no longer its own when it joins again.
//!
//! `sign-in` signs this machine in to that server by the OAuth device grant.
//! A plant that is signed in dials with its token in `--auth-header`: as
//! `Bearer <token>` in `authorization`, bare in any other header.
// shortcut: no sign-in, so it listens on this machine only; give it tokens before it listens anywhere else.

use factory::{Config, Evidence, Factory, Line, State, Traveler, DONE, HOLD, ISSUED};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::convert::Infallible;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod sign_in;

/// The config file: the factory's own config, and what the harness adds.
#[derive(Deserialize)]
struct Settings {
    #[serde(flatten)]
    factory: Config,
    #[serde(default)]
    hooks: Commands,
    /// Every change to a traveler is posted to each of these.
    #[serde(default)]
    events: Vec<String>,
}

/// One command a hook: JSON on its standard input, JSON on its standard output.
/// Each also gets `FACTORY_STEP`, `FACTORY_KIND` and `FACTORY_KEY` in its environment, and a signed-in
/// plant's get `FACTORY_SERVER` and `FACTORY_TOKEN`, to call the server as the plant.
#[derive(Deserialize, Default, Clone)]
struct Commands {
    /// In: step, traveler. Out: verdict, note, evidence. No verdict means not yet.
    perform: Vec<String>,
    /// In: step, traveler, evidence. Out: verdict, note. Any verdict but done overrules the step's.
    #[serde(default)]
    check: Vec<String>,
    /// In: message. Out: messages (replies), evidence (each with the `key` of a traveler).
    /// Run for a message to one of the workers a loop works as; the message is read once it has run.
    #[serde(default)]
    message: Vec<String>,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str, or: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map_or(or, |v| v.as_str()).to_string();
    let home = std::env::var("HOME").or(std::env::var("USERPROFILE")).unwrap_or(".".into());
    let state_dir = flag("--state-dir", &format!("{home}/.factory"));
    let done = match (args.first().map(String::as_str), args.get(1)) {
        (Some("serve"), Some(config)) => serve(config, &state_dir, &flag),
        (Some("sign-in"), Some(url)) => sign_in::sign_in(url, &state_dir),
        (Some("work"), _) => {
            let free = args.iter().enumerate().filter(|(_, a)| *a == "--free").filter_map(|(i, _)| args.get(i + 1)?.split_once('='));
            let free: BTreeMap<String, usize> = free.filter_map(|(name, n)| Some((name.to_string(), n.parse().ok()?))).collect();
            let server = flag("--server", "");
            let signed_in = if server.is_empty() { Ok(()) } else { signed_in_to(server, &state_dir) };
            signed_in.and_then(|()| work(&flag("--url", "http://127.0.0.1:7879"), &flag("--name", "loop"), &free, &flag("--until", "")))
        }
        _ => Err("usage: harness serve <config.json> [--db factory.db] [--port 7879] [--timeout 60] [--name plant]\n                     [--orders <ws url> --topic <topic>] [--state-dir ~/.factory] [--auth-header authorization]\n       harness sign-in <url> [--state-dir ~/.factory]\n       harness work [--url http://127.0.0.1:7879] [--name loop] [--server <url>] [--state-dir ~/.factory] --free <worker>=<n> ... [--until <file>]".into()),
    };
    if let Err(why) = done {
        eprintln!("{why}");
        std::process::exit(1);
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The server this plant is signed in to, and where its credential is kept: set once, by `--orders` or `--server`.
static SERVER: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();

fn signed_in_to(url: String, state_dir: &str) -> Result<(), String> {
    SERVER.set((url, state_dir.to_string())).map_err(|(url, _)| format!("{url}: this plant is already given a server"))
}

// How often a running step asks whether its work is still its own.
const ASKED_EVERY: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 15 });

// One command is started at a time: on a Mac a pipe is made, then marked not to be inherited, and a command
// started in between by another thread keeps this one's input open, so it never sees its input end.
static STARTING: Mutex<()> = Mutex::new(());

// Runs a hook: `input` on its standard input, its standard output read as JSON. It is stopped once `gone` says
// nobody wants its answer any more.
#[expect(clippy::indexing_slicing, reason = "serde_json lookups by key give Null for a missing key, never panic")]
fn run(command: &[String], input: &Value, gone: &dyn Fn() -> bool) -> Result<Value, String> {
    let (name, args) = command.split_first().ok_or("no command is configured")?;
    let mut child = Command::new(name);
    // A signed-in plant's hooks may call its server as the plant: FACTORY_SERVER, and FACTORY_TOKEN, fresh each run.
    if let Some((url, state_dir)) = SERVER.get() {
        if let (Ok(base), Some(token)) = (sign_in::base(url), sign_in::token(url, state_dir)) {
            child.env("FACTORY_SERVER", base).env("FACTORY_TOKEN", token);
        }
    }
    let starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
    let child = child
        .args(args)
        // For a script that would sooner not read JSON.
        .env("FACTORY_STEP", input["step"]["name"].as_str().unwrap_or_default())
        .env("FACTORY_KIND", input["traveler"]["kind"].as_str().unwrap_or_default())
        .env("FACTORY_KEY", input["traveler"]["key"].as_str().unwrap_or_default())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{name}: {e}"));
    drop(starting);
    let mut child = child?;
    // A command that reads nothing closes its end early; that is not a failure.
    if let Some(mut stdin) = child.stdin.take() {
        #[expect(clippy::let_underscore_must_use, reason = "a command that reads nothing closes its end early; that is not a failure")]
        let _ = stdin.write_all(input.to_string().as_bytes());
    }
    // A step may give its command a deadline, in seconds; none is as good as forever.
    let secs = input["step"]["timeout"].as_u64().filter(|&secs| secs > 0);
    let pid = child.id();
    let (done, ended) = mpsc::channel();
    std::thread::spawn(move || done.send(child.wait_with_output()));
    let (started, limit) = (std::time::Instant::now(), Duration::from_secs(secs.unwrap_or(u64::from(u32::MAX))));
    let out = loop {
        match ended.recv_timeout(limit.saturating_sub(started.elapsed()).min(ASKED_EVERY)) {
            Ok(out) => break out,
            Err(_) if started.elapsed() >= limit => {
                end(pid);
                return Err(format!("{name} ran past its {} seconds and was stopped", secs.unwrap_or_default()));
            }
            Err(_) if gone() => {
                end(pid);
                return Err(format!("{name} was stopped: its work is no longer at this step"));
            }
            Err(_) => {}
        }
    };
    let out = out.map_err(|e| format!("{name}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{name} ended with {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim()));
    }
    if out.stdout.trim_ascii().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("{name} did not print JSON: {e}"))
}

/// Ends a command and everything it started. They are found by parent: they share the plant's process group,
/// so that they end with the plant, and the group cannot be ended for one of them.
fn end(pid: u32) {
    let all = Command::new("ps").args(["-axo", "pid=,ppid="]).output().map_or_else(|_| String::new(), |out| String::from_utf8_lossy(&out.stdout).into_owned());
    let all: Vec<(u32, u32)> = all.lines().filter_map(|line| line.split_whitespace().map(str::parse).collect::<Result<Vec<u32>, _>>().ok()).filter_map(|pair| Some((*pair.first()?, *pair.get(1)?))).collect();
    let mut tree = vec![pid];
    let mut next = 0;
    while let Some(&parent) = tree.get(next) {
        tree.extend(all.iter().filter(|(_, of)| *of == parent).map(|(child, _)| *child));
        next += 1;
    }
    if let Err(why) = Command::new("kill").args(tree.iter().map(u32::to_string)).status() {
        eprintln!("{pid} was not stopped: {why}");
    }
}

// ---- serve

struct App {
    name: String,
    factory: Factory,
    db: rusqlite::Connection,
    hooks: Commands,
    /// When each loop last pulled. A loop silent for `timeout` has lost its runs.
    seen: HashMap<String, u64>,
    started: u64,
    timeout: u64,
    events: mpsc::Sender<Value>,
    /// The same events, for the channel to the order book, when there is one.
    up: Option<mpsc::Sender<Value>>,
    /// Messages on their way: to the server, pushed here and not yet read (each with when a worker took it),
    /// read and not yet acknowledged, and those read since this plant started. None is kept: the server has them all.
    outbox: Vec<Value>,
    inbox: Vec<(Value, u64)>,
    acks: Vec<String>,
    read: HashSet<String>,
}

fn serve(config: &str, state_dir: &str, flag: &dyn Fn(&str, &str) -> String) -> Result<(), String> {
    let (db_path, port, name) = (&flag("--db", "factory.db"), flag("--port", "7879"), flag("--name", "plant"));
    let (orders, topic, header) = (flag("--orders", ""), flag("--topic", ""), flag("--auth-header", "authorization"));
    if !orders.is_empty() {
        signed_in_to(orders.clone(), state_dir)?;
    }
    let timeout: u64 = flag("--timeout", "60").parse().map_err(|e| format!("--timeout is a number of seconds: {e}"))?;
    let text = std::fs::read_to_string(config).map_err(|e| format!("{config}: {e}"))?;
    let settings: Settings = serde_json::from_str(&text).map_err(|e| format!("{config}: {e}"))?;

    let db = rusqlite::Connection::open(db_path).map_err(|e| format!("{db_path}: {e}"))?;
    // orders: the travelers this plant took from the order book, until the book knows they are finished.
    db.execute_batch("CREATE TABLE IF NOT EXISTS travelers (key TEXT PRIMARY KEY, body TEXT NOT NULL); CREATE TABLE IF NOT EXISTS orders (key TEXT PRIMARY KEY);")
        .map_err(|e| e.to_string())?;
    let travelers: Vec<Traveler> = {
        let mut rows = db.prepare("SELECT body FROM travelers").map_err(|e| e.to_string())?;
        let bodies = rows.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
        bodies.map(|body| serde_json::from_str(&body.map_err(|e| e.to_string())?).map_err(|e| e.to_string())).collect::<Result<_, _>>()?
    };

    let (events, outbox) = mpsc::channel::<Value>();
    let urls = settings.events;
    std::thread::spawn(move || {
        for event in outbox {
            for url in &urls {
                if let Err(why) = ureq::post(url).timeout(Duration::from_secs(10)).send_json(&event) {
                    eprintln!("event to {url}: {why}");
                }
            }
        }
    });

    let app = Arc::new(Mutex::new(App {
        name,
        factory: Factory::load(settings.factory, travelers)?,
        db,
        hooks: settings.hooks,
        seen: HashMap::new(),
        started: now(),
        timeout,
        events,
        up: None,
        outbox: vec![],
        inbox: vec![],
        acks: vec![],
        read: HashSet::new(),
    }));
    let listener = TcpListener::bind(format!("127.0.0.1:{port}")).map_err(|e| format!("port {port}: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    std::fs::write(format!("{db_path}.port"), port.to_string()).map_err(|e| format!("{db_path}.port: {e}"))?;
    println!("http://127.0.0.1:{port}");
    if !orders.is_empty() {
        let (up, changes) = mpsc::channel();
        app.lock().unwrap_or_else(PoisonError::into_inner).up = Some(up);
        let (app, state_dir) = (Arc::clone(&app), state_dir.to_string());
        std::thread::spawn(move || {
            let mut wait = 1;
            loop {
                let started = std::time::Instant::now();
                // The token is read at every dial, so one refreshed or signed in since is used.
                let auth = sign_in::token(&orders, &state_dir).map(|token| (header.as_str(), token));
                let Err(why) = channel(&app, &orders, auth, &topic, &changes);
                eprintln!("orders: {why}");
                // A channel that held for a while starts its waits over.
                wait = if started.elapsed() > Duration::from_secs(60) { 1 } else { (wait * 2).min(30) };
                std::thread::sleep(Duration::from_secs(wait));
            }
        });
    }
    for stream in listener.incoming().flatten() {
        let app = Arc::clone(&app);
        std::thread::spawn(move || answer(&app, stream));
    }
    Ok(())
}

// One life of the channel to the order book. It only ever ends in an error; the caller dials again.
#[expect(clippy::indexing_slicing, reason = "serde_json lookups by key or position give Null when absent, never panic")]
fn channel(app: &Mutex<App>, url: &str, auth: Option<(&str, String)>, topic: &str, changes: &mpsc::Receiver<Value>) -> Result<Infallible, String> {
    use tungstenite::{client::IntoClientRequest, http::header::HeaderName, stream::MaybeTlsStream, Message};
    let mut request = url.into_client_request().map_err(|e| format!("{url}: {e}"))?;
    if let Some((header, token)) = auth {
        let value = if header.eq_ignore_ascii_case("authorization") { format!("Bearer {token}") } else { token };
        let name: HeaderName = header.parse().map_err(|e| format!("{header} is not a header name: {e}"))?;
        // The error names no part of the value, so the token is not in it.
        request.headers_mut().insert(name, value.parse().map_err(|e| format!("the token cannot go in a header: {e}"))?);
    }
    // The address is not in the error: tungstenite's own may repeat the request, token and all.
    let (mut socket, _) = tungstenite::connect(request).map_err(|e| match e {
        tungstenite::Error::Http(response) => format!("{url} answered {}", response.status()),
        other => format!("{url}: {other}"),
    })?;
    // Reads give up after a moment so the one thread can also send. Nothing is asked of the server meanwhile.
    let tick = Some(Duration::from_millis(100));
    match socket.get_mut() {
        MaybeTlsStream::Plain(stream) => stream.set_read_timeout(tick),
        MaybeTlsStream::Rustls(stream) => stream.get_mut().set_read_timeout(tick),
        _ => Ok(()),
    }
    .map_err(|e| e.to_string())?;

    let lock = || app.lock().unwrap_or_else(PoisonError::into_inner);
    let mut sent = 0;
    // Phoenix's frame: join ref, ref, topic, event, payload.
    let mut push = |socket: &mut tungstenite::WebSocket<_>, topic: &str, event: &str, payload: Value| -> Result<String, String> {
        sent += 1;
        let frame = json!(["1", sent.to_string(), topic, event, payload]);
        socket.send(Message::text(frame.to_string())).map_err(|e| e.to_string())?;
        Ok(sent.to_string())
    };
    let join = push(&mut socket, topic, "phx_join", json!({ "plant": lock().name }))?;
    let (mut joined, mut asked, mut awaiting) = (false, None::<Value>, HashMap::<String, Value>::new());
    let mut beat = std::time::Instant::now();
    // Whether there may be news for the book; kept while a take is unanswered, so two are never in flight.
    let mut ask = false;
    // Messages on their way to the server, by the push that carries each.
    let mut sending = HashMap::<String, Value>::new();
    loop {
        match socket.read() {
            Ok(Message::Text(text)) => {
                let frame: Value = serde_json::from_str(&text).map_err(|e| format!("a frame that is not JSON: {e}"))?;
                let (reference, event, payload) = (frame[1].as_str().unwrap_or_default(), frame[3].as_str().unwrap_or_default(), &frame[4]);
                match event {
                    "phx_reply" if reference == join && payload["status"] == "ok" => {
                        (joined, ask) = (true, true);
                        // A server that restarted has forgotten what waits on it: it is told again.
                        let app = lock();
                        let floor = app.floor();
                        let waiting: Vec<Value> = app.factory.travelers.iter().filter_map(|t| Some((t, app.factory.waits(&t.key)?.name))).map(|(t, waits)| json!({ "event": "traveler", "plant": app.name, "at": now(), "traveler": t, "waits": waits, "piece": app.piece(t) })).collect();
                        drop(app);
                        push(&mut socket, topic, "floor", floor)?;
                        for event in waiting {
                            push(&mut socket, topic, "event", event)?;
                        }
                    }
                    "phx_reply" if reference == join => return Err(format!("the join of {topic} was refused: {}", payload["response"])),
                    "phx_reply" if sending.contains_key(reference) => {
                        if let Some(message) = sending.remove(reference).filter(|_| payload["status"] != "ok") {
                            eprintln!("the server refused a message to {}: {}", message["to"], payload["response"]);
                        }
                    }
                    "phx_reply" => {
                        if let Some(asked) = awaiting.remove(reference).filter(|_| payload["status"] == "ok") {
                            lock().told(&asked, &payload["response"])?;
                            // An order taken or a finished one acknowledged may be news in itself.
                            ask = true;
                        }
                    }
                    "order" => (asked, ask) = (None, true),
                    "cancelled" => lock().told(&json!({}), &json!({ "cancelled": payload["keys"] }))?,
                    "reorder" => lock().reorder(&payload["keys"])?,
                    // What the plant's floor is now is said back either way, so whoever asked sees what they got.
                    "numbers" => {
                        let floor = {
                            let mut app = lock();
                            if let Err(why) = app.numbers(payload) {
                                eprintln!("orders: numbers not taken: {why}");
                            }
                            app.floor()
                        };
                        push(&mut socket, topic, "floor", floor)?;
                    }
                    "evidence" => lock().heard(payload)?,
                    "message" => lock().received(payload),
                    "phx_error" | "phx_close" => return Err(format!("the server closed {topic}")),
                    _ => {}
                }
            }
            Ok(Message::Close(_)) => return Err("the server hung up".into()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(why) => return Err(why.to_string()),
        }
        // What happened on the floor is kept until there is a channel to say it on.
        if joined {
            while let Ok(event) = changes.try_recv() {
                push(&mut socket, topic, "event", event)?;
                ask = true;
            }
        }
        if joined {
            // Messages go up, and each one a worker has read is acknowledged, so the server does not push it again.
            let (out, acks) = {
                let mut app = lock();
                (std::mem::take(&mut app.outbox), std::mem::take(&mut app.acks))
            };
            for message in out {
                sending.insert(push(&mut socket, topic, "send", message.clone())?, message);
            }
            for id in acks {
                push(&mut socket, topic, "read", json!({ "id": id }))?;
            }
        }
        if joined && ask && awaiting.is_empty() {
            ask = false;
            // Said only when it is news: what it holds, what is finished, whether it wants another.
            let asking = lock().asking()?;
            if asked.as_ref() != Some(&asking) {
                awaiting.insert(push(&mut socket, topic, "take", asking.clone())?, asking.clone());
                asked = Some(asking);
            }
        }
        if beat.elapsed() > Duration::from_secs(30) {
            push(&mut socket, "phoenix", "heartbeat", json!({}))?;
            beat = std::time::Instant::now();
        }
    }
}

fn answer(app: &Mutex<App>, mut stream: TcpStream) {
    #[expect(clippy::let_underscore_must_use, reason = "without a timeout the answer still comes, a stalled client only holds its thread longer")]
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut words = line.split_whitespace();
    let (Some(method), Some(path)) = (words.next(), words.next()) else { return };
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    // shortcut: a body is at most 16 MiB and whole in memory; evidence bodies belong behind a pointer anyway.
    let mut body = vec![0; length.min(16 << 20)];
    let read = reader.read_exact(&mut body).map_err(|e| e.to_string());
    let parsed = read.and_then(|()| if body.is_empty() { Ok(json!({})) } else { serde_json::from_slice(&body).map_err(|e| e.to_string()) });

    let segments: Vec<&str> = path.split('?').next().unwrap_or("").split('/').filter(|s| !s.is_empty()).collect();
    let (status, out) = match parsed {
        Err(why) => ("400 Bad Request", json!({ "error": format!("the body is not JSON: {why}") })),
        Ok(body) => match app.lock().unwrap_or_else(PoisonError::into_inner).call(method, &segments, &body) {
            Ok(Some(out)) => ("200 OK", out),
            Ok(None) => ("404 Not Found", json!({ "error": "not found" })),
            Err(why) => ("422 Unprocessable Entity", json!({ "error": why })),
        },
    };
    let out = out.to_string();
    #[expect(clippy::let_underscore_must_use, reason = "a client that hung up gets no answer")]
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
}

fn field<'a>(body: &'a Value, name: &str) -> Result<&'a str, String> {
    body[name].as_str().ok_or(format!("{name} is missing"))
}

impl App {
    /// One call of the API. None is a path the harness does not have.
    fn call(&mut self, method: &str, path: &[&str], body: &Value) -> Result<Option<Value>, String> {
        let before = self.bodies();
        let out = match (method, path) {
            ("GET", ["config"]) => json!({ "factory": self.factory.config, "hooks": { "perform": self.hooks.perform, "check": self.hooks.check, "message": self.hooks.message } }),
            ("GET", ["messages"]) => json!(self.inbox.iter().map(|(message, _)| message).collect::<Vec<_>>()),
            ("POST", ["messages"]) => {
                field(body, "to")?;
                field(body, "text")?;
                if self.up.is_none() {
                    return Err("this plant has no server, and messages are the server's to keep and carry".into());
                }
                self.outbox.push(body.clone());
                json!({})
            }
            // Messages for the workers with a free hand. One taken and not read in `timeout` is given again.
            ("POST", ["messages", "pull"]) => {
                let mut left: BTreeMap<String, usize> = serde_json::from_value(body["free"].clone()).map_err(|e| format!("free: {e}"))?;
                let (at, stale) = (now(), now().saturating_sub(self.timeout));
                let mut given = vec![];
                for (message, taken) in &mut self.inbox {
                    if *taken > stale {
                        continue;
                    }
                    let to = message["to"].as_str().unwrap_or_default().to_string();
                    if left.get(&to).is_none_or(|n| *n == 0) {
                        continue;
                    }
                    given.push(json!({ "message": message }));
                    *left.entry(to).or_default() -= 1;
                    *taken = at;
                }
                json!(given)
            }
            ("POST", ["messages", id, "read"]) => {
                self.inbox.retain(|(message, _)| message["id"] != **id);
                self.read.insert(id.to_string());
                self.acks.push(id.to_string());
                json!({})
            }
            ("GET", ["travelers"]) => json!(self.factory.travelers),
            ("GET", ["travelers", key]) => match self.factory.get(key) {
                Some(traveler) => self.view(traveler),
                None => return Ok(None),
            },
            ("POST", ["travelers"]) => {
                let key = field(body, "key")?;
                let traveler = self.factory.place(field(body, "kind")?, key, field(body, "station")?)?;
                if let Some(note) = body["note"].as_str() {
                    traveler.note = Some(note.to_string());
                }
                json!(self.factory.get(key))
            }
            ("POST", ["pull"]) => {
                let by = field(body, "worker")?;
                let free: BTreeMap<String, usize> = serde_json::from_value(body["free"].clone()).map_err(|e| format!("free: {e}"))?;
                let free: Vec<(&str, usize)> = free.iter().map(|(name, n)| (name.as_str(), *n)).collect();
                self.seen.insert(by.to_string(), now());
                self.release_lost();
                if let Some(working) = body["working"].as_array() {
                    self.release_dead(by, working);
                }
                let claimed = self.factory.pull(by, &free);
                let claimed: Vec<Value> = claimed.iter().filter_map(|(key, _)| Some(self.view(self.factory.get(key)?))).collect();
                json!(claimed)
            }
            ("POST", ["travelers", key, "evidence"]) => {
                let evidence: Vec<Evidence> = serde_json::from_value(body["evidence"].clone()).map_err(|e| format!("evidence: {e}"))?;
                self.factory.record(key, body["run"].as_str(), evidence)?;
                self.view(self.factory.get(key).ok_or("it is gone")?)
            }
            ("POST", ["travelers", key, "release"]) => {
                // Parked: its step waits on someone outside, and it is not handed out again until they have said.
                if body["park"] == true {
                    self.factory.park(key, field(body, "run")?)?;
                } else {
                    self.factory.release(key, field(body, "run")?)?;
                }
                json!(self.factory.get(key))
            }
            ("POST", ["order"]) => {
                self.reorder(&body["keys"])?;
                json!({})
            }
            _ => return Ok(None),
        };
        self.keep(&before)?;
        Ok(Some(out))
    }

    /// A message the server pushed. One pushed again was not acknowledged: it is again, and not handled twice.
    fn received(&mut self, wire: &Value) {
        let Some(id) = wire["id"].as_str() else { return };
        if self.read.contains(id) {
            self.acks.push(id.to_string());
        } else if !self.inbox.iter().any(|(message, _)| message["id"] == id) {
            self.inbox.push((wire.clone(), 0));
        }
    }

    /// A traveler, with the step it is to be worked at now, if a run holds it.
    /// Where a traveler is and what is happening to it, in short: `step` is the one being worked, `waits` the one that
    /// waits on someone outside, `steps` all those of the workflow it is in. None for one at the end of its routing.
    fn piece(&self, t: &Traveler) -> Option<Value> {
        let last = self.factory.config.routing(&t.kind, t.version).and_then(|r| r.operations.last());
        if t.state == State::Finished && last.is_some_and(|op| op.at == t.station) {
            return None;
        }
        let (step, waits) = (self.factory.step(&t.key).map(|s| s.name), self.factory.waits(&t.key).map(|s| s.name));
        let run = if t.station == HOLD { self.factory.config.hold.run.as_ref() } else { self.factory.operation(t).and_then(|op| op.run.as_ref()) };
        let steps: Vec<Value> = run.and_then(|run| self.factory.config.workflow(run)).into_iter().flat_map(|w| &w.steps).map(|s| json!({ "name": s.name, "actor": s.actor })).collect();
        Some(json!({ "key": t.key, "kind": t.kind, "station": t.station, "state": t.state, "position": t.position, "step": step, "waits": waits, "steps": steps, "needs": t.needs() }))
    }

    /// The shop floor, for whoever shows it: the stocks, the lines with what each takes from and leaves its work in,
    /// and every piece of work on them.
    fn floor(&self) -> Value {
        let config = &self.factory.config;
        let next_to = |line: &Line, before: bool| -> Vec<&String> {
            let on = |at: &str| line.stations.iter().any(|s| s.name == at);
            let beside = |stock: &&String| {
                config.routings.iter().flat_map(|r| r.operations.windows(2)).any(|pair| match pair {
                    [a, b] if before => a.at == **stock && on(&b.at),
                    [a, b] => on(&a.at) && b.at == **stock,
                    _ => false,
                })
            };
            config.stocks.iter().filter(beside).collect()
        };
        let lines: Vec<Value> = config
            .lines
            .iter()
            .map(|line| json!({ "name": line.name, "count": line.count, "stations": line.stations.iter().map(|s| &s.name).collect::<Vec<_>>(), "takes": next_to(line, true), "leaves": next_to(line, false) }))
            .collect();
        json!({ "plant": self.name, "stocks": config.stocks, "minimum": config.minimum, "lines": lines, "pieces": self.factory.travelers.iter().filter_map(|t| self.piece(t)).collect::<Vec<_>>() })
    }

    fn view(&self, traveler: &Traveler) -> Value {
        json!({ "traveler": traveler, "step": self.factory.step(&traveler.key) })
    }

    fn bodies(&self) -> HashMap<String, String> {
        self.factory.travelers.iter().map(|t| (t.key.clone(), json!(t).to_string())).collect()
    }

    /// What the plant says to the order book: the orders it holds, those it has
    /// finished, and whether it wants another.
    fn asking(&self) -> Result<Value, String> {
        let mut rows = self.db.prepare("SELECT key FROM orders ORDER BY key").map_err(|e| e.to_string())?;
        let keys = rows.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
        let keys: Vec<String> = keys.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
        // Finished is at rest at the end of its routing.
        let finished = |key: &String| {
            self.factory.get(key).is_some_and(|t| {
                let last = self.factory.config.routing(&t.kind, t.version).and_then(|r| r.operations.last());
                t.state == State::Finished && last.is_some_and(|op| op.at == t.station)
            })
        };
        let (done, holding): (Vec<String>, Vec<String>) = keys.into_iter().partition(finished);
        // What this plant's line makes, so the book gives it nothing else.
        let makes: std::collections::BTreeSet<&str> = self.factory.config.routings.iter().map(|r| r.kind.as_str()).collect();
        Ok(json!({ "plant": self.name, "want": true, "holding": holding, "done": done, "makes": makes }))
    }

    /// The numbers of the line that its owner sets: `minimum`, how many each stock is kept filled to, and `lines`, how
    /// many there are of each line. Those given are changed, all of them or none.
    fn numbers(&mut self, said: &Value) -> Result<(), String> {
        let given = |of: &str| serde_json::from_value::<Option<BTreeMap<String, usize>>>(said[of].clone()).map(Option::unwrap_or_default).map_err(|e| format!("{of}: {e}"));
        let mut config = self.factory.config.clone();
        config.minimum.extend(given("minimum")?);
        for (name, count) in given("lines")? {
            config.lines.iter_mut().find(|line| line.name == name).ok_or(format!("{name} is not a line here"))?.count = count;
        }
        config.validate()?;
        self.factory.config = config;
        Ok(())
    }

    /// The order works are to be taken in, first to last: `keys` the plant does not have are passed over.
    fn reorder(&mut self, keys: &Value) -> Result<(), String> {
        let keys: Vec<String> = serde_json::from_value(keys.clone()).map_err(|e| format!("keys: {e}"))?;
        let before = self.bodies();
        self.factory.reorder(&keys.iter().map(String::as_str).collect::<Vec<_>>());
        self.keep(&before)
    }

    /// What the order book said back: an order to take, and orders that are no longer this plant's.
    #[expect(clippy::indexing_slicing, reason = "serde_json lookups by key give Null for a missing key, never panic")]
    fn told(&mut self, asked: &Value, said: &Value) -> Result<(), String> {
        let before = self.bodies();
        let keys = |list: &Value| list.as_array().into_iter().flatten().filter_map(|key| key.as_str().map(str::to_string)).collect::<Vec<_>>();
        // A cancelled order is dropped: at hold its worker would only send it back to work.
        // Whatever its runs left on disk stays there.
        for key in keys(&said["cancelled"]) {
            // One the factory ordered itself is closed and kept: gone, it would be ordered again at once.
            let own = self.factory.get(&key).filter(|t| t.has(ISSUED)).and_then(|t| Some((t.kind.clone(), self.factory.config.routing(&t.kind, t.version)?.operations.last()?.at.clone())));
            match own {
                Some((kind, last)) => _ = self.factory.place(&kind, &key, &last)?,
                None => self.factory.travelers.retain(|t| t.key != key),
            }
            self.db.execute("DELETE FROM orders WHERE key = ?1", [&key]).map_err(|e| e.to_string())?;
        }
        for key in keys(&asked["done"]) {
            self.db.execute("DELETE FROM orders WHERE key = ?1", [&key]).map_err(|e| e.to_string())?;
        }
        if let (Some(kind), Some(key)) = (said["order"]["kind"].as_str(), said["order"]["key"].as_str()) {
            let first = self.factory.config.latest(kind).and_then(|r| r.operations.first()).map(|op| op.at.clone());
            let placed = self.factory.place(kind, key, &first.ok_or(format!("the order {key} is a {kind}, which this plant has no routing for"))?)?;
            placed.note = said["order"]["note"].as_str().map(str::to_string);
            // An order may come with what is already known of it.
            if let Ok(known) = serde_json::from_value::<Vec<Evidence>>(said["order"]["evidence"].clone()) {
                self.factory.record(key, None, known)?;
            }
            self.db.execute("INSERT OR IGNORE INTO orders (key) VALUES (?1)", [key]).map_err(|e| e.to_string())?;
        }
        self.keep(&before)
    }

    /// Word from the book about a traveler: `{"key", "evidence": [...]}`, recorded as from outside. The book may
    /// say it again (it cannot know what was heard before a channel dropped), so what is already there is left out.
    fn heard(&mut self, said: &Value) -> Result<(), String> {
        let Some(traveler) = said["key"].as_str().and_then(|key| self.factory.get(key)) else { return Ok(()) };
        let key = traveler.key.clone();
        let evidence: Vec<Evidence> = serde_json::from_value(said["evidence"].clone()).map_err(|e| format!("evidence: {e}"))?;
        let same = |a: &Evidence, b: &Evidence| (&a.name, &a.verdict, &a.note, &a.pointer) == (&b.name, &b.verdict, &b.note, &b.pointer);
        let new: Vec<Evidence> = evidence.into_iter().filter(|e| !traveler.evidence.iter().any(|had| same(had, e))).collect();
        if new.is_empty() {
            return Ok(());
        }
        let before = self.bodies();
        self.factory.record(&key, None, new)?;
        self.keep(&before)
    }

    // Stamps what the call recorded, saves every traveler it changed, and tells whoever listens.
    fn keep(&mut self, before: &HashMap<String, String>) -> Result<(), String> {
        let at = now();
        for key in before.keys().filter(|key| self.factory.get(key).is_none()) {
            self.db.execute("DELETE FROM travelers WHERE key = ?1", [key]).map_err(|e| format!("not saved: {e}"))?;
            self.say(json!({ "event": "dropped", "plant": self.name, "at": at, "key": key }));
        }
        for evidence in self.factory.travelers.iter_mut().flat_map(|t| &mut t.evidence).filter(|e| e.at == 0) {
            evidence.at = at;
        }
        for traveler in &self.factory.travelers {
            let body = json!(traveler).to_string();
            if before.get(&traveler.key) != Some(&body) {
                // Ordered by the factory itself, it is an order this plant holds like any other.
                if !before.contains_key(&traveler.key) && traveler.has(ISSUED) {
                    self.db.execute("INSERT OR IGNORE INTO orders (key) VALUES (?1)", [&traveler.key]).map_err(|e| e.to_string())?;
                }
                self.db
                    .execute("INSERT INTO travelers (key, body) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET body = ?2", [&traveler.key, &body])
                    .map_err(|e| format!("not saved: {e}"))?;
                // Whoever listens is told the step a parked traveler waits at, so the one it waits on can be asked.
                let waits = self.factory.waits(&traveler.key).map(|step| step.name);
                self.say(json!({ "event": "traveler", "plant": self.name, "at": at, "traveler": traveler, "waits": waits, "piece": self.piece(traveler) }));
            }
        }
        Ok(())
    }

    fn say(&self, event: Value) {
        if let Some(up) = &self.up {
            if let Err(why) = up.send(event.clone()) {
                eprintln!("orders: an event was not sent: {why}");
            }
        }
        if let Err(why) = self.events.send(event) {
            eprintln!("events: an event was not sent: {why}");
        }
    }

    // A loop says which runs it is working: one of its own it does not name died with an earlier process of
    // that name. Seen live: a restarted loop kept its name alive, so the dead claim never timed out.
    fn release_dead(&mut self, by: &str, working: &[Value]) {
        let dead: Vec<(String, String)> = self
            .factory
            .travelers
            .iter()
            .filter_map(|t| Some((t.key.clone(), t.run.clone().filter(|_| t.state == State::Working)?)))
            .filter(|(_, run)| run.rsplit_once('#').is_some_and(|(of, _)| of == by) && !working.iter().any(|w| w == run.as_str()))
            .collect();
        for (key, run) in dead {
            if let Err(why) = self.factory.release(&key, &run) {
                eprintln!("{key}: its dead run {run} was not released: {why}");
            }
        }
    }

    // A run is named for the loop that pulled it: one whose loop has gone quiet waits again.
    fn release_lost(&mut self) {
        let at = now();
        let lost: Vec<(String, String)> = self
            .factory
            .travelers
            .iter()
            .filter_map(|t| Some((t.key.clone(), t.run.clone().filter(|_| t.state == State::Working)?)))
            .filter(|(_, run)| {
                let by = run.rsplit_once('#').map_or(run.as_str(), |(by, _)| by);
                at.saturating_sub(*self.seen.get(by).unwrap_or(&self.started)) > self.timeout
            })
            .collect();
        for (key, run) in lost {
            if let Err(why) = self.factory.release(&key, &run) {
                eprintln!("{key}: its lost run {run} was not released: {why}");
            }
        }
    }
}

// ---- work

/// A factory that is not there is waited for, a minute: it is started again when its package is replaced, and what a
/// long step found must not be lost to that.
fn post(url: &str, body: Value) -> Result<Value, String> {
    for _ in 0..60 {
        match ureq::post(url).send_json(&body) {
            Ok(response) => return response.into_json().map_err(|e| e.to_string()),
            Err(ureq::Error::Status(_, response)) => return Err(response.into_string().unwrap_or_default()),
            Err(ureq::Error::Transport(why)) if why.kind() == ureq::ErrorKind::ConnectionFailed => std::thread::sleep(Duration::from_secs(1)),
            Err(why) => return Err(why.to_string()),
        }
    }
    Err(format!("{url}: nothing answers there"))
}

/// Every worker, one for each line it works on; one of each that is on none, or on a line
/// with no limit.
fn hands(config: &Config) -> BTreeMap<String, usize> {
    let lines = |name: &str| config.lines.iter().filter(|line| line.stations.iter().any(|s| s.worker == name)).map(|line| line.count).sum::<usize>();
    config.workers.iter().map(|worker| (worker.name.clone(), lines(&worker.name).max(1))).collect()
}

#[expect(clippy::indexing_slicing, reason = "serde_json lookups by key give Null for a missing key, never panic")]
/// Ends once the file `until` exists and every step it was on is done: a loop that is to be replaced loses nothing.
fn work(url: &str, name: &str, free: &BTreeMap<String, usize>, until: &str) -> Result<(), String> {
    let until: Option<PathBuf> = (!until.is_empty()).then(|| until.into());
    let config: Value = ureq::get(&format!("{url}/config")).call().map_err(|e| format!("{url}: {e}"))?.into_json().map_err(|e| e.to_string())?;
    let hooks: Commands = serde_json::from_value(json!({ "perform": config["hooks"]["perform"], "check": config["hooks"]["check"], "message": config["hooks"]["message"] })).map_err(|e| e.to_string())?;
    if hooks.perform.is_empty() {
        return Err("the factory has no perform command, so there is nothing a loop can do".into());
    }
    let factory: Config = serde_json::from_value(config["factory"].clone()).map_err(|e| format!("{url}/config: {e}"))?;
    let given = free;
    // How many travelers this loop is working, by the worker they were claimed for.
    let busy = Arc::new(Mutex::new(BTreeMap::<String, usize>::new()));
    // The runs this process is working, said at each pull.
    let working = Arc::new(Mutex::new(Vec::<Value>::new()));
    eprintln!("working for {url}: waiting for travelers");
    loop {
        if until.as_ref().is_some_and(|file| file.exists()) {
            if busy.lock().unwrap_or_else(PoisonError::into_inner).values().all(|n| *n == 0) {
                return Ok(());
            }
            // Still alive, and taking nothing: what it holds is not given to another.
            let mine = working.lock().unwrap_or_else(PoisonError::into_inner).clone();
            if let Err(why) = post(&format!("{url}/pull"), json!({ "worker": name, "free": {}, "working": mine })) {
                eprintln!("pull: {why}");
            }
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        // Asked each time: its owner may add a line while it runs.
        let free = match given.is_empty() {
            true => ureq::get(&format!("{url}/config")).call().ok().and_then(|said| said.into_json::<Value>().ok()).and_then(|said| serde_json::from_value(said["factory"].clone()).ok()).map_or_else(|| hands(&factory), |now| hands(&now)),
            false => given.clone(),
        };
        let left: BTreeMap<&String, usize> = {
            let busy = busy.lock().unwrap_or_else(PoisonError::into_inner);
            free.iter().map(|(worker, n)| (worker, n.saturating_sub(*busy.get(worker).unwrap_or(&0)))).collect()
        };
        // Pulling with nothing free still says the loop is alive.
        let mine = working.lock().unwrap_or_else(PoisonError::into_inner).clone();
        match post(&format!("{url}/pull"), json!({ "worker": name, "free": left, "working": mine })) {
            Err(why) => eprintln!("pull: {why}"),
            Ok(claimed) => {
                for claim in claimed.as_array().cloned().unwrap_or_default() {
                    let station = claim["traveler"]["station"].as_str().unwrap_or_default();
                    let worker = match station {
                        HOLD => factory.hold.worker.clone(),
                        _ => factory.station(station).map(|s| s.worker.clone()),
                    }
                    .unwrap_or_default();
                    *busy.lock().unwrap_or_else(PoisonError::into_inner).entry(worker.clone()).or_default() += 1;
                    let run = claim["traveler"]["run"].clone();
                    working.lock().unwrap_or_else(PoisonError::into_inner).push(run.clone());
                    let (url, hooks, until, busy, working) = (url.to_string(), hooks.clone(), until.clone(), Arc::clone(&busy), Arc::clone(&working));
                    std::thread::spawn(move || {
                        travel(&url, &hooks, claim, until.as_deref());
                        working.lock().unwrap_or_else(PoisonError::into_inner).retain(|r| *r != run);
                        *busy.lock().unwrap_or_else(PoisonError::into_inner).entry(worker).or_default() -= 1;
                    });
                }
            }
        }
        // Messages to the workers this loop works as, each handled with one of that worker's free hands.
        if !hooks.message.is_empty() {
            let left: BTreeMap<&String, usize> = {
                let busy = busy.lock().unwrap_or_else(PoisonError::into_inner);
                free.iter().map(|(worker, n)| (worker, n.saturating_sub(*busy.get(worker).unwrap_or(&0)))).collect()
            };
            for given in post(&format!("{url}/messages/pull"), json!({ "free": left })).ok().and_then(|g| g.as_array().cloned()).unwrap_or_default() {
                let worker = given["message"]["to"].as_str().unwrap_or_default().to_string();
                *busy.lock().unwrap_or_else(PoisonError::into_inner).entry(worker.clone()).or_default() += 1;
                let (url, hooks, busy) = (url.to_string(), hooks.clone(), Arc::clone(&busy));
                std::thread::spawn(move || {
                    read(&url, &hooks, &given);
                    *busy.lock().unwrap_or_else(PoisonError::into_inner).entry(worker).or_default() -= 1;
                });
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

// Gives one message to the message hook, sends what it replies and records what it decided, then marks the message read.
#[expect(clippy::indexing_slicing, reason = "serde_json lookups by key give Null for a missing key, never panic")]
fn read(url: &str, hooks: &Commands, given: &Value) {
    let message = &given["message"];
    let said = match run(&hooks.message, given, &|| false) {
        Ok(said) => said,
        // Left unread: it is given again after the timeout.
        Err(why) => return eprintln!("message {}: {why}", message["id"]),
    };
    for mut reply in said["messages"].as_array().cloned().unwrap_or_default() {
        if reply.is_null() {
            reply = json!({});
        }
        let Some(fields) = reply.as_object_mut() else {
            eprintln!("message {}: a reply that is not an object was not sent", message["id"]);
            continue;
        };
        // A reply answers the message, to its sender, as the one it was for, unless it says otherwise.
        for (field, value) in [("reply_to", &message["id"]), ("to", &message["from"]), ("from", &message["to"])] {
            if fields.get(field).is_none_or(Value::is_null) {
                fields.insert(field.to_string(), value.clone());
            }
        }
        if let Err(why) = post(&format!("{url}/messages"), reply) {
            eprintln!("message {}: its reply was not sent: {why}", message["id"]);
        }
    }
    // What the worker decided about travelers, recorded as word from outside any run.
    for evidence in said["evidence"].as_array().cloned().unwrap_or_default() {
        if let Some(key) = evidence["key"].as_str() {
            if let Err(why) = post(&format!("{url}/travelers/{key}/evidence"), json!({ "evidence": [evidence] })) {
                eprintln!("message {}: {key}: {why}", message["id"]);
            }
        }
    }
    if let Err(why) = post(&format!("{url}/messages/{}/read", message["id"].as_str().unwrap_or_default()), json!({})) {
        eprintln!("message {}: not marked read, so it is given again: {why}", message["id"]);
    }
}

// Works one claimed traveler, step by step, until its run ends, a step is not yet done, or the loop is to end.
#[expect(clippy::indexing_slicing, reason = "serde_json lookups by key give Null for a missing key, never panic")]
fn travel(url: &str, hooks: &Commands, mut claim: Value, until: Option<&Path>) {
    let key = claim["traveler"]["key"].as_str().unwrap_or_default().to_string();
    let run = claim["traveler"]["run"].clone();
    let at = format!("{url}/travelers/{key}");
    let send = |said: &Value| {
        for message in said["messages"].as_array().cloned().unwrap_or_default() {
            if let Err(why) = post(&format!("{url}/messages"), message) {
                eprintln!("{key}: a message was not sent: {why}");
            }
        }
    };
    while !claim["step"].is_null() {
        let name = claim["step"]["name"].clone();
        // Said so a person watching the loop can tell it is working.
        eprintln!("{key}: {} started", name.as_str().unwrap_or_default());
        // A command that cannot be run, or fails, is an exception: nothing routes it, so the traveler goes to hold.
        // Seen live: a work sent back to its interview left its build step running for an hour, on the line the next work waited for.
        let gone = || ureq::get(&at).call().ok().and_then(|now| now.into_json::<Value>().ok()).is_some_and(|now| now["traveler"]["run"] != run);
        let mut said = run_hook(&hooks.perform, &claim, &gone);
        // An error is tried again as often as the step says, after a longer wait each time: most are a rate limit or the network.
        for again in 1..=claim["step"]["retries"].as_u64().unwrap_or(0) {
            if said["verdict"] != "error" || gone() {
                break;
            }
            std::thread::sleep(Duration::from_secs(30 * again));
            said = run_hook(&hooks.perform, &claim, &gone);
        }
        let mut evidence = said["evidence"].as_array().cloned().unwrap_or_default();
        if said["verdict"].is_null() {
            if let Err(why) = post(&format!("{at}/evidence"), json!({ "run": run, "evidence": evidence })) {
                eprintln!("{key}: {why}");
            }
            if let Err(why) = post(&format!("{at}/release"), json!({ "run": run, "park": true })) {
                eprintln!("{key}: not parked: {why}");
            }
            // Parked first: an answer that comes at once finds the traveler waiting, not mid-step.
            send(&said);
            eprintln!("{key}: {} waits on a person", name.as_str().unwrap_or_default());
            return;
        }
        send(&said);
        eprintln!("{key}: {} {}", name.as_str().unwrap_or_default(), said["verdict"].as_str().unwrap_or_default());
        evidence.push(json!({ "name": name, "verdict": said["verdict"], "note": said["note"].as_str().unwrap_or_default(), "pointer": said["pointer"].as_str().unwrap_or_default() }));
        if !hooks.check.is_empty() {
            let judged = run_hook(&hooks.check, &json!({ "step": claim["step"], "traveler": claim["traveler"], "evidence": evidence }), &|| false);
            if judged["verdict"].as_str().is_some_and(|verdict| verdict != DONE) {
                evidence.push(json!({ "name": name, "verdict": judged["verdict"], "note": judged["note"].as_str().unwrap_or_default() }));
            }
        }
        claim = match post(&format!("{at}/evidence"), json!({ "run": run, "evidence": evidence })) {
            Ok(next) => next,
            Err(why) => return eprintln!("{key}: {why}"),
        };
        if !claim["step"].is_null() && until.is_some_and(Path::exists) {
            if let Err(why) = post(&format!("{at}/release"), json!({ "run": run })) {
                eprintln!("{key}: not given back: {why}");
            }
            return;
        }
    }
}

fn run_hook(command: &[String], input: &Value, gone: &dyn Fn() -> bool) -> Value {
    run(command, input, gone).unwrap_or_else(|why| json!({ "verdict": "error", "note": why }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_past_its_step_s_deadline_is_stopped_with_what_it_started() {
        let command = ["sh".to_string(), "-c".into(), "sleep 30 & echo $! >&2; wait".into()];
        let started = std::time::Instant::now();
        let why = run(&command, &json!({ "step": { "name": "slow", "timeout": 1 } }), &|| false).unwrap_err();
        assert!(why.contains("ran past its 1 seconds"), "{why}");
        assert!(started.elapsed() < Duration::from_secs(10));
        // No deadline, no stop.
        assert_eq!(run(&["true".to_string()], &json!({ "step": { "name": "quick" } }), &|| false).unwrap(), json!({}));
        // A step whose work has left it is stopped too, deadline or none.
        let started = std::time::Instant::now();
        let why = run(&command, &json!({ "step": { "name": "left" } }), &|| true).unwrap_err();
        assert!(why.contains("its work is no longer at this step"), "{why}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_config_written_with_lines_still_opens_and_its_stations_with_no_worker_are_stock() {
        let old = r#"{"lines": [{"name": "make", "stations": [{"name": "write", "worker": "writer", "buffer": 20}]},
            {"name": "after", "stations": [{"name": "measured"}]}], "workers": [{"name": "writer"}]}"#;
        let factory = serde_json::from_str::<Settings>(old).unwrap().factory.stocked();
        factory.validate().unwrap();
        assert_eq!(factory.stocks, ["measured"]);
        assert_eq!(factory.station("write").unwrap().worker, "writer");
        assert_eq!((factory.lines[0].name.as_str(), factory.lines[0].count, factory.lines[1].stations.len()), ("make", 0, 0));
    }

    #[test]
    fn a_loop_is_one_of_each_worker_for_each_line_it_works_on() {
        let config = r#"{"stocks": [], "lines": [{"name": "product", "count": 1, "stations": [{"name": "triage", "worker": "pm"}, {"name": "specify", "worker": "pm"}]},
            {"name": "production", "count": 4, "stations": [{"name": "build", "worker": "coder"}]}], "workers": [{"name": "pm"}, {"name": "coder"}, {"name": "manager"}]}"#;
        let hands = hands(&serde_json::from_str::<Settings>(config).unwrap().factory);
        assert_eq!(hands, BTreeMap::from([("coder".into(), 4), ("manager".into(), 1), ("pm".into(), 1)]));
    }

    #[test]
    fn a_command_sees_its_input_end_while_others_started_beside_it_still_run() {
        let together = Arc::new(std::sync::Barrier::new(200));
        let slowest = (0..200)
            .map(|n| {
                let together = Arc::clone(&together);
                std::thread::spawn(move || {
                    // Half read their input to its end; half are held and read nothing.
                    let script = if n % 2 == 0 { "cat >/dev/null" } else { "sleep 5" };
                    together.wait();
                    let started = std::time::Instant::now();
                    run(&["sh".to_string(), "-c".into(), script.into()], &json!({}), &|| false).unwrap();
                    if n % 2 == 0 { started.elapsed() } else { Duration::ZERO }
                })
            })
            .collect::<Vec<_>>() // all started before any is waited for
            .into_iter()
            .filter_map(|reader| reader.join().ok())
            .max()
            .unwrap_or_default();
        assert!(slowest < Duration::from_secs(3), "a reader waited {slowest:?} on a held command");
    }

    #[test]
    fn an_order_the_plant_issued_is_held_like_any_other_and_one_stopped_is_not_issued_again() {
        let config = r#"{"stocks": ["ready", "done"], "lines": [{"name": "shop", "count": 1, "stations": [{"name": "bench", "worker": "dev"}]}], "workers": [{"name": "dev"}],
            "workflows": [{"name": "oil", "steps": [{"name": "oil", "actor": "dev"}]}], "routings": [{"kind": "bike", "operations": [{"at": "ready"}, {"at": "done"}]},
            {"kind": "oil", "operations": [{"at": "ready"}, {"at": "bench", "run": "oil"}, {"at": "done"}]}], "standing": [{"kind": "oil", "on": "noise", "verdict": "over", "times": 1}]}"#;
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE travelers (key TEXT PRIMARY KEY, body TEXT NOT NULL); CREATE TABLE orders (key TEXT PRIMARY KEY);").unwrap();
        let (up, heard) = mpsc::channel();
        let mut app = App {
            name: "laptop".into(),
            factory: Factory::load(serde_json::from_str::<Settings>(config).unwrap().factory, vec![]).unwrap(),
            db,
            hooks: Commands::default(),
            seen: HashMap::new(),
            started: 0,
            timeout: 60,
            events: mpsc::channel().0,
            up: Some(up),
            outbox: vec![],
            inbox: vec![],
            acks: vec![],
            read: HashSet::new(),
        };
        let pull = |app: &mut App| {
            let before = app.bodies();
            app.factory.pull("loop", &[]);
            app.keep(&before).unwrap();
        };
        app.told(&json!({}), &json!({ "order": { "kind": "bike", "key": "b", "evidence": [{ "name": "noise", "verdict": "over" }] } })).unwrap();
        app.factory.place("bike", "b", "done").unwrap();
        pull(&mut app);
        assert_eq!(app.asking().unwrap()["holding"], json!(["oil-1"]));
        assert!(heard.try_iter().any(|e| e["traveler"]["key"] == "oil-1" && e["traveler"]["evidence"].as_array().unwrap().iter().any(|e| e["name"] == "issued")));

        app.told(&json!({}), &json!({ "cancelled": ["oil-1"] })).unwrap();
        pull(&mut app);
        assert_eq!(app.factory.get("oil-1").unwrap().station, "done");
        assert_eq!(app.asking().unwrap()["holding"], json!([]));
    }
}
