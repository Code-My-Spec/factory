#![expect(clippy::assert_is_empty, reason = "assert_eq! against a typed empty array reads worse")]

use factory::journeys::*;
use factory::*;

fn start(n: usize) -> Factory {
    (journeys()[n - 1].start)()
}

/// The keys at `station`, in the factory's order.
fn at(f: &Factory, station: &str) -> Vec<String> {
    let mut here: Vec<&Traveler> = f.travelers.iter().filter(|t| t.station == station).collect();
    here.sort_by_key(|t| t.position);
    here.iter().map(|t| t.key.clone()).collect()
}

fn is(f: &Factory, key: &str) -> (String, State) {
    let t = f.get(key).unwrap();
    (t.station.clone(), t.state)
}

fn here(station: &str, state: State) -> (String, State) {
    (station.to_string(), state)
}

/// Pulls, expecting exactly one claim, and gives its key and run.
fn claim(f: &mut Factory, by: &str, worker: &str) -> (String, String) {
    let mut got = f.pull(by, &[(worker, 1)]);
    assert_eq!(got.len(), 1, "expected one claim for {worker}, got {got:?}");
    got.remove(0)
}

fn say(f: &mut Factory, key: &str, run: &str, name: &str, verdict: &str) {
    f.record(key, Some(run), vec![Evidence::new(name, verdict)]).unwrap();
}

fn step(f: &Factory, key: &str) -> String {
    f.step(key).map_or_else(String::new, |s| s.name)
}

#[test]
fn journey_1_backlog_to_done() {
    let mut f = start(1);
    let (key, run) = claim(&mut f, "loop", "dev");
    assert_eq!(key, "a");
    assert_eq!(at(&f, "backlog"), ["b", "c", "d"]);

    say(&mut f, "a", &run, "work", DONE);
    assert_eq!(is(&f, "a"), here("doing", State::Finished));
    let (key, run) = claim(&mut f, "loop", "reviewer");
    assert_eq!(key, "a");

    say(&mut f, "a", &run, "review", DONE);
    f.pull("loop", &[]);
    assert_eq!(is(&f, "a"), here("done", State::Finished));
    // The traveler says everywhere it came to rest and every step that ended.
    let names: Vec<&str> = f.get("a").unwrap().evidence.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, [ARRIVED, ARRIVED, "work", ARRIVED, "review", ARRIVED]);

    // Never more than the review line carries.
    for _ in 0..5 {
        f.pull("loop", &[("dev", 1), ("reviewer", 1)]);
        assert!(at(&f, "review").len() <= 1);
    }

    let refused = Factory::new(broken()).err().unwrap();
    assert!(refused.contains("routing ticket v1") && refused.contains("nowhere"), "{refused}");
}

#[test]
fn journey_2_rework_hold_and_return() {
    let mut f = start(2);
    let (_, run) = claim(&mut f, "loop", "dev");
    say(&mut f, "a", &run, "work", DONE);
    let (_, run) = claim(&mut f, "loop", "reviewer");
    let position = f.get("a").unwrap().position;

    // The routing sends rejected back to doing, with what the reviewer said.
    f.record("a", Some(&run), vec![Evidence::new("review", "rejected").note("no tests")]).unwrap();
    assert_eq!(is(&f, "a"), here("doing", State::Waiting));
    let arrived = f.get("a").unwrap().evidence.last().unwrap();
    assert_eq!((arrived.verdict.as_str(), arrived.note.as_str()), ("rejected", "no tests"));

    // An outcome the routing does not map is an exception: hold, which remembers where from.
    let (key, run) = claim(&mut f, "loop", "dev");
    assert_eq!(key, "a");
    say(&mut f, "a", &run, "work", "conflicted");
    assert_eq!(is(&f, "a"), here(HOLD, State::Waiting));
    assert_eq!(f.get("a").unwrap().held_from.as_deref(), Some("doing"));

    // Hold fills no buffer: the line keeps moving.
    assert_eq!(claim(&mut f, "loop", "dev").0, "b");

    // The worker dedicated to hold puts it right, and it goes back where it left.
    let (key, run) = claim(&mut f, "loop", "lead");
    assert_eq!(key, "a");
    say(&mut f, "a", &run, "fix", DONE);
    assert_eq!(is(&f, "a"), here("doing", State::Waiting));
    assert_eq!((f.get("a").unwrap().position, f.get("a").unwrap().held_from.clone()), (position, None));
}

