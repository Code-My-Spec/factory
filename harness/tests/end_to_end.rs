//! The real binary, both roles, the example config and its shell hooks.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Stop(Child);

impl Drop for Stop {
    fn drop(&mut self) {
        // One that has already ended cannot be killed, and is reaped all the same.
        #[expect(clippy::let_underscore_must_use, reason = "a harness that already ended is what is wanted")]
        let _ = self.0.kill();
        #[expect(clippy::let_underscore_must_use, reason = "nothing more to do for one that cannot be waited on")]
        let _ = self.0.wait();
    }
}

#[expect(clippy::unwrap_used, reason = "test helper: a failure should fail the test loudly")]
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

#[expect(clippy::unwrap_used, reason = "test helper: a failure should fail the test loudly")]
fn harness(args: &[&str]) -> Stop {
    Stop(Command::new(env!("CARGO_BIN_EXE_harness")).args(args).current_dir(env!("CARGO_MANIFEST_DIR")).spawn().unwrap())
}

fn get(url: &str) -> Option<Value> {
    ureq::get(url).call().ok()?.into_json().ok()
}

/// Asks until `ready` says yes, for at most ten seconds.
fn until(url: &str, ready: impl Fn(&Value) -> bool) -> Value {
    let started = Instant::now();
    loop {
        let seen = get(url);
        if let Some(value) = seen.as_ref().filter(|v| ready(v)) {
            return value.clone();
        }
        assert!(started.elapsed() < Duration::from_secs(10), "{url} never got there: {seen:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[expect(clippy::indexing_slicing, reason = "serde_json lookups by key give Null for a missing key, never panic")]
fn at(station: &'static str, state: &'static str) -> impl Fn(&Value) -> bool {
    move |v| v["traveler"]["station"] == station && v["traveler"]["state"] == state
}

/// A server on this machine that answers every JSON body posted to it with what `answer` gives.
#[expect(clippy::unwrap_used, reason = "test helper: a failure should fail the test loudly")]
fn listen(answer: impl Fn(Value) -> Value + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(&stream);
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let out = match reader.read_exact(&mut body).ok().and_then(|()| serde_json::from_slice(&body).ok()) {
                Some(body) => answer(body).to_string(),
                None => "{}".into(),
            };
            #[expect(clippy::let_underscore_must_use, reason = "a client that hung up gets no answer")]
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
        }
    });
    url
}

