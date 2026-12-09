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
    let mut got = f.pull(by, &[(worker, 1)], &Outside);
    assert_eq!(got.len(), 1, "expected one claim for {worker}, got {got:?}");
    got.remove(0)
}

fn say(f: &mut Factory, key: &str, run: &str, name: &str, verdict: &str) {
    f.record(key, Some(run), vec![Evidence::new(name, verdict)]).unwrap();
}

fn step(f: &Factory, key: &str) -> String {
    f.step(key).map(|s| s.name).unwrap_or_default()
}

#[test]
fn journey_1_backlog_to_landed() {
    let mut f = start(1);
    // One pull settles the line: one free slot pulls through every station behind it.
    let (key, run) = claim(&mut f, "loop", "dev");
    assert_eq!(key, "a");
    assert_eq!((at(&f, "todo"), at(&f, "backlog")), (vec!["b".to_string(), "c".into()], vec!["d".to_string()]));

    say(&mut f, "a", &run, "work", DONE);
    assert_eq!(is(&f, "a"), here("doing", State::Finished));
    let (key, run) = claim(&mut f, "loop", "reviewer");
    assert_eq!(key, "a");

    say(&mut f, "a", &run, "review", DONE);
    f.pull("loop", &[], &Outside);
    assert_eq!(is(&f, "a"), here("done", State::Finished));
    // The traveler says everywhere it came to rest and every step that ended.
    let names: Vec<&str> = f.get("a").unwrap().evidence.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, [ARRIVED, ARRIVED, ARRIVED, "work", ARRIVED, "review", ARRIVED]);

    // Never over a buffer.
    for _ in 0..5 {
        f.pull("loop", &[("dev", 1), ("reviewer", 1)], &Outside);
        assert!(at(&f, "todo").len() <= 2 && at(&f, "review").len() <= 1);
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
    // Triage takes everything, as one run; the story goes to interview.
    let got = f.pull("loop", &[("product_manager", 2)], &Outside);
    assert_eq!(at(&f, "triage"), ["i1", "i2"]);
    assert_eq!(at(&f, "interview"), ["s1"]);
    let run = |key: &str| got.iter().find(|(k, _)| k == key).unwrap().1.clone();
    assert_eq!(run("i1"), run("i2"));
    assert_ne!(run("i1"), run("s1"));

    for (key, run) in &got {
        let _ = f.release(key, run);
    }
    while !work(&mut f, "loop", &[("product_manager", 2), ("coder", 1)], &mut Outside).is_empty() {}
    f.pull("loop", &[], &Outside);
    assert_eq!(at(&f, "dev"), ["i1", "i2", "s1"]);
    let visited = |key: &str, station: &str| f.get(key).unwrap().evidence.iter().any(|e| e.station == station);
    assert!(!visited("s1", "triage") && !visited("i1", "interview") && visited("i1", "triage"));
}

#[test]
fn journey_5_a_person_runs_the_board() {
    let mut f = start(5);
    // The gate on todo lets nothing in that nobody pulled in.
    assert!(f.pull("loop", &[("dev", 1)], &Outside).is_empty());
    assert!(at(&f, "todo").is_empty());

    f.reorder("backlog", &["c"]);
    assert_eq!(at(&f, "backlog"), ["c", "a", "b"]);
    f.pull_in("c", true).unwrap();
    f.pull_in("b", true).unwrap();
    assert_eq!(claim(&mut f, "loop", "dev").0, "c");
    assert_eq!((at(&f, "todo"), at(&f, "backlog")), (vec!["b".to_string()], vec!["a".to_string()]));

    // A traveler being worked cannot be set aside.
    assert!(f.pull_in("c", false).is_err());

    f.place("ticket", "a", "done").unwrap();
    assert_eq!(is(&f, "a"), here("done", State::Finished));
    assert!(f.place("ticket", "a", "nowhere").is_err());
    assert!(f.place("poem", "p", "backlog").is_err());
}