#[test]
fn journey_3_two_loops_one_dies() {
    let mut f = start(3);
    let (a, run_a) = claim(&mut f, "loop-a", "dev");
    let (b, _) = claim(&mut f, "loop-b", "dev");
    assert_eq!((a.as_str(), b.as_str()), ("a", "b"));

    f.release("a", &run_a).unwrap();
    assert_eq!(is(&f, "a"), here("doing", State::Waiting));
    let (key, run_new) = claim(&mut f, "loop-b", "dev");
    assert_eq!(key, "a");
    assert_ne!(run_new, run_a);

    // The dead loop's late word is refused.
    assert!(f.record("a", Some(&run_a), vec![Evidence::new("work", DONE)]).is_err());
    assert!(f.release("a", &run_a).is_err());
    assert_eq!(f.get("a").unwrap().state, State::Working);
}

#[test]
fn journey_4_two_kinds_two_routings() {
    let mut f = start(4);
    let got = f.pull("loop", &[("planner", 3)]);
    assert_eq!((at(&f, "sorting"), at(&f, "drawing")), (vec!["i1".to_string(), "i2".into()], vec!["s1".to_string()]));
    for (key, run) in &got {
        f.release(key, run).unwrap();
    }
    while !work(&mut f, "loop", &[("planner", 2), ("mechanic", 1)], &mut Outside).is_empty() {}
    f.pull("loop", &[]);
    assert_eq!(at(&f, "packed"), ["i1", "i2", "s1"]);
    let visited = |key: &str, station: &str| f.get(key).unwrap().evidence.iter().any(|e| e.station == station);
    assert!(!visited("s1", "sorting") && !visited("i1", "drawing") && visited("i1", "sorting"));
}

#[test]
fn journey_5_stock_is_put_in_order_bugs_go_first_and_two_lines_build() {
    let mut f = start(5);
    f.reorder(&["c", "nobody", "a", "b"]);
    assert_eq!(at(&f, "backlog"), ["c", "a", "b"]);
    let (key, run) = claim(&mut f, "loop", "dev");
    assert_eq!(key, "c");

    // A bug came last, and is taken before the backlog, which keeps its order.
    f.place("bug", "x", "bugs").unwrap();
    assert_eq!(claim(&mut f, "loop", "dev").0, "x");
    assert_eq!(at(&f, "backlog"), ["a", "b"]);

    // Two lines build, so two are built, however many devs are free. One leaves for review, and the next comes on.
    assert!(f.pull("loop", &[("dev", 5)]).is_empty());
    say(&mut f, "c", &run, "work", DONE);
    let got = f.pull("loop", &[("dev", 5), ("reviewer", 1)]);
    assert_eq!(got.iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>(), ["a", "c"]);

    // Nothing is worked in a stock, so no routing may run a workflow there.
    let mut config = jira();
    config.routings[0].operations[0].run = Some("build".into());
    assert!(config.validate().unwrap_err().contains("backlog, which is a stock"));

    f.place("ticket", "b", "done").unwrap();
    assert_eq!(is(&f, "b"), here("done", State::Finished));
    assert!(f.place("ticket", "a", "nowhere").is_err());
    assert!(f.place("poem", "p", "backlog").is_err());
}

#[test]
fn journey_6_the_outside_world() {
    let mut f = start(6);
    let mechanic: &[(&str, usize)] = &[("mechanic", 2)];
    work(&mut f, "loop", &[("planner", 2)], &mut Outside);
    assert_eq!(work(&mut f, "loop", mechanic, &mut Outside), ["a", "b"]);

    // Nothing works packed: a waits there for evidence.
    assert!(work(&mut f, "loop", mechanic, &mut Outside).is_empty());
    assert_eq!(is(&f, "a"), here("packed", State::Waiting));
    assert_eq!(f.missing(f.get("a").unwrap()), ["boxed"]);

    f.record("a", None, vec![Evidence::new("boxed", DONE).pointer("label abc123")]).unwrap();
    assert_eq!(is(&f, "a"), here("packed", State::Finished));
    f.pull("loop", &[]);
    assert_eq!(is(&f, "a"), here("shipped", State::Waiting));

    // Evidence that it is already further on moves it there; never back.
    assert_eq!(is(&f, "b"), here("packed", State::Waiting));
    f.record("b", None, vec![Evidence::new("delivered", DONE)]).unwrap();
    assert_eq!(is(&f, "b"), here("shipped", State::Finished));
    f.record("b", None, vec![Evidence::new("boxed", DONE)]).unwrap();
    assert_eq!(is(&f, "b"), here("shipped", State::Finished));
}

