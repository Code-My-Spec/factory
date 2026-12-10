//! A page to walk each journey by hand: <http://127.0.0.1:7878>
// shortcut: every action is a GET and the whole state is one in-memory Factory; fine for one person on localhost, not for anything shared.

use factory::journeys::{broken, journeys, Journey, Outside};
use factory::{At, Buffer, Demand, Evidence, Factory, Operation, State, Station, Traveler, DONE, HOLD};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

#[expect(clippy::expect_used, clippy::indexing_slicing, reason = "a busy port ends the page; journeys() is never empty and n is clamped to it")]
fn main() {
    let listener = TcpListener::bind("127.0.0.1:7878").expect("port 7878 is in use");
    println!("http://127.0.0.1:7878");
    let all = journeys();
    let (mut n, mut f, mut msg) = (0, (all[0].start)(), String::new());

    for stream in listener.incoming().flatten() {
        // A browser's idle spare connection must not block the one thread.
        #[expect(clippy::let_underscore_must_use, reason = "without a timeout the page still works, it only waits longer")]
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
        let first = lines.next().unwrap_or_default();
        lines.take_while(|l| !l.is_empty()).for_each(drop);

        let Some(target) = first.split_whitespace().nth(1) else { continue };
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let q = params(query);
        let get = |k: &str| q.iter().find(|(name, _)| name == k).map_or("", |(_, v)| v.as_str());

        let done: Result<String, String> = match path {
            "/" => {
                send(&stream, "200 OK", "", &page(&all, n, &f, &msg));
                continue;
            }
            "/journey" => {
                n = get("n").parse::<usize>().unwrap_or(1).clamp(1, all.len()) - 1;
                f = (all[n].start)();
                Ok(format!("Journey {} loaded.", n + 1))
            }
            "/broken" => Factory::new(broken()).map(|_| "Loaded.".into()),
            "/pull" => {
                let free: Vec<(&str, usize)> = q
                    .iter()
                    .filter_map(|(k, v)| Some((k.strip_prefix("free.")?, v.parse().ok()?)))
                    .collect();
                let got = f.pull(get("loop"), &free, &Outside);
                Ok(if got.is_empty() {
                    "Pulled. Nothing claimed.".into()
                } else {
                    format!("Claimed {}.", got.iter().map(|(k, r)| format!("{k} as {r}")).collect::<Vec<_>>().join(", "))
                })
            }
            "/record" => {
                let run = Some(get("run")).filter(|run| !run.is_empty());
                let verdict = if get("verdict").is_empty() { DONE } else { get("verdict") };
                match get("name") {
                    "" => Err("evidence needs a name".into()),
                    name => f
                        .record(get("key"), run, vec![Evidence::new(name, verdict).note(get("note"))])
                        .map(|()| format!("Recorded {name}: {verdict} on {}.", get("key"))),
                }
            }
            "/release" => f.release(get("key"), get("run")).map(|()| format!("{} released.", get("key"))),
            "/place" => f.place(get("kind"), get("key"), get("station")).map(|t| {
                // After is written key:evidence, comma separated.
                let after = get("after").split(',').filter_map(|pair| pair.trim().split_once(':'));
                t.after.extend(after.map(|(key, name)| (key.to_string(), name.to_string())));
                format!("{} placed at {}.", t.key, t.station)
            }),
            "/top" => {
                f.reorder(get("station"), &[get("key")]);
                Ok(format!("{} moved to the top of {}.", get("key"), get("station")))
            }
            "/pullin" => f.pull_in(get("key"), get("on") == "1").map(|()| match get("on") {
                "1" => format!("{} pulled in.", get("key")),
                _ => format!("{} set aside.", get("key")),
            }),
            _ => {
                send(&stream, "404 Not Found", "", "Not found");
                continue;
            }
        };
        msg = done.unwrap_or_else(|why| format!("Refused: {why}"));
        send(&stream, "303 See Other", "Location: /\r\n", "");
    }
}