#[test]
fn journey_6_the_outside_world_and_another_traveler() {
    let mut f = start(6);
    let coder: &[(&str, usize)] = &[("coder", 2)];
    work(&mut f, "loop", &[("product_manager", 1)], &mut Outside);
    // b is after a's landed: it does not move, however much room there is.
    assert_eq!(work(&mut f, "loop", coder, &mut Outside), ["a"]);
    assert_eq!(is(&f, "b"), here("backlog", State::Finished));

    // Nothing works dev: a waits there for evidence.
    assert!(work(&mut f, "loop", coder, &mut Outside).is_empty());
    assert_eq!(is(&f, "a"), here("dev", State::Waiting));
    assert_eq!(f.missing(f.get("a").unwrap()), ["landed"]);

    f.record("a", None, vec![Evidence::new("landed", DONE).pointer("commit abc123")]).unwrap();
    assert_eq!(is(&f, "a"), here("dev", State::Finished));
    assert_eq!(work(&mut f, "loop", &[("product_manager", 1)], &mut Outside), ["b"]);
    assert_eq!(work(&mut f, "loop", coder, &mut Outside), ["b"]);
    assert_eq!(is(&f, "a"), here("uat", State::Waiting));

    // Evidence that it is already further on moves it there; never back.
    f.pull("loop", &[], &Outside);
    assert_eq!(is(&f, "b"), here("dev", State::Waiting));
    f.record("b", None, vec![Evidence::new("on_uat", DONE)]).unwrap();
    assert_eq!(is(&f, "b"), here("uat", State::Finished));
    f.record("b", None, vec![Evidence::new("landed", DONE)]).unwrap();
    assert_eq!(is(&f, "b"), here("uat", State::Finished));
}

#[test]
fn journey_7_the_step_is_worked_out_from_the_evidence() {
    let mut f = start(7);
    work(&mut f, "loop", &[("product_manager", 1)], &mut Outside);
    let (key, run) = claim(&mut f, "loop", "coder");
    assert_eq!((key.as_str(), step(&f, "a").as_str()), ("a", "code"));
    say(&mut f, "a", &run, "code", DONE);
    assert_eq!(step(&f, "a"), "test");

    // A failed test sends the work back; the old test result no longer counts.
    say(&mut f, "a", &run, "test", "failed");
    assert_eq!(step(&f, "a"), "code");
    say(&mut f, "a", &run, "code", DONE);
    assert_eq!(step(&f, "a"), "test");
    f.record("a", Some(&run), vec![Evidence::new("sarif", DONE), Evidence::new("test", DONE)]).unwrap();
    assert_eq!(step(&f, "a"), "review");

    // Nothing but the evidence is kept: a new run takes up where the lost one was.
    f.release("a", &run).unwrap();
    let (key, run) = claim(&mut f, "loop", "coder");
    assert_eq!((key.as_str(), step(&f, "a").as_str()), ("a", "review"));
    say(&mut f, "a", &run, "review", DONE);
    assert_eq!(is(&f, "a"), here("build", State::Finished));

    // Every step done, but what the operation produces was never left.
    let (key, run) = claim(&mut f, "loop", "coder");
    assert_eq!(key, "b");
    for name in ["code", "test", "review"] {
        say(&mut f, "b", &run, name, DONE);
    }
    assert_eq!(is(&f, "b"), here(HOLD, State::Waiting));
    let arrived = f.get("b").unwrap().evidence.last().unwrap();
    assert_eq!((arrived.verdict.as_str(), arrived.note.as_str()), (INSUFFICIENT, "missing evidence: sarif"));
}

/// The outside world, with the journey rewritten to list only these stories.
struct Rewritten(&'static [&'static str]);

impl Hooks for Rewritten {
    fn perform(&mut self, step: &Step, traveler: &Traveler) -> Vec<Evidence> {
        Outside.perform(step, traveler)
    }

    fn parts(&self, traveler: &Traveler) -> Vec<(String, String)> {
        let stories = self.0.iter().map(|key| ("story".to_string(), key.to_string()));
        if traveler.key == "j" { stories.collect() } else { vec![] }
    }
}