#[test]
fn journey_7_the_step_is_worked_out_from_the_evidence() {
    let mut f = start(7);
    work(&mut f, "loop", &[("planner", 2)], &mut Outside);
    let (key, run) = claim(&mut f, "loop", "mechanic");
    assert_eq!((key.as_str(), step(&f, "a").as_str()), ("a", "cut"));
    say(&mut f, "a", &run, "cut", DONE);
    assert_eq!(step(&f, "a"), "measure");

    // A failed measure sends the work back; the old measure no longer counts.
    say(&mut f, "a", &run, "measure", "failed");
    assert_eq!(step(&f, "a"), "cut");
    say(&mut f, "a", &run, "cut", DONE);
    assert_eq!(step(&f, "a"), "measure");
    f.record("a", Some(&run), vec![Evidence::new("measurements", DONE), Evidence::new("measure", DONE)]).unwrap();
    assert_eq!(step(&f, "a"), "inspect");

    // Nothing but the evidence is kept: a new run takes up where the lost one was.
    f.release("a", &run).unwrap();
    let (key, run) = claim(&mut f, "loop", "mechanic");
    assert_eq!((key.as_str(), step(&f, "a").as_str()), ("a", "inspect"));
    say(&mut f, "a", &run, "inspect", DONE);
    assert_eq!(is(&f, "a"), here("bench", State::Finished));

    // Every step done, but what the operation produces was never left.
    let (key, run) = claim(&mut f, "loop", "mechanic");
    assert_eq!(key, "b");
    for name in ["cut", "measure", "inspect"] {
        say(&mut f, "b", &run, name, DONE);
    }
    assert_eq!(is(&f, "b"), here(HOLD, State::Waiting));
    let arrived = f.get("b").unwrap().evidence.last().unwrap();
    assert_eq!((arrived.verdict.as_str(), arrived.note.as_str()), (INSUFFICIENT, "missing evidence: measurements"));
}

#[test]
fn journey_8_a_bike_waits_for_its_wheels() {
    let mut f = start(8);
    let all: &[(&str, usize)] = &[("planner", 1), ("mechanic", 1)];
    // The bike is first in stock, and the wheels go past it.
    while !work(&mut f, "loop", all, &mut Outside).is_empty() {}
    f.pull("loop", &[]);
    assert_eq!((at(&f, "packed"), is(&f, "j")), (vec!["s1".to_string(), "s2".into()], here("orders", State::Finished)));

    // Made is not enough: the bike waits until every wheel is boxed.
    f.record("s1", None, vec![Evidence::new("boxed", DONE)]).unwrap();
    assert!(work(&mut f, "loop", all, &mut Outside).is_empty());
    f.record("s2", None, vec![Evidence::new("boxed", DONE)]).unwrap();
    assert_eq!(work(&mut f, "loop", all, &mut Outside), ["j"]);

    // What it needs may be said again. One that is not in the factory is missing.
    f.place("bike", "k", "orders").unwrap();
    f.record("k", None, vec![Evidence::new(NEEDS, DONE).pointer("s1,s9")]).unwrap();
    assert!(work(&mut f, "loop", all, &mut Outside).is_empty());
    f.record("k", None, vec![Evidence::new(NEEDS, DONE).pointer("s1")]).unwrap();
    assert_eq!(work(&mut f, "loop", all, &mut Outside), ["k"]);

    // What a run says it needs is added to what was said from outside meanwhile, and does not undo it.
    f.place("wheel", "w", "orders").unwrap();
    let (key, run) = claim(&mut f, "loop", "planner");
    f.record(&key, None, vec![Evidence::new(NEEDS, DONE).pointer("s9")]).unwrap();
    f.record(&key, Some(&run), vec![Evidence::new(NEEDS, DONE).pointer("s1")]).unwrap();
    assert_eq!(f.get(&key).unwrap().needs(), ["s1", "s9"]);
    // Said from outside again, it is the whole kit: so a kit can be cleared.
    f.record(&key, None, vec![Evidence::new(NEEDS, DONE)]).unwrap();
    assert!(f.get(&key).unwrap().needs().is_empty());
}