fn send(mut stream: &TcpStream, status: &str, headers: &str, body: &str) {
    #[expect(clippy::let_underscore_must_use, reason = "a browser that hung up gets no answer")]
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n{headers}Content-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn params(query: &str) -> Vec<(String, String)> {
    query.split('&').filter_map(|pair| pair.split_once('=')).map(|(k, v)| (decode(k), decode(v))).collect()
}

#[expect(clippy::indexing_slicing, reason = "i < bytes.len() is the loop condition")]
fn decode(s: &str) -> String {
    let (bytes, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 2;
            }
            (b'+', _) => out.push(b' '),
            (byte, _) => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn form(action: &str, hidden: &[(&str, &str)], inner: &str) -> String {
    #[expect(clippy::format_collect, reason = "short HTML; write! would add an ignored Result")]
    let fields: String =
        hidden.iter().map(|(k, v)| format!("<input type=\"hidden\" name=\"{k}\" value=\"{}\">", esc(v))).collect();
    format!("<form action=\"{action}\">{fields}{inner}</form>")
}

const HEAD: &str = r#"<!DOCTYPE html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><title>Factory</title><style>
:root { color-scheme: light dark; font: 15px/1.45 system-ui, sans-serif; }
body { margin: 0 auto; max-width: 90rem; padding: 1rem; }
nav a { display: inline-block; padding: .15rem .55rem; border: 1px solid GrayText; border-radius: 4px; text-decoration: none; }
nav a[aria-current] { background: Highlight; color: HighlightText; }
h1 { font-size: 1.25rem; margin: .8rem 0 0; }
.on, small { color: GrayText; }
.msg { padding: .5rem .75rem; border-left: 4px solid Highlight; background: color-mix(in srgb, Highlight 12%, transparent); }
form { display: inline-flex; gap: .3rem; flex-wrap: wrap; align-items: center; margin: 0; }
.bar { display: flex; gap: .75rem; margin: .5rem 0; }
input { font: inherit; max-width: 7rem; } input[type=number] { width: 3.5rem; }
button { font: inherit; cursor: pointer; }
.board { display: flex; gap: .5rem; overflow-x: auto; align-items: flex-start; padding-bottom: 1rem; }
.col { flex: 0 0 13.5rem; border: 1px solid GrayText; border-radius: 6px; padding: .5rem; display: flex; flex-direction: column; gap: .5rem; }
.col h2 { font-size: 1rem; margin: 0; }
.card { border: 1px solid GrayText; border-left-width: 5px; border-radius: 4px; padding: .4rem; display: flex; flex-direction: column; gap: .3rem; }
.card.working { border-left-color: #c77700; } .card.finished { border-left-color: #2a8a4a; } .card.waiting { border-left-color: #3b6fd4; }
.acts { display: flex; flex-wrap: wrap; gap: .3rem; }
ol { margin: .3rem 0; padding-left: 1.3rem; }
</style></head><body>"#;

#[expect(clippy::indexing_slicing, reason = "n is clamped to the journeys, and every journey's factory has a line with a station")]
fn page(all: &[Journey], n: usize, f: &Factory, msg: &str) -> String {
    let j = &all[n];
    let mut h = String::from(HEAD);

    h += "<nav aria-label=\"Journeys\">Journey ";
    for i in 0..all.len() {
        let current = if i == n { " aria-current=\"true\"" } else { "" };
        h += &format!("<a href=\"/journey?n={}\"{current}>{}</a> ", i + 1, i + 1);
    }
    h += "<a href=\"/broken\">Load a broken config</a></nav>";
    h += &format!("<h1>{}. {}</h1><p class=\"on\">{}</p><ol>", n + 1, esc(j.title), esc(j.on));
    for step in j.steps {
        h += &format!("<li>{}</li>", esc(step));
    }
    h += "</ol>";
    if !msg.is_empty() {
        h += &format!("<p class=\"msg\" role=\"status\">{}</p>", esc(msg));
    }

    let mut pull = String::from("<label>Loop <input name=\"loop\" value=\"loop-a\"></label>");
    for w in &f.config.workers {
        let name = esc(&w.name);
        pull += &format!("<label>{name} free <input type=\"number\" min=\"0\" name=\"free.{name}\" value=\"0\"></label>");
    }
    h += &format!("<div class=\"bar\">{}</div>", form("/pull", &[], &(pull + "<button>Pull</button>")));
    h += &format!(
        "<div class=\"bar\">{}</div>",
        form(
            "/place",
            &[],
            &format!(
                "<label>Kind <input name=\"kind\"></label><label>Key <input name=\"key\"></label>\
                 <label>Station <input name=\"station\" value=\"{}\"></label>\
                 <label>After <input name=\"after\" placeholder=\"key:evidence\"></label><button>Place</button>",
                esc(&f.config.lines[0].stations[0].name)
            )
        )
    );

    for routing in &f.config.routings {
        let ops: Vec<String> = routing.operations.iter().map(says).collect();
        h += &format!("<p class=\"on\"><b>{} v{}</b>: {}</p>", esc(&routing.kind), routing.version, esc(&ops.join(" → ")));
    }

    h += "<div class=\"board\">";
    let hold = Station { name: HOLD.into(), worker: f.config.hold.worker.clone(), ..Default::default() };
    for s in f.config.stations().into_iter().chain([&hold]) {
        h += &format!("<section class=\"col\"><h2>{}</h2><small>{}</small>", esc(&s.name), esc(&about(f, s)));
        let mut here: Vec<&Traveler> = f.travelers.iter().filter(|t| t.station == s.name).collect();
        here.sort_by_key(|t| t.position);
        for t in here {
            h += &card(f, s, t);
        }
        h += "</section>";
    }
    h + "</div></body></html>"
}

// One operation of a routing, in a line.
fn says(op: &Operation) -> String {
    let mut says = op.at.clone();
    if let Some(run) = &op.run {
        says += &format!(" runs {run}");
    }
    for demand in &op.demands {
        says += &match demand {
            Demand::Own(name) => format!(", demands {name}"),
            Demand::Parts(name) => format!(", demands every part's {name}"),
        };
    }
    if !op.produces.is_empty() {
        says += &format!(", produces {}", op.produces.join(" + "));
    }
    for (outcome, to) in &op.on {
        says += &format!(", {outcome} to {to}");
    }
    says
}

// What a station is, in a line: its line, its worker, its room, its gate.
fn about(f: &Factory, s: &Station) -> String {
    let mut says = match f.config.lines.iter().find(|l| l.stations.iter().any(|x| x.name == s.name)) {
        Some(line) => vec![format!("{} line", line.name)],
        None => vec!["off every line".into()],
    };
    if let Some(name) = &s.worker {
        let person = f.config.workers.iter().any(|w| &w.name == name && w.person);
        says.push(format!("{name} ({})", if person { "person" } else { "agent" }));
    }
    match s.buffer {
        Buffer::Size(size) => says.push(format!("buffer {size}")),
        Buffer::All => says.push("takes all, one run".into()),
        Buffer::None => {}
    }
    if s.manual {
        says.push("manual gate".into());
    }
    says.join(" · ")
}

fn card(f: &Factory, s: &Station, t: &Traveler) -> String {
    let state = format!("{:?}", t.state).to_lowercase();
    let mut h = format!(
        "<div class=\"card {state}\"><div><b>{}</b> <small>{} v{} · #{} · {state}</small></div>",
        esc(&t.key),
        esc(&t.kind),
        t.version,
        t.position
    );
    let mut notes = vec![];
    if let Some(run) = &t.run {
        notes.push(format!("run {run}"));
    }
    match f.at(t) {
        At::Step(step) => notes.push(format!("step {step}")),
        At::Ended(outcome) if t.state != State::Finished => notes.push(format!("ended {outcome}")),
        _ => {}
    }
    let missing = f.missing(t);
    if !missing.is_empty() {
        notes.push(format!("missing {}", missing.join(", ")));
    }
    if !t.after.is_empty() {
        let after: Vec<String> = t.after.iter().map(|(key, name)| format!("{key}'s {name}")).collect();
        notes.push(format!("after {}", after.join(", ")));
    }
    if t.pulled_in {
        notes.push("pulled in".into());
    }
    if !notes.is_empty() {
        h += &format!("<small>{}</small>", esc(&notes.join(" · ")));
    }

    h += "<div class=\"acts\">";
    let key = ("key", t.key.as_str());
    let run = t.run.as_deref().unwrap_or("");
    if let Some(step) = f.step(&t.key) {
        // The step's verdicts: done, and each it sends back on.
        let verdicts = [DONE.to_string()].into_iter().chain(step.on.keys().cloned());
        #[expect(clippy::format_collect, reason = "short HTML; write! would add an ignored Result")]
        let buttons: String =
            verdicts.map(|v| format!("<button name=\"verdict\" value=\"{}\">{}: {}</button>", esc(&v), esc(&step.name), esc(&v))).collect();
        h += &form("/record", &[key, ("run", run), ("name", &step.name)], &buttons);
    }
    for name in &missing {
        h += &form("/record", &[key, ("run", run), ("name", name)], &format!("<button>Leave {}</button>", esc(name)));
    }
    h += &form(
        "/record",
        &[key, ("run", run)],
        "<input name=\"name\" aria-label=\"Evidence name\" placeholder=\"evidence\">\
         <input name=\"verdict\" aria-label=\"Verdict\" placeholder=\"done\"><button>Record</button>",
    );
    match (&t.run, &t.held_from) {
        (Some(run), _) => h += &form("/release", &[key, ("run", run)], "<button>Release</button>"),
        (None, Some(from)) => {
            h += &form("/place", &[key, ("kind", &t.kind), ("station", from)], &format!("<button>Return to {}</button>", esc(from)));
        }
        (None, None) => h += &form("/top", &[key, ("station", &s.name)], "<button>To top</button>"),
    }
    let (on, label) = if t.pulled_in { ("0", "Set aside") } else { ("1", "Pull in") };
    h += &form("/pullin", &[key, ("on", on)], &format!("<button>{label}</button>"));
    h += "</div>";

    h += &format!("<details><summary>Traveler ({})</summary><ol>", t.evidence.len());
    for e in &t.evidence {
        let note = if e.note.is_empty() { String::new() } else { format!(" ({})", e.note) };
        let verdict = if e.verdict.is_empty() { String::new() } else { format!(": {}", e.verdict) };
        h += &format!("<li>{} at {}{}{}</li>", esc(&e.name), esc(&e.station), esc(&verdict), esc(&note));
    }
    h + "</ol></details></div>"
}
