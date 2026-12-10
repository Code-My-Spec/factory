//! The application around the factory: it keeps the travelers, tells the
//! time, answers the network and runs the hooks as commands.
//!
//!   harness serve <config.json> [--db factory.db] [--port 7879] [--timeout 60]
//!                 [--name plant] [--orders <ws url> --topic <topic>] [--open 2]
//!                 [--state-dir ~/.factory] [--auth-header authorization]
//!   harness sign-in <url> [--state-dir ~/.factory]
//!   harness work  [--url http://127.0.0.1:7879] [--name loop] [--server <url>] [--state-dir ~/.factory] --free mechanic=2 ...
//!
//! `serve` is the factory: one per project, beside the repository. `work` is a
//! loop that asks it for work and runs the steps.
//!
//! A project may be built in several places at once. Each is a plant, with its
//! own line and its own name. With `--orders` a plant joins a Phoenix channel
//! (`--topic`) on the server that keeps the order book, so that no two plants
//! take the same order; it keeps at most `--open` orders unfinished. Its port
//! is written to `<db>.port`.
//!
//! On the channel the plant pushes `take` with what it holds, what it has
//! finished and whether it wants another order, each time any of those change;
//! the reply is `{order, cancelled}`. It pushes `event` for every change to a
//! traveler. The server pushes `order` when there is something to take and
//! `cancelled` with `keys`, and `evidence` with a `key` and what someone outside said of that traveler.
//!
//! An order is a `kind`, a `key` and, where whoever ordered it said something, a `note`, kept on the traveler.
//! Each `take` says what the plant `makes`: the kinds its routings name.
//!
//! Messages are the plant's own: `POST /messages` sends one (`to`, `text`; `about` names the traveler it
//! concerns, kept here and not sent), and a hook's answer may carry `messages`. With a server they go up
//! as `send` and come down as `message`, each acknowledged with `read` once its worker has had it; with
//! none they are delivered to this plant's own workers. A message to a worker a loop works as is given
//! to the `message` hook, with its thread; what the hook replies is sent, and what it decides about a
//! traveler it says itself, as evidence with the traveler's `key`. A plant whose channel is down is a plant the server
//! may give up on: it finds out what is no longer its own when it joins again.
//!
//! `sign-in` signs this machine in to that server by the OAuth device grant.
//! A plant that is signed in dials with its token in `--auth-header`: as
//! `Bearer <token>` in `authorization`, bare in any other header.
// shortcut: no sign-in, so it listens on this machine only; give it tokens before it listens anywhere else.