/// An engineer's own world: its measures fail the first time, and its sorter is out.
struct Mine {
    checked: usize,
}

impl Hooks for Mine {
    fn perform(&mut self, step: &Step, traveler: &Traveler) -> Vec<Evidence> {
        match step.name.as_str() {
            "sort" => vec![],
            _ => Outside.perform(step, traveler),
        }
    }

    fn check(&mut self, step: &Step, _: &Traveler, left: &[Evidence]) -> Option<Evidence> {
        self.checked += 1;
        let first_measure = step.name == "measure" && left.iter().any(|e| e.name == "measurements") && self.checked <= 2;
        first_measure.then(|| Evidence::new("measure", "failed").note("the wheel is out of true"))
    }
}

#[test]
fn journey_9_an_engineer_plugs_in_their_own_world() {
    let mut f = start(9);
    let mut mine = Mine { checked: 0 };
    // A step that is not yet done gives the traveler back, parked: no worker is spent asking again
    // until someone outside has said something about it.
    assert_eq!(work(&mut f, "loop", &[("planner", 1)], &mut mine), ["a"]);
    assert_eq!(is(&f, "a"), here("sorting", State::Waiting));
    assert!(work(&mut f, "loop", &[("planner", 1)], &mut mine).is_empty());

    // The routing changes. The traveler on the line keeps the version it was issued from.
    let mut f = Factory::load(shop_v2(), f.travelers).unwrap();
    f.place("repair", "b", "orders").unwrap();
    assert_eq!((f.get("a").unwrap().version, f.get("b").unwrap().version), (1, 2));

    // The check overrules the step: cut and measure run twice for b.
    assert_eq!(work(&mut f, "loop", &[("mechanic", 1)], &mut mine), ["b"]);
    assert_eq!(is(&f, "b"), here("bench", State::Finished));
    let b = f.get("b").unwrap();
    assert_eq!(b.evidence.iter().filter(|e| e.name == "cut").count(), 2);
    assert!(!b.evidence.iter().any(|e| e.station == "sorting"));
    assert_eq!(is(&f, "a"), here("sorting", State::Waiting));

    // Word from outside puts it back in front of its worker. A run is never named twice, even by a factory loaded again.
    f.record("a", None, vec![Evidence::new("sorter", "back")]).unwrap();
    let (_, run) = claim(&mut f, "loop", "planner");
    assert!(!f.travelers.iter().flat_map(|t| &t.evidence).any(|e| e.run.as_deref() == Some(run.as_str())));
}

/// An inspector who is a person: their verdict comes from outside.
struct Inspected;

impl Hooks for Inspected {
    fn perform(&mut self, step: &Step, traveler: &Traveler) -> Vec<Evidence> {
        match step.name.as_str() {
            "inspect" => vec![],
            _ => Outside.perform(step, traveler),
        }
    }
}

#[test]
fn a_work_asked_to_be_held_stops_when_the_step_it_is_on_ends() {
    let mut f = Factory::new(shop()).unwrap();
    f.place("repair", "a", "bench").unwrap();
    let (key, run) = claim(&mut f, "loop", "mechanic");
    let on = step(&f, &key);
    f.record(&key, None, vec![Evidence::new(HOLD, "held").note("a fix is coming")]).unwrap();
    assert_eq!((is(&f, "a"), step(&f, "a")), (here("bench", State::Working), on.clone()), "it was stopped in the middle of a step");
    say(&mut f, &key, &run, &on, DONE);
    assert_eq!(is(&f, "a"), here(HOLD, State::Waiting));
    let last = f.get("a").unwrap().evidence.last().unwrap();
    assert_eq!((last.verdict.as_str(), last.note.as_str()), ("held", "a fix is coming"));

    // Sent on, it goes back where it was, and is not held for the same word again.
    f.record("a", None, vec![Evidence::new("resolve", DONE)]).unwrap();
    f.place("repair", "a", "bench").unwrap();
    assert_eq!(work(&mut f, "loop", &[("mechanic", 1)], &mut Inspected), ["a"]);
    assert_eq!(is(&f, "a"), here("bench", State::Waiting));

    // One parked for someone outside is in no step: it is held at once.
    f.record("a", None, vec![Evidence::new(HOLD, "held")]).unwrap();
    assert_eq!(is(&f, "a"), here(HOLD, State::Waiting));
}