/// An order book on a Phoenix channel, for one plant. It gives out a lone wheel, then a bike (none when `empty`),
/// and pushes `cancelled` for the bike once `cancel` is set.
#[expect(clippy::unwrap_used, clippy::indexing_slicing, reason = "test helper: a failure should fail the test loudly")]
fn book(asked: Arc<Mutex<Vec<Value>>>, told: Arc<Mutex<Vec<Value>>>, cancel: Arc<Mutex<bool>>, empty: bool) -> String {
    use tungstenite::Message;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}/socket/websocket?vsn=2.0.0", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        let (mut given, mut pushed, mut sent) = (if empty { 2 } else { 0 }, false, 0);
        loop {
            if *cancel.lock().unwrap() && !pushed {
                pushed = true;
                socket.send(Message::text(json!([null, null, "plant:demo", "cancelled", {"keys": ["j"]}]).to_string())).unwrap();
                // Word about a traveler, said twice, as a book that cannot know what was heard would.
                for _ in 0..2 {
                    let word = json!({"key": "lone", "evidence": [{"name": "signed_for", "verdict": "done", "note": "by the customer"}]});
                    socket.send(Message::text(json!([null, null, "plant:demo", "evidence", word]).to_string())).unwrap();
                }
            }
            let Ok(Message::Text(text)) = socket.read() else { continue };
            let frame: Value = serde_json::from_str(&text).unwrap();
            let response = match frame[3].as_str().unwrap() {
                "event" | "floor" => {
                    told.lock().unwrap().push(frame[4].clone());
                    continue;
                }
                "take" => {
                    asked.lock().unwrap().push(frame[4].clone());
                    if given == 0 {
                        // Nudged while its first take is unanswered: it must wait for the answer, not ask again.
                        socket.send(Message::text(json!([null, null, "plant:demo", "order", {}]).to_string())).unwrap();
                        std::thread::sleep(Duration::from_millis(300));
                    }
                    let order = match (frame[4]["want"] == true, given) {
                        (true, 0) => json!({"kind": "wheel", "key": "lone", "note": "for the red tourer"}),
                        (true, 1) => json!({"kind": "bike", "key": "j"}),
                        _ => Value::Null,
                    };
                    given += usize::from(!order.is_null());
                    json!({"order": order, "cancelled": []})
                }
                // The server keeps every message: it says the id it gave it, and pushes it to whom it is for.
                "send" => {
                    sent += 1;
                    json!({"id": format!("m-{sent}"), "thread": "t-1"})
                }
                "read" => {
                    told.lock().unwrap().push(json!({"read": frame[4]["id"]}));
                    continue;
                }
                _ => json!({}),
            };
            let reply = json!([frame[0], frame[1], frame[2], "phx_reply", {"status": "ok", "response": response}]);
            socket.send(Message::text(reply.to_string())).unwrap();
            if frame[3] == "send" {
                // The order the works are to be taken in; the plant has nothing called `gone`.
                socket.send(Message::text(json!([null, null, "plant:demo", "reorder", {"keys": ["gone", "j", "lone"]}]).to_string())).unwrap();
                // The numbers its owner sets, then some with a line it does not have: none of those are taken.
                for numbers in [json!({"minimum": {"orders": 3}, "lines": {"workshop": 2}}), json!({"lines": {"workshop": 9, "nowhere": 1}})] {
                    socket.send(Message::text(json!([null, null, "plant:demo", "numbers", numbers]).to_string())).unwrap();
                }
                let mut kept = frame[4].clone();
                kept["id"] = json!(format!("m-{sent}"));
                // Pushed twice, as at a second join before it was read: it is handled once.
                for _ in 0..2 {
                    socket.send(Message::text(json!([null, null, "plant:demo", "message", kept]).to_string())).unwrap();
                }
            }
        }
    });
    url
}

#[expect(clippy::unwrap_used, clippy::indexing_slicing, reason = "test helper: a failure should fail the test loudly")]
fn example(dir: &std::path::Path, events: &str) -> String {
    let mut config: Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/example/factory.json")).unwrap()).unwrap();
    config["events"] = json!([events]);
    let path = dir.join("factory.json");
    std::fs::write(&path, config.to_string()).unwrap();
    path.to_str().unwrap().to_string()
}