use factory::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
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
/// Each also gets FACTORY_STEP, FACTORY_KIND and FACTORY_KEY in its environment, and a signed-in
/// plant's get FACTORY_SERVER and FACTORY_TOKEN, to call the server as the plant.
#[derive(Deserialize, Default, Clone)]
struct Commands {
    /// In: step, traveler. Out: verdict, note, evidence. No verdict means not yet.
    perform: Vec<String>,
    /// In: step, traveler, evidence. Out: verdict, note. Any verdict but done overrules the step's.
    check: Vec<String>,
    /// In: traveler. Out: a list of kind and key.
    parts: Vec<String>,
    /// In: message, thread (every message kept of its thread), and traveler and waiting_at (the step it waits at)
    /// where the message is about a traveler. Out: messages (replies), evidence (each with the `key` of a traveler).
    /// Run for a message to one of the workers a loop works as; the message is read once it has run.
    #[serde(default)]
    message: Vec<String>,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str, or: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map_or(or, |v| v.as_str()).to_string();
    let home = std::env::var("HOME").or(std::env::var("USERPROFILE")).unwrap_or(".".into());
    let state_dir = flag("--state-dir", &format!("{home}/.factory"));
    let done = match args.first().map(String::as_str) {
        Some("serve") if args.len() > 1 => serve(&args[1], &state_dir, &flag),
        Some("sign-in") if args.len() > 1 => sign_in::sign_in(&args[1], &state_dir),
        Some("work") => {
            let free = args.iter().enumerate().filter(|(_, a)| *a == "--free").filter_map(|(i, _)| args.get(i + 1)?.split_once('='));
            let free: BTreeMap<String, usize> = free.filter_map(|(name, n)| Some((name.to_string(), n.parse().ok()?))).collect();
            if !flag("--server", "").is_empty() {
                let _ = SERVER.set((flag("--server", ""), state_dir.clone()));
            }
            work(&flag("--url", "http://127.0.0.1:7879"), &flag("--name", "loop"), free)
        }
        _ => Err("usage: harness serve <config.json> [--db factory.db] [--port 7879] [--timeout 60] [--name plant]\n                     [--orders <ws url> --topic <topic>] [--open 2] [--state-dir ~/.factory] [--auth-header authorization]\n       harness sign-in <url> [--state-dir ~/.factory]\n       harness work [--url http://127.0.0.1:7879] [--name loop] [--server <url>] [--state-dir ~/.factory] --free <worker>=<n> ...".into()),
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

// Runs a hook: `input` on its standard input, its standard output read as JSON.
fn run(command: &[String], input: &Value) -> Result<Value, String> {
    let name = command.first().ok_or("no command is configured")?;
    let mut child = Command::new(name);
    // A signed-in plant's hooks may call its server as the plant: FACTORY_SERVER, and FACTORY_TOKEN, fresh each run.
    if let Some((url, state_dir)) = SERVER.get() {
        if let (Ok(base), Some(token)) = (sign_in::base(url), sign_in::token(url, state_dir)) {
            child.env("FACTORY_SERVER", base).env("FACTORY_TOKEN", token);
        }
    }
    let mut child = child
        .args(&command[1..])
        // For a script that would sooner not read JSON.
        .env("FACTORY_STEP", input["step"]["name"].as_str().unwrap_or_default())
        .env("FACTORY_KIND", input["traveler"]["kind"].as_str().unwrap_or_default())
        .env("FACTORY_KEY", input["traveler"]["key"].as_str().unwrap_or_default())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{name}: {e}"))?;
    // A command that reads nothing closes its end early; that is not a failure.
    let _ = child.stdin.take().map(|mut stdin| stdin.write_all(input.to_string().as_bytes()));
    let out = child.wait_with_output().map_err(|e| format!("{name}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{name} ended with {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim()));
    }
    if out.stdout.trim_ascii().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("{name} did not print JSON: {e}"))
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
}

/// The one hook the factory itself asks: what an assembly is made of.
struct Parts<'a>(&'a [String]);

impl Hooks for Parts<'_> {
    fn perform(&mut self, _: &Step, _: &Traveler) -> Vec<Evidence> {
        vec![]
    }

    fn parts(&self, traveler: &Traveler) -> Vec<(String, String)> {
        #[derive(Deserialize)]
        struct Part {
            kind: String,
            key: String,
        }
        if self.0.is_empty() {
            return vec![];
        }
        match run(self.0, &json!({ "traveler": traveler })).and_then(|out| serde_json::from_value::<Vec<Part>>(out).map_err(|e| e.to_string())) {
            Ok(parts) => parts.into_iter().map(|p| (p.kind, p.key)).collect(),
            // shortcut: a parts command that fails reads as "no parts", which sends the listed parts to hold; keep the last good answer if that bites.
            Err(why) => {
                eprintln!("parts of {}: {why}", traveler.key);
                vec![]
            }
        }
    }
}