#[test]
fn word_from_outside_ends_a_workflow_no_worker_is_in() {
    let mut f = Factory::new(shop()).unwrap();
    f.place("repair", "a", "bench").unwrap();
    // The inspection waits on someone outside: the repair is parked at the bench, and no mechanic is given it.
    assert_eq!(work(&mut f, "loop", &[("mechanic", 1)], &mut Inspected), ["a"]);
    assert_eq!(is(&f, "a"), here("bench", State::Waiting));
    assert!(f.pull("loop", &[("mechanic", 1)]).is_empty());

    // Parked, it takes no mechanic's place: the next repair comes to the bench and is worked while it waits.
    f.place("repair", "b", "sorting").unwrap();
    work(&mut f, "loop", &[("planner", 1), ("mechanic", 1)], &mut Inspected);
    work(&mut f, "loop", &[("planner", 1), ("mechanic", 1)], &mut Inspected);
    assert_eq!(is(&f, "b"), here("bench", State::Waiting));
    assert!(f.get("b").unwrap().parked, "b was not worked at the bench");

    // Being told what else it needs answers nothing: it is still parked.
    f.record("a", None, vec![Evidence::new(NEEDS, DONE).pointer("b")]).unwrap();
    assert!(f.get("a").unwrap().parked);

    // Rejected: back to the mechanic's step, so a mechanic is given it again, and it comes to inspection again.
    f.record("a", None, vec![Evidence::new("inspect", "rejected")]).unwrap();
    assert_eq!(work(&mut f, "loop", &[("mechanic", 1)], &mut Inspected), ["a"]);
    assert_eq!(is(&f, "a"), here("bench", State::Waiting));

    // Approved: the workflow is over with no worker in it, and the repair is finished where it is.
    f.record("a", None, vec![Evidence::new("inspect", DONE)]).unwrap();
    assert_eq!(is(&f, "a"), here("bench", State::Finished));
}

#[test]
fn a_work_holds_its_line_while_it_waits() {
    let mut config = shop();
    config.lines[1].count = 1;
    let mut f = Factory::new(config).unwrap();
    for key in ["a", "b"] {
        f.place("repair", key, "sorting").unwrap();
    }
    let all: &[(&str, usize)] = &[("planner", 5), ("mechanic", 5)];
    work(&mut f, "loop", all, &mut Inspected);
    // a waits at the bench on an inspector from outside. The one workshop line is its own until that is said.
    assert_eq!(work(&mut f, "loop", all, &mut Inspected), ["a"]);
    assert!(work(&mut f, "loop", all, &mut Inspected).is_empty());
    assert_eq!(is(&f, "b"), here("sorting", State::Finished));
    f.record("a", None, vec![Evidence::new("inspect", DONE)]).unwrap();
    assert_eq!(work(&mut f, "loop", all, &mut Inspected), ["b"]);
}

#[test]
fn a_work_parked_at_a_step_the_line_lost_is_worked_again_when_the_factory_starts() {
    let mut f = Factory::new(shop()).unwrap();
    f.place("repair", "a", "bench").unwrap();
    work(&mut f, "loop", &[("mechanic", 1)], &mut Inspected);
    // The same line: it still waits on the inspection.
    let f = Factory::load(shop(), f.travelers).unwrap();
    assert!(f.get("a").unwrap().parked);
    // The line no longer inspects: nothing would ever come for it, so it is not parked.
    let mut line = shop();
    for workflow in &mut line.workflows {
        workflow.steps.retain(|step| step.name != "inspect");
    }
    let f = Factory::load(line.clone(), f.travelers).unwrap();
    assert!(!f.get("a").unwrap().parked);
    // It was the last step, so the work is finished where it is, and goes on.
    assert_eq!(is(&f, "a"), here("bench", State::Finished));

    // So is one sent back by the step the line lost, and one whose run is let go after the line changed.
    let mut f = Factory::new(shop()).unwrap();
    f.place("repair", "a", "bench").unwrap();
    let (_, run) = claim(&mut f, "loop", "mechanic");
    f.record("a", Some(&run), vec![Evidence::new("cut", DONE), Evidence::new("measurements", DONE), Evidence::new("measure", DONE)]).unwrap();
    let mut held = Factory::load(line.clone(), f.travelers.clone()).unwrap();
    held.release("a", &run).unwrap();
    assert_eq!(is(&held, "a"), here("bench", State::Finished));
    f.record("a", Some(&run), vec![Evidence::new("inspect", "rejected")]).unwrap();
    f.release("a", &run).unwrap();
    assert_eq!(is(&f, "a"), here("bench", State::Waiting));
    assert_eq!(is(&Factory::load(line, f.travelers).unwrap(), "a"), here("bench", State::Finished));
}