/// Waits, for at most ten seconds, until `ready` says yes.
fn wait(what: &str, ready: impl Fn() -> bool) {
    let started = Instant::now();
    while !ready() {
        assert!(started.elapsed() < Duration::from_secs(10), "never happened: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Somewhere for the events to go, and what arrived there.
#[expect(clippy::unwrap_used, reason = "test helper: a failure should fail the test loudly")]
fn ears() -> (String, Arc<Mutex<Vec<Value>>>) {
    let heard = Arc::new(Mutex::new(Vec::<Value>::new()));
    let ears = Arc::clone(&heard);
    let url = listen(move |event| {
        ears.lock().unwrap().push(event);
        json!({})
    });
    (url, heard)
}

#[test]
fn a_plant_takes_its_orders_from_the_book_and_drops_one_that_is_cancelled() {
    let dir = std::env::temp_dir().join(format!("harness-orders-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("factory.db");
    let (events, heard) = ears();

    // The order book, on a Phoenix channel: one wheel and one bike to give out, and a switch to cancel the bike.
    let asked = Arc::new(Mutex::new(Vec::<Value>::new()));
    let told = Arc::new(Mutex::new(Vec::<Value>::new()));
    let cancel = Arc::new(Mutex::new(false));
    let orders = book(Arc::clone(&asked), Arc::clone(&told), Arc::clone(&cancel), false);

    let _serve = harness(&["serve", &example(&dir, &events), "--db", db.to_str().unwrap(), "--port", "0", "--name", "laptop", "--orders", &orders, "--topic", "plant:demo"]);
    let port_file = dir.join("factory.db.port");
    wait("the port file", || std::fs::read_to_string(&port_file).is_ok_and(|port| !port.is_empty()));
    let url = format!("http://127.0.0.1:{}", std::fs::read_to_string(&port_file).unwrap());
    let _work = harness(&["work", "--url", &url, "--free", "mechanic=1"]);

    // Orders are any grain: a wheel, and a whole bike.
    until(&format!("{url}/travelers/lone"), at("packed", "waiting"));
    until(&format!("{url}/travelers/j"), at("packed", "waiting"));
    // It says what it holds.
    wait("an ask that holds both", || asked.lock().unwrap().iter().any(|a| a["holding"] == json!(["j", "lone"]) && a["plant"] == "laptop" && a["makes"] == json!(["bike", "wheel"])));
    assert_eq!(asked.lock().unwrap().iter().filter(|a| a["holding"] == json!([])).count(), 1, "it asked twice before it was answered");

    // The lone wheel is boxed: the book is told it is done.
    ureq::post(&format!("{url}/travelers/lone/evidence")).send_json(json!({"evidence": [{"name": "boxed"}]})).unwrap();
    wait("lone reported done", || asked.lock().unwrap().iter().any(|a| a["done"] == json!(["lone"])));
    wait("lone no longer reported", || asked.lock().unwrap().last().is_some_and(|a| a["done"] == json!([])));

    // The floor was said as it joined, and each piece as it changed: j waits for its box, and lone is off the floor.
    let floor = told.lock().unwrap().iter().find(|e| !e["lines"].is_null()).cloned().unwrap();
    assert_eq!(floor, json!({"plant": "laptop", "stocks": ["orders", "packed"], "minimum": {}, "pieces": [],
        "lines": [{"name": "workshop", "count": 0, "stations": ["bench"], "takes": ["orders"], "leaves": ["packed"]}]}));
    let piece = |key: &str| told.lock().unwrap().iter().rev().find(|e| e["traveler"]["key"] == key).unwrap()["piece"].clone();
    wait("lone off the floor", || piece("lone").is_null());
    assert_eq!((&piece("j")["station"], &piece("j")["state"], &piece("j")["steps"]), (&json!("packed"), &json!("waiting"), &json!([])));
    let made = told.lock().unwrap().iter().find(|e| e["piece"]["key"] == "j" && e["piece"]["station"] == "bench").unwrap()["piece"]["steps"].clone();
    assert_eq!(made, json!([{"name": "cut", "actor": "mechanic"}, {"name": "measure", "actor": "gauge"}]));

    // Every change was said on the channel too, and the plant asked only when it had news.
    assert!(told.lock().unwrap().iter().any(|e| e["traveler"]["key"] == "lone" && e["plant"] == "laptop"));
    // What whoever ordered it said is kept on the traveler.
    assert_eq!(get(&format!("{url}/travelers/lone")).unwrap()["traveler"]["note"], "for the red tourer");
    let asks = asked.lock().unwrap().len();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(asked.lock().unwrap().len(), asks, "it asked again with nothing new to say");

    // A message goes up to the server, which keeps it. One for a worker no loop here works as waits, unread.
    ureq::post(&format!("{url}/messages")).send_json(json!({"from": "mechanic", "to": "support", "text": "it wobbles"})).unwrap();
    wait("the message came back for support", || get(&format!("{url}/messages")).is_some_and(|all| all == json!([{"id": "m-1", "from": "mechanic", "to": "support", "text": "it wobbles"}])));

    // The book puts the wheel it holds in a new order, and the plant follows with no restart.
    let position = |key: &str| get(&format!("{url}/travelers/{key}")).and_then(|t| t["traveler"]["position"].as_u64());
    wait("j ahead of lone", || position("j") < position("lone"));

    // It goes by the numbers its owner sets from then on, and says its floor again each time.
    let floors = || told.lock().unwrap().iter().filter(|e| !e["lines"].is_null()).map(|f| json!([f["minimum"], f["lines"][0]["count"]])).collect::<Vec<_>>();
    wait("two more floors", || floors().len() == 3);
    assert_eq!(floors()[1..], [json!([{"orders": 3}, 2]), json!([{"orders": 3}, 2])]);
    assert_eq!(get(&format!("{url}/config")).unwrap()["factory"]["lines"][0]["count"], 2);

    // The book cancels the bike: the plant drops it, and says so.
    *cancel.lock().unwrap() = true;
    wait("j dropped", || get(&format!("{url}/travelers")).is_some_and(|all| all.as_array().unwrap().iter().all(|t| t["key"] == "lone")));
    // What the book says about a traveler is recorded on it, once.
    wait("lone signed for", || get(&format!("{url}/travelers/lone")).is_some_and(|t| t["traveler"]["evidence"].as_array().unwrap().iter().filter(|e| e["name"] == "signed_for").count() == 1));
    wait("the drop was posted", || heard.lock().unwrap().iter().any(|e| e["event"] == "dropped" && e["key"] == "j" && e["plant"] == "laptop"));
    let signed = get(&format!("{url}/travelers/lone")).unwrap();
    assert_eq!(signed["traveler"]["evidence"].as_array().unwrap().iter().filter(|e| e["name"] == "signed_for").count(), 1, "said twice, recorded twice");
    #[expect(clippy::let_underscore_must_use, reason = "a temporary directory left behind is harmless")]
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_bike_is_built_from_its_wheel_by_shell_hooks_and_survives_a_restart() {
    let dir = std::env::temp_dir().join(format!("harness-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("factory.db");
    let db = db.to_str().unwrap();
    let (events, heard) = ears();
    let config_path = example(&dir, &events);
    let config_path = config_path.as_str();

    let port = free_port().to_string();
    let url = format!("http://127.0.0.1:{port}");
    let serve = harness(&["serve", config_path, "--db", db, "--port", &port]);
    until(&format!("{url}/config"), |_| true);

    // The bike cannot be started without its wheel. A place the factory cannot make is refused with the reason.
    for (kind, key) in [("bike", "j"), ("wheel", "s1")] {
        ureq::post(&format!("{url}/travelers")).send_json(json!({"kind": kind, "key": key, "station": "orders"})).unwrap();
    }
    ureq::post(&format!("{url}/travelers/j/evidence")).send_json(json!({"evidence": [{"name": "needs", "verdict": "done", "pointer": "s1"}]})).unwrap();
    let refused = ureq::post(&format!("{url}/travelers")).send_json(json!({"kind": "poem", "key": "p", "station": "orders"}));
    assert!(matches!(refused, Err(ureq::Error::Status(422, _))));

    let _work = harness(&["work", "--url", &url, "--name", "loop-a", "--free", "mechanic=1"]);

    // The wheel goes past it, is made by the perform command, and waits to be boxed.
    let s1 = until(&format!("{url}/travelers/s1"), at("packed", "waiting"));
    let evidence = s1["traveler"]["evidence"].as_array().unwrap();
    let said = |name: &str| evidence.iter().filter(|e| e["name"] == name).map(|e| e["verdict"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    // The check command overruled the first measure, so cut ran twice.
    assert_eq!(said("cut"), ["done", "done"]);
    assert_eq!(said("measure"), ["done", "failed", "done"]);
    assert!(evidence.iter().any(|e| e["name"] == "measurements" && e["pointer"] == "reports/measurements.json"));
    assert!(evidence.iter().all(|e| e["at"].as_u64().unwrap() > 0));
    assert_eq!(get(&format!("{url}/travelers/j")).unwrap()["traveler"]["station"], "orders");

    // The outside world says it is boxed. Now the bike is made.
    ureq::post(&format!("{url}/travelers/s1/evidence")).send_json(json!({"evidence": [{"name": "boxed", "verdict": "done", "pointer": "label abc123"}]})).unwrap();
    let j = until(&format!("{url}/travelers/j"), at("packed", "waiting"));

    // Everything was said to whoever listens.
    let started = Instant::now();
    while !heard.lock().unwrap().iter().any(|e| e["traveler"]["key"] == "j" && e["traveler"]["station"] == "packed") {
        assert!(started.elapsed() < Duration::from_secs(10), "the bike reaching packed was never posted");
        std::thread::sleep(Duration::from_millis(50));
    }

    // The travelers are on disk: a factory started again has them as they were.
    drop(serve);
    let port = free_port().to_string();
    let url = format!("http://127.0.0.1:{port}");
    let _serve = harness(&["serve", config_path, "--db", db, "--port", &port]);
    let again = until(&format!("{url}/travelers/j"), |_| true);
    assert_eq!(again["traveler"], j["traveler"]);

    // A loop that pulls naming the runs it works has lost any other its name held: that one waits again.
    ureq::post(&format!("{url}/travelers")).send_json(json!({"kind": "bike", "key": "k", "station": "orders"})).unwrap();
    let claimed: Value = ureq::post(&format!("{url}/pull")).send_json(json!({"worker": "loop-b", "free": {"mechanic": 1}})).unwrap().into_json().unwrap();
    let key = claimed[0]["traveler"]["key"].as_str().unwrap().to_string();
    assert_eq!(get(&format!("{url}/travelers/{key}")).unwrap()["traveler"]["state"], "working");
    ureq::post(&format!("{url}/pull")).send_json(json!({"worker": "loop-b", "free": {}, "working": [claimed[0]["traveler"]["run"]]})).unwrap();
    assert_eq!(get(&format!("{url}/travelers/{key}")).unwrap()["traveler"]["state"], "working");
    ureq::post(&format!("{url}/pull")).send_json(json!({"worker": "loop-b", "free": {}, "working": []})).unwrap();
    assert_eq!(get(&format!("{url}/travelers/{key}")).unwrap()["traveler"]["state"], "waiting");
    #[expect(clippy::let_underscore_must_use, reason = "a temporary directory left behind is harmless")]
    let _ = std::fs::remove_dir_all(&dir);
}

/// Each request the stand-in server was sent: its path and its body.
type Seen = Arc<Mutex<Vec<(String, String)>>>;

/// A stand-in for the server: its OAuth endpoints and its socket, on one address as the real one has them.
/// Gives what each request's form or JSON held, by path, and the `x-plant-token` a socket was dialed with.
#[expect(clippy::unwrap_used, reason = "test helper: a failure should fail the test loudly")]
fn oauth() -> (String, Seen, Arc<Mutex<Option<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let log = Arc::clone(&seen);
    let header = Arc::new(Mutex::new(None::<String>));
    let saw = Arc::clone(&header);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut probe = [0u8; 4];
            if stream.peek(&mut probe).is_ok_and(|_| &probe == b"GET ") {
                let saw = Arc::clone(&saw);
                std::thread::spawn(move || {
                    let socket = tungstenite::accept_hdr(stream, |request: &tungstenite::handshake::server::Request, response| {
                        *saw.lock().unwrap() = request.headers().get("x-plant-token").map(|v| v.to_str().unwrap().to_string());
                        Ok(response)
                    });
                    // Held open until the plant goes away.
                    while socket.as_ref().is_ok_and(|_| true) {
                        std::thread::sleep(Duration::from_millis(200));
                    }
                });
                continue;
            }
            let mut reader = BufReader::new(&stream);
            let (mut first, mut length) = (String::new(), 0);
            reader.read_line(&mut first).unwrap();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let (path, body) = (first.split_whitespace().nth(1).unwrap().to_string(), String::from_utf8_lossy(&body).to_string());
            let polls = log.lock().unwrap().iter().filter(|(p, b)| p == "/oauth/token" && b.contains("device_code")).count();
            let (status, out) = match path.as_str() {
                "/oauth/register" => ("200 OK", json!({"client_id": "client-1", "client_secret": "secret-1"})),
                "/oauth/device/code" => ("200 OK", json!({"device_code": "dev-1", "user_code": "WXYZ", "verification_uri": "http://server/device", "interval": 0})),
                // Not approved the first time it is asked; then a token that has already run out.
                "/oauth/token" if body.contains("device_code") && polls == 0 => ("400 Bad Request", json!({"error": "authorization_pending"})),
                "/oauth/token" if body.contains("device_code") => ("200 OK", json!({"access_token": "first", "refresh_token": "refresh-1", "expires_in": 1})),
                "/oauth/token" if body.contains("refresh-1") => ("200 OK", json!({"access_token": "second", "expires_in": 3600})),
                _ => ("404 Not Found", json!({"error": "not_found"})),
            };
            log.lock().unwrap().push((path, body));
            let out = out.to_string();
            #[expect(clippy::let_underscore_must_use, reason = "a client that hung up gets no answer")]
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
        }
    });
    (url, seen, header)
}

#[test]
fn a_plant_signs_in_by_the_device_grant_and_dials_with_its_token() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("harness-sign-in-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state");
    let (server, seen, header) = oauth();

    let out = Command::new(env!("CARGO_BIN_EXE_harness")).args(["sign-in", &server, "--state-dir", state.to_str().unwrap()]).output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    // The person is told where to go and the code; no token or secret is printed.
    assert!(said.contains("Open http://server/device and enter the code WXYZ") && said.contains("Signed in"), "{said}");
    assert!(!said.contains("first") && !said.contains("secret-1") && !said.contains("refresh-1"), "{said}");

    // The credential is one file, for its owner only.
    let file = std::fs::read_dir(&state).unwrap().next().unwrap().unwrap().path();
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let held: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!((held["access_token"].as_str(), held["client_id"].as_str()), (Some("first"), Some("client-1")));
    // The device id the server was given is a UUID, and the one kept.
    let device = held["device_id"].as_str().unwrap();
    assert_eq!(device.split('-').map(str::len).collect::<Vec<_>>(), [8, 4, 4, 4, 12]);
    assert!(seen.lock().unwrap().iter().any(|(path, body)| path == "/oauth/device/code" && body.contains(device)));

    // The plant dials the same server's socket with a token, refreshed because the first had run out.
    let db = dir.join("factory.db");
    let socket = format!("{}/socket/websocket", server.replace("http://", "ws://"));
    let _serve = harness(&["serve", &example(&dir, "http://127.0.0.1:9/none"), "--db", db.to_str().unwrap(), "--port", "0", "--orders", &socket, "--topic", "plant:demo", "--state-dir", state.to_str().unwrap(), "--auth-header", "x-plant-token"]);
    wait("the channel was dialed with the refreshed token", || header.lock().unwrap().as_deref() == Some("second"));
    assert!(seen.lock().unwrap().iter().any(|(path, body)| path == "/oauth/token" && body.contains("grant_type=refresh_token")));

    // A hook of the signed-in plant is given the server and a token, to call it as the plant.
    let dir2 = dir.join("hooks");
    std::fs::create_dir_all(&dir2).unwrap();
    let mut config: Value = serde_json::from_str(&std::fs::read_to_string(example(&dir2, "http://127.0.0.1:9/none")).unwrap()).unwrap();
    let said = dir2.join("said");
    config["hooks"]["perform"] = json!(["sh", "-c", format!("echo $FACTORY_SERVER $FACTORY_TOKEN > {}; echo '{{\"verdict\": \"done\"}}'", said.display())]);
    std::fs::write(dir2.join("factory.json"), config.to_string()).unwrap();
    let db2 = dir2.join("factory.db");
    let _serve2 = harness(&["serve", dir2.join("factory.json").to_str().unwrap(), "--db", db2.to_str().unwrap(), "--port", "0"]);
    let port_file = dir2.join("factory.db.port");
    wait("the port file", || std::fs::read_to_string(&port_file).is_ok_and(|port| !port.is_empty()));
    let url = format!("http://127.0.0.1:{}", std::fs::read_to_string(&port_file).unwrap());
    ureq::post(&format!("{url}/travelers")).send_json(json!({"kind": "wheel", "key": "r", "station": "bench"})).unwrap();
    let _work = harness(&["work", "--url", &url, "--free", "mechanic=1", "--server", &server, "--state-dir", state.to_str().unwrap()]);
    wait("the hook ran", || said.exists());
    wait("the hook was given the server and the token", || std::fs::read_to_string(&said).is_ok_and(|said| said.trim() == format!("{server} second")));
    #[expect(clippy::let_underscore_must_use, reason = "a temporary directory left behind is harmless")]
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_loop_told_to_end_finishes_the_step_it_is_on_and_the_next_loop_goes_on_from_there() {
    let dir = std::env::temp_dir().join(format!("harness-until-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut config: Value = serde_json::from_str(&std::fs::read_to_string(example(&dir, "http://127.0.0.1:9/none")).unwrap()).unwrap();
    // Cutting takes long enough for the loop to be told to end in the middle of it.
    let (perform, file, cutting) = (dir.join("perform.sh"), dir.join("replaced"), dir.join("cutting"));
    std::fs::write(&perform, format!("#!/bin/sh\n[ \"$FACTORY_STEP\" = cut ] && touch '{}' && sleep 2\nexec sh \"{}/example/perform.sh\"\n", cutting.display(), env!("CARGO_MANIFEST_DIR"))).unwrap();
    config["hooks"]["perform"] = json!(["sh", perform]);
    std::fs::write(dir.join("factory.json"), config.to_string()).unwrap();
    let port = free_port().to_string();
    let url = format!("http://127.0.0.1:{port}");
    let _serve = harness(&["serve", dir.join("factory.json").to_str().unwrap(), "--db", dir.join("factory.db").to_str().unwrap(), "--port", &port]);
    until(&format!("{url}/config"), |_| true);
    let mut old = harness(&["work", "--url", &url, "--name", "old", "--until", file.to_str().unwrap()]);
    ureq::post(&format!("{url}/travelers")).send_json(json!({"kind": "wheel", "key": "w", "station": "orders"})).unwrap();
    wait("the cut started", || cutting.exists());
    std::fs::write(&file, "").unwrap();
    assert!(old.0.wait().unwrap().success());

    // The cut it was on counts, nothing after it was begun, and the wheel is free for another.
    let w = get(&format!("{url}/travelers/w")).unwrap()["traveler"].clone();
    let steps = |w: &Value| w["evidence"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_string()).filter(|n| ["cut", "measure"].contains(&n.as_str())).collect::<Vec<_>>();
    assert_eq!((steps(&w), &w["state"]), (vec!["cut".to_string()], &json!("waiting")));
    std::fs::remove_file(&file).unwrap();
    let _new = harness(&["work", "--url", &url, "--name", "new", "--until", file.to_str().unwrap()]);
    let w = until(&format!("{url}/travelers/w"), at("packed", "waiting"));
    assert_eq!(steps(&w["traveler"])[1], "measure");
}

#[test]
fn a_step_is_stopped_once_its_work_is_sent_elsewhere_and_not_before() {
    let dir = std::env::temp_dir().join(format!("harness-gone-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut config: Value = serde_json::from_str(&std::fs::read_to_string(example(&dir, "http://127.0.0.1:9/none")).unwrap()).unwrap();
    // The first cut never ends by itself within the test.
    let (perform, cutting) = (dir.join("perform.sh"), dir.join("cutting"));
    std::fs::write(&perform, format!("#!/bin/sh\n[ \"$FACTORY_STEP\" = cut ] && [ ! -e '{0}' ] && touch '{0}' && sleep 300\nexec sh \"{1}/example/perform.sh\"\n", cutting.display(), env!("CARGO_MANIFEST_DIR"))).unwrap();
    config["hooks"]["perform"] = json!(["sh", perform]);
    std::fs::write(dir.join("factory.json"), config.to_string()).unwrap();
    let port = free_port().to_string();
    let url = format!("http://127.0.0.1:{port}");
    let _serve = harness(&["serve", dir.join("factory.json").to_str().unwrap(), "--db", dir.join("factory.db").to_str().unwrap(), "--port", &port]);
    until(&format!("{url}/config"), |_| true);
    let _work = harness(&["work", "--url", &url, "--name", "one"]);
    ureq::post(&format!("{url}/travelers")).send_json(json!({"kind": "wheel", "key": "w", "station": "orders"})).unwrap();
    wait("the cut started", || cutting.exists());

    // Asked whether the work is still its own, the step goes on: the work is.
    std::thread::sleep(Duration::from_secs(17));
    assert!(at("bench", "working")(&get(&format!("{url}/travelers/w")).unwrap()));

    // Sent back to the orders, the wheel is made again from there: the worker's one hand is free only once the cut is stopped.
    ureq::post(&format!("{url}/travelers")).send_json(json!({"kind": "wheel", "key": "w", "station": "orders"})).unwrap();
    let started = Instant::now();
    while !get(&format!("{url}/travelers/w")).is_some_and(|w| at("packed", "waiting")(&w)) {
        assert!(started.elapsed() < Duration::from_secs(40), "the cut was never stopped");
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn a_worker_asks_another_by_message_and_finishes_its_work_when_it_is_answered() {
    let dir = std::env::temp_dir().join(format!("harness-messages-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut config: Value = serde_json::from_str(&std::fs::read_to_string(example(&dir, "http://127.0.0.1:9/none")).unwrap()).unwrap();
    // The mechanic's first step asks the foreman and is left unfinished. Every other step is the example's.
    let perform = dir.join("perform.sh");
    std::fs::write(
        &perform,
        format!("#!/bin/sh\nif [ \"$FACTORY_STEP\" = cut ]; then echo '{{\"messages\": [{{\"from\": \"mechanic\", \"to\": \"foreman\", \"text\": \"which spoke for w?\"}}]}}'; else exec sh \"{}/example/perform.sh\"; fi\n", env!("CARGO_MANIFEST_DIR")),
    )
    .unwrap();
    // The foreman answers the mechanic, who says for itself that the wheel's step is done.
    let message = dir.join("message.py");
    std::fs::write(
        &message,
        r#"import json, sys
given = json.load(sys.stdin)
m = given["message"]
if m["to"] == "foreman":
    print(json.dumps({"messages": [{"text": "the long one"}]}))
else:
    assert (m["to"], m["from"], m["reply_to"]) == ("mechanic", "foreman", "m-1"), given
    print(json.dumps({"evidence": [{"key": "w", "name": "cut", "verdict": "done", "note": m["text"]}]}))
"#,
    )
    .unwrap();
    config["hooks"]["perform"] = json!(["sh", perform]);
    config["hooks"]["message"] = json!(["python3", message]);
    std::fs::write(dir.join("factory.json"), config.to_string()).unwrap();
    let db = dir.join("factory.db");
    // With no server there are no messages: they are the server's to keep.
    let _alone = harness(&["serve", dir.join("factory.json").to_str().unwrap(), "--db", dir.join("alone.db").to_str().unwrap(), "--port", "0"]);
    let alone = dir.join("alone.db.port");
    wait("the port file", || std::fs::read_to_string(&alone).is_ok_and(|port| !port.is_empty()));
    let refused = ureq::post(&format!("http://127.0.0.1:{}/messages", std::fs::read_to_string(&alone).unwrap())).send_json(json!({"to": "foreman", "text": "hello"}));
    assert!(matches!(refused, Err(ureq::Error::Status(422, _))));

    let told = Arc::new(Mutex::new(Vec::<Value>::new()));
    let orders = book(Arc::new(Mutex::new(vec![])), Arc::clone(&told), Arc::new(Mutex::new(false)), true);
    let _serve = harness(&["serve", dir.join("factory.json").to_str().unwrap(), "--db", db.to_str().unwrap(), "--port", "0", "--name", "laptop", "--orders", &orders, "--topic", "plant:demo"]);
    let port_file = dir.join("factory.db.port");
    wait("the port file", || std::fs::read_to_string(&port_file).is_ok_and(|port| !port.is_empty()));
    let url = format!("http://127.0.0.1:{}", std::fs::read_to_string(&port_file).unwrap());
    ureq::post(&format!("{url}/travelers")).send_json(json!({"kind": "wheel", "key": "w", "station": "bench"})).unwrap();
    let _work = harness(&["work", "--url", &url, "--free", "mechanic=1", "--free", "foreman=1"]);

    // The wheel is built: the answer came as a message, and the mechanic's own word finished the step.
    until(&format!("{url}/travelers/w"), at("packed", "waiting"));
    let wheel = get(&format!("{url}/travelers/w")).unwrap();
    let cut: Vec<&Value> = wheel["traveler"]["evidence"].as_array().unwrap().iter().filter(|e| e["name"] == "cut").collect();
    assert_eq!((cut.len(), &cut[0]["note"]), (1, &json!("the long one")), "{wheel}");
    // The server was told the step the wheel waited at, parked, for its answer.
    assert!(told.lock().unwrap().iter().any(|said| said["traveler"]["key"] == "w" && said["waits"] == "cut"), "{:?}", told.lock().unwrap());
    // The plant keeps none of it: each message was handled once, and the server told it was read.
    wait("both read", || told.lock().unwrap().iter().filter(|said| !said["read"].is_null()).map(|said| said["read"].to_string()).collect::<std::collections::BTreeSet<_>>().len() == 2);
    assert_eq!(get(&format!("{url}/messages")).unwrap(), json!([]));
    #[expect(clippy::let_underscore_must_use, reason = "a temporary directory left behind is harmless")]
    let _ = std::fs::remove_dir_all(&dir);
}