#[test]
fn journey_8_a_journey_waits_for_its_stories() {
    let mut f = start(8);
    let all: &[(&str, usize)] = &[("product_manager", 1), ("coder", 1)];
    // Its parts are issued travelers the first time anyone pulls. Story, story, then journey.
    assert_eq!(work(&mut f, "loop", all, &mut Outside), ["s1"]);
    assert_eq!(f.get("s2").map(|t| (t.kind.as_str(), t.part_of.as_deref())), Some(("story", Some("j"))));
    while !work(&mut f, "loop", all, &mut Outside).is_empty() {}
    f.pull("loop", &[], &Outside);
    assert_eq!((at(&f, "dev"), is(&f, "j")), (vec!["s1".to_string(), "s2".into()], here("backlog", State::Finished)));

    // Built is not enough: the journey waits until every story has landed.
    f.record("s1", None, vec![Evidence::new("landed", DONE)]).unwrap();
    assert!(work(&mut f, "loop", all, &mut Outside).is_empty());
    f.record("s2", None, vec![Evidence::new("landed", DONE)]).unwrap();
    assert_eq!(work(&mut f, "loop", all, &mut Outside), ["j"]);

    // The journey is rewritten without s2: s2 is an exception, once, and a new story is issued.
    f.pull("loop", &[], &Rewritten(&["s1", "s3"]));
    assert_eq!(is(&f, "s2"), here(HOLD, State::Waiting));
    assert_eq!(f.get("s2").unwrap().evidence.last().unwrap().note, "no longer a part of j");
    assert!(f.get("s3").is_some());
    let records = f.get("s2").unwrap().evidence.len();
    f.pull("loop", &[], &Rewritten(&["s1", "s3"]));
    assert_eq!(f.get("s2").unwrap().evidence.len(), records);
}

/// An engineer's own world: its tests fail the first time, and its sorter is out.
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
        let first_sarif = step.name == "test" && left.iter().any(|e| e.name == "sarif") && self.checked <= 2;
        first_sarif.then(|| Evidence::new("test", "failed").note("the sarif has errors"))
    }
}

#[test]
fn journey_9_an_engineer_plugs_in_their_own_world() {
    let mut f = start(9);
    let mut mine = Mine { checked: 0 };
    // A step that is not yet done gives the traveler back, parked: no worker is spent asking again
    // until someone outside has said something about it.
    assert_eq!(work(&mut f, "loop", &[("product_manager", 1)], &mut mine), ["a"]);
    assert_eq!(is(&f, "a"), here("triage", State::Waiting));
    assert!(work(&mut f, "loop", &[("product_manager", 1)], &mut mine).is_empty());

    // The routing changes. The traveler on the line keeps the version it was issued from.
    let mut f = Factory::load(shop_v2(), f.travelers).unwrap();
    f.place("issue", "b", "backlog").unwrap();
    assert_eq!((f.get("a").unwrap().version, f.get("b").unwrap().version), (1, 2));

    // The check overrules the step: code and test run twice for b.
    assert_eq!(work(&mut f, "loop", &[("coder", 1)], &mut mine), ["b"]);
    assert_eq!(is(&f, "b"), here("build", State::Finished));
    let b = f.get("b").unwrap();
    assert_eq!(b.evidence.iter().filter(|e| e.name == "code").count(), 2);
    assert!(!b.evidence.iter().any(|e| e.station == "triage"));
    assert_eq!(is(&f, "a"), here("triage", State::Waiting));

    // Word from outside puts it back in front of its worker. A run is never named twice, even by a factory loaded again.
    f.record("a", None, vec![Evidence::new("sorter", "back")]).unwrap();
    let (_, run) = claim(&mut f, "loop", "product_manager");
    assert!(!f.travelers.iter().flat_map(|t| &t.evidence).any(|e| e.run.as_deref() == Some(run.as_str())));
}

/// A reviewer who is a person: their verdict comes from outside.
struct Reviewed;

impl Hooks for Reviewed {
    fn perform(&mut self, step: &Step, traveler: &Traveler) -> Vec<Evidence> {
        match step.name.as_str() {
            "review" => vec![],
            _ => Outside.perform(step, traveler),
        }
    }
}

#[test]
fn word_from_outside_ends_a_workflow_no_worker_is_in() {
    let mut f = Factory::new(shop()).unwrap();
    f.place("issue", "a", "build").unwrap();
    // The review waits on someone outside: the issue is parked at build, and no coder is given it.
    assert_eq!(work(&mut f, "loop", &[("coder", 1)], &mut Reviewed), ["a"]);
    assert_eq!(is(&f, "a"), here("build", State::Waiting));
    assert!(f.pull("loop", &[("coder", 1)], &Reviewed).is_empty());

    // Rejected: back to the coder's step, so a coder is given it again, and it comes to review again.
    f.record("a", None, vec![Evidence::new("review", "rejected")]).unwrap();
    assert_eq!(work(&mut f, "loop", &[("coder", 1)], &mut Reviewed), ["a"]);
    assert_eq!(is(&f, "a"), here("build", State::Waiting));

    // Approved: the workflow is over with no worker in it, and the issue is finished where it is.
    f.record("a", None, vec![Evidence::new("review", DONE)]).unwrap();
    assert_eq!(is(&f, "a"), here("build", State::Finished));
}