#[test]
fn a_step_past_its_limit_or_the_same_failure_three_times_ends_stuck() {
    // The same failure, three times running.
    let mut f = start(7);
    work(&mut f, "loop", &[("planner", 1)], &mut Outside);
    let (_, run) = claim(&mut f, "loop", "mechanic");
    for _ in 0..2 {
        say(&mut f, "a", &run, "cut", DONE);
        say(&mut f, "a", &run, "measure", "failed");
        assert_eq!(step(&f, "a"), "cut");
    }
    say(&mut f, "a", &run, "cut", DONE);
    say(&mut f, "a", &run, "measure", "failed");
    assert_eq!(is(&f, "a"), here(HOLD, State::Waiting));
    assert_eq!(f.get("a").unwrap().evidence.last().unwrap().verdict, STUCK);

    // A step worked as often as its limit allows, each failure a new one.
    let mut f = start(7);
    let cut = f.config.workflows.iter_mut().flat_map(|w| &mut w.steps).find(|s| s.name == "cut").unwrap();
    cut.limit = 2;
    work(&mut f, "loop", &[("planner", 1)], &mut Outside);
    let (_, run) = claim(&mut f, "loop", "mechanic");
    for why in ["too long", "too short"] {
        say(&mut f, "a", &run, "cut", DONE);
        f.record("a", Some(&run), vec![Evidence::new("measure", "failed").note(why)]).unwrap();
    }
    assert_eq!(is(&f, "a"), here(HOLD, State::Waiting));
    assert_eq!(f.get("a").unwrap().evidence.last().unwrap().verdict, STUCK);
}

#[test]
fn a_line_works_only_to_keep_the_stock_it_fills_at_its_minimum() {
    let mut config = Config {
        stocks: vec!["backlog".into(), "ready".into(), "done".into()],
        minimum: [("ready".to_string(), 2)].into(),
        lines: vec![line("interview", 3, vec![station("talk", "asker")]), line("build", 1, vec![station("make", "dev")])],
        workers: vec![worker("asker", true), worker("dev", false)],
        workflows: vec![workflow("talk", vec![Step { name: "talk".into(), ..Step::default() }]), workflow("make", vec![Step { name: "make".into(), ..Step::default() }])],
        routings: vec![routing("journey", 1, vec![op("backlog", None), op("talk", Some("talk")), op("ready", None), Operation { kit: Some("made".into()), ..op("make", Some("make")) }, op("done", None)])],
        ..Config::default()
    };
    let mut f = Factory::new(config.clone()).unwrap();
    let ten: Vec<String> = (0..10).map(|n| format!("j{n}")).collect();
    for key in &ten {
        f.place("journey", key, "backlog").unwrap();
    }
    let ask = |f: &mut Factory| f.pull("loop", &[("asker", 9)]);
    let talked = |f: &mut Factory, claims: Vec<(String, String)>| claims.iter().for_each(|(key, run)| say(f, key, run, "talk", DONE));
    let keys = |claims: &[(String, String)]| claims.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>();

    // Three could be asked at once, but two are wanted: what is on its way counts, and so does what is there.
    let two = ask(&mut f);
    assert_eq!(keys(&two), ["j0", "j1"]);
    assert!(ask(&mut f).is_empty());
    talked(&mut f, two);
    assert!(ask(&mut f).is_empty());
    assert_eq!((at(&f, "ready").len(), at(&f, "backlog").len()), (2, 8));

    // One is taken to be built, and the next is asked about.
    let (key, run) = claim(&mut f, "loop", "dev");
    assert_eq!(key, "j0");
    let one = ask(&mut f);
    assert_eq!(keys(&one), ["j2"]);
    talked(&mut f, one);
    assert!(ask(&mut f).is_empty());

    // Pulled in by hand, one goes on though the stock is full.
    f.record("j7", None, vec![Evidence::new(PULLED, DONE)]).unwrap();
    let pulled = ask(&mut f);
    assert_eq!(keys(&pulled), ["j7"]);
    talked(&mut f, pulled);
    f.pull("loop", &[]);
    assert_eq!(at(&f, "ready"), ["j1", "j2", "j7"]);

    // Work that still needs other work is no stock: with two of the three blocked, one more is asked about.
    for key in ["j1", "j2"] {
        f.record(key, None, vec![Evidence::new(NEEDS, DONE).pointer("j9")]).unwrap();
    }
    assert_eq!(keys(&ask(&mut f)), ["j3"]);
    assert!(ask(&mut f).is_empty());
    say(&mut f, "j0", &run, "make", DONE);
    assert_eq!(claim(&mut f, "loop", "dev").0, "j7");

    // A minimum of none is by hand only. One on a stock nothing takes from would stop its line for good.
    config.minimum = [("ready".to_string(), 0)].into();
    let mut f = Factory::new(config.clone()).unwrap();
    f.place("journey", "a", "backlog").unwrap();
    assert!(ask(&mut f).is_empty());
    f.record("a", None, vec![Evidence::new(PULLED, DONE)]).unwrap();
    assert_eq!(keys(&ask(&mut f)), ["a"]);
    config.minimum = [("done".to_string(), 2)].into();
    assert!(config.validate().unwrap_err().contains("minimum done"));
}