fn serve(config: &str, state_dir: &str, flag: &dyn Fn(&str, &str) -> String) -> Result<(), String> {
    let (db_path, port, name) = (&flag("--db", "factory.db"), flag("--port", "7879"), flag("--name", "plant"));
    let (orders, topic, header) = (flag("--orders", ""), flag("--topic", ""), flag("--auth-header", "authorization"));
    if !orders.is_empty() {
        let _ = SERVER.set((orders.clone(), state_dir.to_string()));
    }
    let open: usize = flag("--open", "2").parse().map_err(|_| "--open is a number of orders")?;
    let timeout: u64 = flag("--timeout", "60").parse().map_err(|_| "--timeout is a number of seconds")?;
    let text = std::fs::read_to_string(config).map_err(|e| format!("{config}: {e}"))?;
    let settings: Settings = serde_json::from_str(&text).map_err(|e| format!("{config}: {e}"))?;

    let db = rusqlite::Connection::open(db_path).map_err(|e| format!("{db_path}: {e}"))?;
    // orders: the travelers this plant took from the order book, until the book knows they are finished.
    db.execute_batch("CREATE TABLE IF NOT EXISTS travelers (key TEXT PRIMARY KEY, body TEXT NOT NULL); CREATE TABLE IF NOT EXISTS orders (key TEXT PRIMARY KEY);
         CREATE TABLE IF NOT EXISTS messages (n INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT UNIQUE, thread TEXT, about TEXT, out INTEGER NOT NULL, state TEXT NOT NULL, taken INTEGER NOT NULL DEFAULT 0, body TEXT NOT NULL);")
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
    }));
    let listener = TcpListener::bind(format!("127.0.0.1:{port}")).map_err(|e| format!("port {port}: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    std::fs::write(format!("{db_path}.port"), port.to_string()).map_err(|e| format!("{db_path}.port: {e}"))?;
    println!("http://127.0.0.1:{port}");
    if !orders.is_empty() {
        let (up, changes) = mpsc::channel();
        app.lock().unwrap_or_else(|e| e.into_inner()).up = Some(up);
        let (app, state_dir) = (app.clone(), state_dir.to_string());
        std::thread::spawn(move || {
            let mut wait = 1;
            loop {
                let started = std::time::Instant::now();
                // The token is read at every dial, so one refreshed or signed in since is used.
                let auth = sign_in::token(&orders, &state_dir).map(|token| (header.as_str(), token));
                let why = channel(&app, &orders, auth, &topic, open, &changes).unwrap_err();
                eprintln!("orders: {why}");
                // A channel that held for a while starts its waits over.
                wait = if started.elapsed() > Duration::from_secs(60) { 1 } else { (wait * 2).min(30) };
                std::thread::sleep(Duration::from_secs(wait));
            }
        });
    }
    for stream in listener.incoming().flatten() {
        let app = app.clone();
        std::thread::spawn(move || answer(&app, stream));
    }
    Ok(())
}

// One life of the channel to the order book. It only ever ends in an error; the caller dials again.
fn channel(app: &Mutex<App>, url: &str, auth: Option<(&str, String)>, topic: &str, open: usize, changes: &mpsc::Receiver<Value>) -> Result<(), String> {
    use tungstenite::{client::IntoClientRequest, http::header::HeaderName, stream::MaybeTlsStream, Message};
    let mut request = url.into_client_request().map_err(|e| format!("{url}: {e}"))?;
    if let Some((header, token)) = auth {
        let value = if header.eq_ignore_ascii_case("authorization") { format!("Bearer {token}") } else { token };
        let name: HeaderName = header.parse().map_err(|_| format!("{header} is not a header name"))?;
        request.headers_mut().insert(name, value.parse().map_err(|_| "the token cannot go in a header")?);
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

    let lock = || app.lock().unwrap_or_else(|e| e.into_inner());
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
    let mut sending = HashMap::<String, i64>::new();
    loop {
        match socket.read() {
            Ok(Message::Text(text)) => {
                let frame: Value = serde_json::from_str(&text).map_err(|e| format!("a frame that is not JSON: {e}"))?;
                let (reference, event, payload) = (frame[1].as_str().unwrap_or_default(), frame[3].as_str().unwrap_or_default(), &frame[4]);
                match event {
                    "phx_reply" if reference == join && payload["status"] == "ok" => (joined, ask) = (true, true),
                    "phx_reply" if reference == join => return Err(format!("the join of {topic} was refused: {}", payload["response"])),
                    "phx_reply" if sending.contains_key(reference) => {
                        if let Some(n) = sending.remove(reference) {
                            lock().sent(n, payload)?;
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
                    "evidence" => lock().heard(payload)?,
                    "message" => lock().received(payload)?,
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
            // Messages go up as they are queued, and each one a worker has read is acknowledged, so it is not pushed again.
            let (queued, read) = {
                let app = lock();
                (app.messages("out = 1 AND state = 'queued'")?, app.messages("out = 0 AND state = 'read'")?)
            };
            for message in queued {
                let n = message["n"].as_i64().unwrap_or_default();
                if !sending.values().any(|sent| *sent == n) {
                    sending.insert(push(&mut socket, topic, "send", message)?, n);
                }
            }
            for message in read {
                push(&mut socket, topic, "read", json!({ "id": message["id"] }))?;
                lock().db.execute("UPDATE messages SET state = 'acked' WHERE n = ?1", [message["n"].as_i64()]).map_err(|e| e.to_string())?;
            }
        }
        if joined && ask && awaiting.is_empty() {
            ask = false;
            // Said only when it is news: what it holds, what is finished, whether it wants another.
            let asking = lock().asking(open)?;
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
    let parsed = read.and_then(|_| if body.is_empty() { Ok(json!({})) } else { serde_json::from_slice(&body).map_err(|e| e.to_string()) });

    let segments: Vec<&str> = path.split('?').next().unwrap_or("").split('/').filter(|s| !s.is_empty()).collect();
    let (status, out) = match parsed {
        Err(why) => ("400 Bad Request", json!({ "error": format!("the body is not JSON: {why}") })),
        Ok(body) => match app.lock().unwrap_or_else(|e| e.into_inner()).call(method, &segments, &body) {
            Ok(Some(out)) => ("200 OK", out),
            Ok(None) => ("404 Not Found", json!({ "error": "not found" })),
            Err(why) => ("422 Unprocessable Entity", json!({ "error": why })),
        },
    };
    let out = out.to_string();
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
            ("GET", ["messages"]) => json!(self.messages("1 = 1")?),
            // A message to send: `to`, `text`, and `from`, `thread`, `reply_to` where it has them. `about` names the
            // traveler it concerns; it is kept here with the message and is not sent.
            ("POST", ["messages"]) => {
                field(body, "to")?;
                field(body, "text")?;
                let mut sent = body.clone();
                let about = sent.as_object_mut().and_then(|m| m.remove("about")).and_then(|a| a.as_str().map(str::to_string));
                self.db
                    .execute("INSERT INTO messages (thread, about, out, state, body) VALUES (?1, ?2, 1, 'queued', ?3)", rusqlite::params![body["thread"].as_str(), about, sent.to_string()])
                    .map_err(|e| e.to_string())?;
                let n = self.db.last_insert_rowid();
                // With no server to carry it, a message is delivered here, to this plant's own workers.
                if self.up.is_none() {
                    self.sent(n, &json!({"status": "ok", "response": {"id": format!("local-{n}"), "thread": body["thread"].as_str().map_or(format!("local-{n}"), str::to_string)}}))?;
                    let mut wire = self.messages(&format!("n = {n}"))?.remove(0);
                    wire["id"] = json!(format!("local-{n}-in"));
                    self.received(&wire)?;
                }
                json!({ "n": n })
            }
            // Messages to the workers with a free hand, each with its thread. One taken and not read in `timeout` is given again.
            ("POST", ["messages", "pull"]) => {
                let free: BTreeMap<String, usize> = serde_json::from_value(body["free"].clone()).map_err(|e| format!("free: {e}"))?;
                let mut left = free.clone();
                let mut given = vec![];
                for message in self.messages(&format!("out = 0 AND (state = 'new' OR (state = 'taken' AND taken < {}))", now().saturating_sub(self.timeout)))? {
                    let Some(hands) = message["to"].as_str().and_then(|to| left.get_mut(to)).filter(|n| **n > 0) else { continue };
                    *hands -= 1;
                    self.db.execute("UPDATE messages SET state = 'taken', taken = ?1 WHERE n = ?2", rusqlite::params![now(), message["n"].as_i64()]).map_err(|e| e.to_string())?;
                    let thread = match message["thread"].as_str() {
                        Some(thread) => self.messages(&format!("thread = '{}'", thread.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>()))?,
                        None => vec![],
                    };
                    // The traveler it concerns, and the step that traveler waits at, where there are such.
                    let traveler = message["about"].as_str().and_then(|key| self.factory.get(key));
                    let waiting_at = traveler.and_then(|t| match self.factory.at(t) {
                        factory::At::Step(name) => Some(name),
                        _ => None,
                    });
                    given.push(json!({ "message": message, "thread": thread, "traveler": traveler, "waiting_at": waiting_at }));
                }
                json!(given)
            }
            ("POST", ["messages", id, "read"]) => {
                self.db.execute("UPDATE messages SET state = 'read' WHERE id = ?1 AND out = 0", [id]).map_err(|e| e.to_string())?;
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
                if !body["after"].is_null() {
                    traveler.after = serde_json::from_value(body["after"].clone()).map_err(|e| format!("after: {e}"))?;
                }
                json!(self.factory.get(key))
            }
            ("POST", ["pull"]) => {
                let by = field(body, "worker")?;
                let free: BTreeMap<String, usize> = serde_json::from_value(body["free"].clone()).map_err(|e| format!("free: {e}"))?;
                let free: Vec<(&str, usize)> = free.iter().map(|(name, n)| (name.as_str(), *n)).collect();
                self.seen.insert(by.to_string(), now());
                self.release_lost();
                let claimed = self.factory.pull(by, &free, &Parts(&self.hooks.parts));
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
                match body["park"] == true {
                    true => self.factory.park(key, field(body, "run")?)?,
                    false => self.factory.release(key, field(body, "run")?)?,
                }
                json!(self.factory.get(key))
            }
            ("POST", ["travelers", key, "pull_in"]) => {
                self.factory.pull_in(key, body["on"].as_bool().unwrap_or(true))?;
                json!(self.factory.get(key))
            }
            ("POST", ["stations", station, "order"]) => {
                let keys: Vec<String> = serde_json::from_value(body["keys"].clone()).map_err(|e| format!("keys: {e}"))?;
                self.factory.reorder(station, &keys.iter().map(String::as_str).collect::<Vec<_>>());
                json!({})
            }
            _ => return Ok(None),
        };
        self.keep(before)?;
        Ok(Some(out))
    }

    /// The messages kept that match `where_`, oldest first: each as it came or went, with where it stands here.
    fn messages(&self, where_: &str) -> Result<Vec<Value>, String> {
        let mut rows = self.db.prepare(&format!("SELECT n, id, thread, about, out, state, body FROM messages WHERE {where_} ORDER BY n")).map_err(|e| e.to_string())?;
        let found = rows.query_map([], |row| {
            let mut message: Value = serde_json::from_str(&row.get::<_, String>(6)?).unwrap_or(json!({}));
            message["n"] = json!(row.get::<_, i64>(0)?);
            message["id"] = json!(row.get::<_, Option<String>>(1)?);
            message["thread"] = json!(row.get::<_, Option<String>>(2)?);
            message["about"] = json!(row.get::<_, Option<String>>(3)?);
            message["out"] = json!(row.get::<_, i64>(4)? == 1);
            message["state"] = json!(row.get::<_, String>(5)?);
            Ok(message)
        });
        found.and_then(|rows| rows.collect()).map_err(|e| e.to_string())
    }

    /// What the server said of the message `n` it was sent: its id and thread, or why it was refused.
    fn sent(&mut self, n: i64, reply: &Value) -> Result<(), String> {
        let said = &reply["response"];
        let done = match reply["status"] == "ok" {
            true => self.db.execute("UPDATE messages SET state = 'sent', id = ?1, thread = ?2 WHERE n = ?3", rusqlite::params![said["id"].as_str(), said["thread"].as_str(), n]),
            false => self.db.execute("UPDATE messages SET state = ?1 WHERE n = ?2", rusqlite::params![format!("refused: {}", said["reason"].as_str().unwrap_or("no reason given")), n]),
        };
        done.map(|_| ()).map_err(|e| e.to_string())
    }

    /// A message that came for one of this plant's workers. One the server sends again was not acknowledged: it is again.
    fn received(&mut self, wire: &Value) -> Result<(), String> {
        let Some(id) = wire["id"].as_str() else { return Ok(()) };
        let mut body = wire.clone();
        for ours in ["n", "about", "out", "state"] {
            body.as_object_mut().map(|m| m.remove(ours));
        }
        // What it concerns here is what it says it does, else what the message it answers, or its thread, concerned.
        let said = wire["about"].as_str().map(str::to_string);
        let about: Option<String> = said.or_else(|| self
            .db
            .query_row(
                "SELECT about FROM messages WHERE about IS NOT NULL AND (id = ?1 OR thread = ?2) ORDER BY n DESC LIMIT 1",
                rusqlite::params![wire["reply_to"].as_str(), wire["thread"].as_str()],
                |row| row.get(0),
            )
            .ok());
        let new = self
            .db
            .execute("INSERT OR IGNORE INTO messages (id, thread, about, out, state, body) VALUES (?1, ?2, ?3, 0, 'new', ?4)", rusqlite::params![id, wire["thread"].as_str(), about, body.to_string()])
            .map_err(|e| e.to_string())?;
        if new == 0 {
            self.db.execute("UPDATE messages SET state = 'read' WHERE id = ?1 AND state = 'acked'", [id]).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// A traveler, with the step it is to be worked at now, if a run holds it.
    fn view(&self, traveler: &Traveler) -> Value {
        json!({ "traveler": traveler, "step": self.factory.step(&traveler.key) })
    }

    fn bodies(&self) -> HashMap<String, String> {
        self.factory.travelers.iter().map(|t| (t.key.clone(), json!(t).to_string())).collect()
    }

    /// What the plant says to the order book: the orders it holds, those it has
    /// finished, and whether it wants another.
    fn asking(&self, open: usize) -> Result<Value, String> {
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
        Ok(json!({ "plant": self.name, "want": holding.len() < open, "holding": holding, "done": done, "makes": makes }))
    }

    /// What the order book said back: an order to take, and orders that are no longer this plant's.
    fn told(&mut self, asked: &Value, said: &Value) -> Result<(), String> {
        let before = self.bodies();
        let keys = |list: &Value| list.as_array().into_iter().flatten().filter_map(|key| key.as_str().map(str::to_string)).collect::<Vec<_>>();
        // A cancelled order is dropped with its parts: at hold its worker would only send it back to work.
        // Whatever its runs left on disk stays there.
        for key in keys(&said["cancelled"]) {
            self.factory.travelers.retain(|t| t.key != key && t.part_of.as_ref() != Some(&key));
            self.db.execute("DELETE FROM orders WHERE key = ?1", [&key]).map_err(|e| e.to_string())?;
        }
        for key in keys(&asked["done"]) {
            self.db.execute("DELETE FROM orders WHERE key = ?1", [&key]).map_err(|e| e.to_string())?;
        }
        if let (Some(kind), Some(key)) = (said["order"]["kind"].as_str(), said["order"]["key"].as_str()) {
            let first = self.factory.config.latest(kind).and_then(|r| r.operations.first()).map(|op| op.at.clone());
            let placed = self.factory.place(kind, key, &first.ok_or(format!("the order {key} is a {kind}, which this plant has no routing for"))?)?;
            placed.note = said["order"]["note"].as_str().map(str::to_string);
            self.db.execute("INSERT OR IGNORE INTO orders (key) VALUES (?1)", [key]).map_err(|e| e.to_string())?;
        }
        self.keep(before)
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
        self.keep(before)
    }

    // Stamps what the call recorded, saves every traveler it changed, and tells whoever listens.
    fn keep(&mut self, before: HashMap<String, String>) -> Result<(), String> {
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
                self.db
                    .execute("INSERT INTO travelers (key, body) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET body = ?2", [&traveler.key, &body])
                    .map_err(|e| format!("not saved: {e}"))?;
                self.say(json!({ "event": "traveler", "plant": self.name, "at": at, "traveler": traveler }));
            }
        }
        Ok(())
    }

    fn say(&self, event: Value) {
        if let Some(up) = &self.up {
            let _ = up.send(event.clone());
        }
        let _ = self.events.send(event);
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
            let _ = self.factory.release(&key, &run);
        }
    }
}

// ---- work

fn post(url: &str, body: Value) -> Result<Value, String> {
    match ureq::post(url).send_json(body) {
        Ok(response) => response.into_json().map_err(|e| e.to_string()),
        Err(ureq::Error::Status(_, response)) => Err(response.into_string().unwrap_or_default()),
        Err(why) => Err(why.to_string()),
    }
}

fn work(url: &str, name: &str, free: BTreeMap<String, usize>) -> Result<(), String> {
    let config: Value = ureq::get(&format!("{url}/config")).call().map_err(|e| format!("{url}: {e}"))?.into_json().map_err(|e| e.to_string())?;
    let hooks: Commands = serde_json::from_value(json!({ "perform": config["hooks"]["perform"], "check": config["hooks"]["check"], "parts": [], "message": config["hooks"]["message"] })).map_err(|e| e.to_string())?;
    if hooks.perform.is_empty() {
        return Err("the factory has no perform command, so there is nothing a loop can do".into());
    }
    // How many travelers this loop is working, by the worker they were claimed for.
    let busy = Arc::new(Mutex::new(BTreeMap::<String, usize>::new()));
    loop {
        let left: BTreeMap<&String, usize> = {
            let busy = busy.lock().unwrap_or_else(|e| e.into_inner());
            free.iter().map(|(worker, n)| (worker, n.saturating_sub(*busy.get(worker).unwrap_or(&0)))).collect()
        };
        // Pulling with nothing free still says the loop is alive.
        match post(&format!("{url}/pull"), json!({ "worker": name, "free": left })) {
            Err(why) => eprintln!("pull: {why}"),
            Ok(claimed) => {
                for claim in claimed.as_array().cloned().unwrap_or_default() {
                    let station = claim["traveler"]["station"].as_str().unwrap_or_default();
                    let worker = match station {
                        HOLD => config["factory"]["hold"]["worker"].as_str(),
                        _ => config["factory"]["lines"].as_array().into_iter().flatten().flat_map(|l| l["stations"].as_array().into_iter().flatten()).find(|s| s["name"] == station).and_then(|s| s["worker"].as_str()),
                    }
                    .unwrap_or_default()
                    .to_string();
                    *busy.lock().unwrap_or_else(|e| e.into_inner()).entry(worker.clone()).or_default() += 1;
                    let (url, hooks, busy) = (url.to_string(), hooks.clone(), busy.clone());
                    std::thread::spawn(move || {
                        travel(&url, &hooks, claim);
                        *busy.lock().unwrap_or_else(|e| e.into_inner()).entry(worker).or_default() -= 1;
                    });
                }
            }
        }
        // Messages to the workers this loop works as, each handled with one of that worker's free hands.
        if !hooks.message.is_empty() {
            let left: BTreeMap<&String, usize> = {
                let busy = busy.lock().unwrap_or_else(|e| e.into_inner());
                free.iter().map(|(worker, n)| (worker, n.saturating_sub(*busy.get(worker).unwrap_or(&0)))).collect()
            };
            for given in post(&format!("{url}/messages/pull"), json!({ "free": left })).ok().and_then(|g| g.as_array().cloned()).unwrap_or_default() {
                let worker = given["message"]["to"].as_str().unwrap_or_default().to_string();
                *busy.lock().unwrap_or_else(|e| e.into_inner()).entry(worker.clone()).or_default() += 1;
                let (url, hooks, busy) = (url.to_string(), hooks.clone(), busy.clone());
                std::thread::spawn(move || {
                    read(&url, &hooks, given);
                    *busy.lock().unwrap_or_else(|e| e.into_inner()).entry(worker).or_default() -= 1;
                });
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

// Gives one message to the message hook, sends what it replies and records what it decided, then marks the message read.
fn read(url: &str, hooks: &Commands, given: Value) {
    let message = &given["message"];
    let said = match run(&hooks.message, &given) {
        Ok(said) => said,
        // Left unread: it is given again after the timeout.
        Err(why) => return eprintln!("message {}: {why}", message["id"]),
    };
    for mut reply in said["messages"].as_array().cloned().unwrap_or_default() {
        // A reply answers the message, on its thread, to its sender, as the worker it was for, unless it says otherwise.
        for (field, value) in [("reply_to", &message["id"]), ("thread", &message["thread"]), ("to", &message["from"]), ("from", &message["to"])] {
            if reply[field].is_null() {
                reply[field] = value.clone();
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
    let _ = post(&format!("{url}/messages/{}/read", message["id"].as_str().unwrap_or_default()), json!({}));
}

// Works one claimed traveler, step by step, until its run ends or a step is not yet done.
fn travel(url: &str, hooks: &Commands, mut claim: Value) {
    let key = claim["traveler"]["key"].as_str().unwrap_or_default().to_string();
    let run = claim["traveler"]["run"].clone();
    let at = format!("{url}/travelers/{key}");
    // What a step sends is a message about this traveler: the answer finds its way back by that.
    let send = |said: &Value| {
        for mut message in said["messages"].as_array().cloned().unwrap_or_default() {
            message["about"] = json!(key);
            if let Err(why) = post(&format!("{url}/messages"), message) {
                eprintln!("{key}: a message was not sent: {why}");
            }
        }
    };
    while !claim["step"].is_null() {
        let name = claim["step"]["name"].clone();
        // A command that cannot be run, or fails, is an exception: nothing routes it, so the traveler goes to hold.
        let said = run_hook(&hooks.perform, &claim);
        let mut evidence = said["evidence"].as_array().cloned().unwrap_or_default();
        if said["verdict"].is_null() {
            let _ = post(&format!("{at}/evidence"), json!({ "run": run, "evidence": evidence }));
            let _ = post(&format!("{at}/release"), json!({ "run": run, "park": true }));
            // Parked first: an answer that comes at once finds the traveler waiting, not mid-step.
            send(&said);
            return;
        }
        send(&said);
        evidence.push(json!({ "name": name, "verdict": said["verdict"], "note": said["note"].as_str().unwrap_or_default() }));
        if !hooks.check.is_empty() {
            let judged = run_hook(&hooks.check, &json!({ "step": claim["step"], "traveler": claim["traveler"], "evidence": evidence }));
            if judged["verdict"].as_str().is_some_and(|verdict| verdict != DONE) {
                evidence.push(json!({ "name": name, "verdict": judged["verdict"], "note": judged["note"].as_str().unwrap_or_default() }));
            }
        }
        claim = match post(&format!("{at}/evidence"), json!({ "run": run, "evidence": evidence })) {
            Ok(next) => next,
            Err(why) => return eprintln!("{key}: {why}"),
        };
    }
}

fn run_hook(command: &[String], input: &Value) -> Value {
    run(command, input).unwrap_or_else(|why| json!({ "verdict": "error", "note": why }))
}