#[test]
fn work_under_way_goes_from_line_to_line_whatever_the_stock_ahead_holds() {
    let step = |name: &str| workflow(name, vec![Step { name: name.into(), ..Step::default() }]);
    let config = Config {
        stocks: vec!["backlog".into(), "ready".into(), "done".into()],
        minimum: [("ready".to_string(), 1)].into(),
        lines: vec![line("specify", 1, vec![station("write", "pm")]), line("plan", 1, vec![station("plan", "architect")])],
        workers: vec![worker("pm", false), worker("architect", false)],
        workflows: vec![step("write"), step("plan")],
        routings: vec![routing("story", 1, vec![op("backlog", None), op("write", Some("write")), op("plan", Some("plan")), op("ready", None), op("done", None)])],
        ..Config::default()
    };
    let mut f = Factory::new(config).unwrap();
    f.place("story", "a", "backlog").unwrap();
    f.place("story", "b", "backlog").unwrap();
    let (key, run) = claim(&mut f, "loop", "pm");
    say(&mut f, &key, &run, "write", DONE);
    // It is itself the one the stock is waiting for: it is not held back on the line, and no other is begun.
    assert_eq!(claim(&mut f, "loop", "architect").0, "a");
    assert!(f.pull("loop", &[("pm", 1)]).is_empty());
}

#[test]
fn a_standing_order_is_issued_when_the_same_evidence_has_come_out_the_same_way_so_many_times_running() {
    let config = Config {
        stocks: vec!["ready".into(), "done".into()],
        lines: vec![line("build", 1, vec![station("make", "dev")])],
        workers: vec![worker("dev", false)],
        workflows: vec![workflow("make", vec![Step { name: "make".into(), ..Step::default() }])],
        routings: vec![
            routing("order", 1, vec![op("ready", None), op("make", Some("make")), op("done", None)]),
            routing("oil", 1, vec![op("ready", None), op("make", Some("make")), op("done", None)]),
        ],
        standing: vec![Standing { kind: "oil".into(), on: "noise".into(), verdict: "over".into(), times: 2 }],
        ..Config::default()
    };
    let mut f = Factory::new(config.clone()).unwrap();
    let oils = |f: &Factory| f.travelers.iter().filter(|t| t.kind == "oil").map(|t| t.key.clone()).collect::<Vec<_>>();
    let mut clock = 0;
    // One more work is done, and says how loud the machine was. The engine has no clock: its holder stamps.
    let mut heard = |f: &mut Factory, verdict: &str| {
        clock += 1;
        let key = format!("o{clock}");
        f.place("order", &key, "done").unwrap();
        f.record(&key, None, vec![Evidence { at: clock, ..Evidence::new("noise", verdict).note("squeaks at the hinge") }]).unwrap();
        f.pull("loop", &[]);
        clock
    };
    // One loud day is no trend.
    for verdict in ["over", "ok", "over"] {
        heard(&mut f, verdict);
        assert!(oils(&f).is_empty());
    }
    heard(&mut f, "over");
    assert_eq!(oils(&f), ["oil-1"]);
    let oil = f.get("oil-1").unwrap();
    assert!(oil.has(ISSUED) && oil.note.as_deref() == Some("squeaks at the hinge"), "{oil:?}");

    // Still loud while it is open: no other is ordered. Once it is done, what was said before its end is not counted.
    heard(&mut f, "over");
    let now = heard(&mut f, "over");
    assert_eq!(oils(&f), ["oil-1"]);
    let (key, run) = claim(&mut f, "loop", "dev");
    f.record(&key, Some(&run), vec![Evidence { at: now, ..Evidence::new("make", DONE) }]).unwrap();
    f.pull("loop", &[]);
    f.pull("loop", &[]);
    assert_eq!(is(&f, "oil-1"), here("done", State::Finished));
    heard(&mut f, "over");
    assert_eq!(oils(&f), ["oil-1"]);
    heard(&mut f, "over");
    assert_eq!(oils(&f), ["oil-1", "oil-2"]);

    for wrong in [Standing { times: 0, ..config.standing[0].clone() }, Standing { on: String::new(), ..config.standing[0].clone() }, Standing { kind: "paint".into(), ..config.standing[0].clone() }] {
        assert!(Config { standing: vec![wrong], ..config.clone() }.validate().unwrap_err().contains("standing order"));
    }
}

#[test]
fn a_work_keeps_the_line_it_is_on_until_it_leaves_it() {
    let step = |name: &str| workflow(name, vec![Step { name: name.into(), ..Step::default() }]);
    let config = Config {
        stocks: vec!["ready".into(), "done".into()],
        lines: vec![line("shop", 2, vec![station("bench", "dev"), station("paint", "dev")])],
        workers: vec![worker("dev", false)],
        workflows: vec![step("make"), step("paint")],
        routings: vec![routing("bike", 1, vec![op("ready", None), op("bench", Some("make")), op("paint", Some("paint")), op("done", None)])],
        ..Config::default()
    };
    let mut f = Factory::new(config).unwrap();
    for key in ["a", "b", "c", "d"] {
        f.place("bike", key, "ready").unwrap();
    }
    let on = |f: &Factory, key: &str| f.get(key).unwrap().line;
    let runs = f.pull("loop", &[("dev", 2)]);
    assert_eq!([on(&f, "a"), on(&f, "b"), on(&f, "c")], [1, 2, 0]);

    // From station to station on the line, and given back by a worker that went away, it is where it was.
    say(&mut f, "a", &runs[0].1, "make", DONE);
    f.release("b", &runs[1].1).unwrap();
    let runs = f.pull("loop", &[("dev", 2)]);
    assert_eq!((f.get("a").unwrap().station.as_str(), on(&f, "a"), on(&f, "b")), ("paint", 1, 2));

    // Done, or held, it leaves its line to the next.
    let run = |key: &str| runs.iter().find(|(k, _)| k == key).unwrap().1.clone();
    say(&mut f, "a", &run("a"), "paint", DONE);
    f.record("b", Some(&run("b")), vec![Evidence::new("make", "broken")]).unwrap();
    assert_eq!(f.get("b").unwrap().station, HOLD);
    let next = f.pull("loop", &[("dev", 2)]);
    assert_eq!([on(&f, "a"), on(&f, "b"), on(&f, "c"), on(&f, "d")], [0, 0, 1, 2]);

    // Sent back when both lines have a work, one of them parked, it waits for a line.
    f.park("c", &next[0].1).unwrap();
    f.place("bike", "b", "bench").unwrap();
    assert!(f.pull("loop", &[("dev", 2)]).is_empty());
    say(&mut f, "d", &next[1].1, "make", DONE);
    let painting = f.pull("loop", &[("dev", 2)]);
    assert_eq!((painting.len(), painting[0].0.as_str()), (1, "d"));
    say(&mut f, "d", &painting[0].1, "paint", DONE);
    assert_eq!((f.pull("loop", &[("dev", 2)])[0].0.as_str(), on(&f, "b")), ("b", 2));
}
