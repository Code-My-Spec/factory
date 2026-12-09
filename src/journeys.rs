//! The nine journeys that spec the factory, each with the factory it starts
//! from. The tests walk them; the page lets a person walk them by hand.

use crate::*;

pub struct Journey {
    pub title: &'static str,
    pub on: &'static str,
    pub steps: &'static [&'static str],
    pub start: fn() -> Factory,
}

const JIRA: &str = "A ticket board: backlog, todo (2), doing, review (1), done. Hold is worked by the lead.";
const SHOP: &str = "Three lines. Design: backlog, triage, interview. Build: build (code, test, review; leaves sarif). Release: dev, uat. Stories, issues and journeys each have a routing.";

pub fn journeys() -> Vec<Journey> {
    vec![
        Journey {
            title: "Backlog to landed",
            on: JIRA,
            steps: &[
                "Pull with dev free 1. The whole line settles: todo fills to 2, a is claimed at doing.",
                "Record work: done for a. It is finished, and stays until review pulls it.",
                "Pull with reviewer free 1, record review: done, pull again. a is at done.",
                "Load a broken config. It is refused, naming the routing and the station.",
            ],
            start: || with(jira(false), "ticket", &["a", "b", "c", "d"]),
        },
        Journey {
            title: "A failed run goes back, then to hold, then returns",
            on: JIRA,
            steps: &[
                "Take a to review and record review: rejected. The routing sends it back to doing.",
                "Claim it again and record work: conflicted. Nothing routes that: it goes to hold.",
                "Pull with lead free 1 and record fix: done. It is back at doing, at its old position.",
            ],
            start: || with(jira(false), "ticket", &["a", "b", "c"]),
        },
        Journey {
            title: "Two loops, one dies",
            on: JIRA,
            steps: &[
                "Pull as loop-a, then as loop-b, each with dev free 1. They claim different tickets.",
                "Release loop-a's ticket: its loop went away. It waits again.",
                "Pull as loop-b with dev free 1. It claims the ticket under a new run.",
                "Record under loop-a's old run. Refused.",
            ],
            start: || with(jira(false), "ticket", &["a", "b", "c"]),
        },
        Journey {
            title: "Two kinds take different routings",
            on: SHOP,
            steps: &[
                "Pull with product_manager free 2. Both issues are at triage under one run; the story is at interview.",
                "Finish them. Pull with coder free 1: build takes the lowest position, whatever its kind.",
                "The story never visits triage, and the issues never visit interview.",
            ],
            start: || {
                let mut f = with(shop(), "issue", &["i1", "i2"]);
                f.place("story", "s1", "backlog").unwrap();
                f
            },
        },
        Journey {
            title: "A person runs the board",
            on: "The ticket board, with a manual gate on todo.",
            steps: &[
                "Pull. Nothing enters todo: it only takes what someone pulled in.",
                "Move c to the top of backlog and pull b and c in. Pull: c is claimed first.",
                "Place a at done by hand. Place is the one call that names a station.",
            ],
            start: || with(jira(true), "ticket", &["a", "b", "c"]),
        },
        Journey {
            title: "Work waits on the outside world, and on another traveler",
            on: SHOP,
            steps: &[
                "b is after a's landed. Work a through build; b stays at backlog however much room there is.",
                "Pull: a is at dev, waiting. Nothing works dev: its operation waits for evidence.",
                "Record landed on a with no run. It is finished at dev, and b may move.",
                "Record on_uat on a traveler waiting at dev. It is already further on, so it moves to uat.",
            ],
            start: || {
                let mut f = with(shop(), "issue", &["a", "b"]);
                f.get_mut("b").unwrap().after = vec![("a".into(), "landed".into())];
                f
            },
        },
        Journey {
            title: "The step is worked out from the evidence",
            on: SHOP,
            steps: &[
                "Claim a at build. Its step is code. Record code: done. Its step is test.",
                "Record test: failed. Its step is code again; record code: done and it is test again.",
                "Record test: done and sarif, then release the run. The next run starts at review.",
                "Record review: done. The operation is done because sarif was left this visit.",
                "Do the same for b without sarif. It goes to hold: missing evidence.",
            ],
            start: || with(shop(), "issue", &["a", "b"]),
        },
        Journey {
            title: "A journey waits for its stories",
            on: SHOP,
            steps: &[
                "Only the journey j is placed. Pull: its parts s1 and s2 are issued travelers, from outside's answer.",
                "j stays at backlog while either story has yet to land.",
                "Interview, build and land both stories. Now build takes j.",
                "A story the journey no longer lists goes to hold (the tests do this; here j's parts are fixed).",
            ],
            start: || with(shop(), "journey", &["j"]),
        },
        Journey {
            title: "An engineer plugs in their own world",
            on: SHOP,
            steps: &[
                "A worker is one loop: pull, ask the step, perform, check, record. (The tests run it; here you are the hooks.)",
                "A check that fails a step overrules the step's own verdict.",
                "A step that is not yet done gives the traveler back, parked until word comes from outside.",
                "A routing changed to a new version leaves a traveler on the line on its old one.",
            ],
            start: || with(shop(), "issue", &["a"]),
        },
    ]
}

/// The outside world of the fixtures: says done to every step, leaves what the
/// build and interview workflows produce, and knows what `j` is made of.
pub struct Outside;

impl Hooks for Outside {
    fn perform(&mut self, step: &Step, _: &Traveler) -> Vec<Evidence> {
        let made = match step.name.as_str() {
            "test" => Some(Evidence::new("sarif", DONE).pointer("s3://evidence/sarif.json")),
            "ask" => Some(Evidence::new("criteria", DONE)),
            _ => None,
        };
        made.into_iter().chain([Evidence::new(&step.name, DONE)]).collect()
    }

    fn parts(&self, traveler: &Traveler) -> Vec<(String, String)> {
        match traveler.key.as_str() {
            "j" => vec![("story".into(), "s1".into()), ("story".into(), "s2".into())],
            _ => vec![],
        }
    }
}

fn with(config: Config, kind: &str, keys: &[&str]) -> Factory {
    let mut f = Factory::new(config).unwrap();
    for key in keys {
        f.place(kind, key, "backlog").unwrap();
    }
    f
}

pub fn jira(manual: bool) -> Config {
    Config {
        lines: vec![line(
            "board",
            vec![
                station("backlog", None, Buffer::None),
                Station { manual, ..station("todo", None, Buffer::Size(2)) },
                station("doing", Some("dev"), Buffer::None),
                station("review", Some("reviewer"), Buffer::Size(1)),
                station("done", None, Buffer::None),
            ],
        )],
        workers: vec![worker("dev", false), worker("reviewer", true), worker("lead", true)],
        workflows: vec![
            workflow("build", vec![step("work", "dev", &[])]),
            workflow("review", vec![step("review", "reviewer", &[])]),
            workflow("resolve", vec![step("fix", "lead", &[])]),
        ],
        routings: vec![routing(
            "ticket",
            1,
            vec![
                op("backlog", None),
                op("todo", None),
                op("doing", Some("build")),
                Operation { on: map(&[("rejected", "doing")]), ..op("review", Some("review")) },
                op("done", None),
            ],
        )],
        hold: Hold { worker: Some("lead".into()), run: Some("resolve".into()) },
    }
}

/// The ticket board with a route to a station it does not have.
pub fn broken() -> Config {
    let mut config = jira(false);
    config.routings[0].operations[3].on = map(&[("rejected", "nowhere")]);
    config
}

pub fn shop() -> Config {
    let build = || Operation { produces: vec!["sarif".into()], ..op("build", Some("build")) };
    let dev = || Operation { produces: vec!["landed".into()], ..op("dev", None) };
    let uat = || Operation { produces: vec!["on_uat".into()], ..op("uat", None) };
    Config {
        lines: vec![
            line(
                "design",
                vec![
                    station("backlog", None, Buffer::None),
                    station("triage", Some("product_manager"), Buffer::All),
                    station("interview", Some("product_manager"), Buffer::None),
                ],
            ),
            line("build", vec![station("build", Some("coder"), Buffer::None)]),
            line("release", vec![station("dev", None, Buffer::None), station("uat", None, Buffer::None)]),
        ],
        workers: vec![worker("product_manager", false), worker("coder", false), worker("project_manager", false)],
        workflows: vec![
            workflow("triage", vec![step("sort", "product_manager", &[])]),
            workflow("interview", vec![step("ask", "product_manager", &[])]),
            workflow(
                "build",
                vec![
                    step("code", "coder", &[]),
                    step("test", "recipe", &[("failed", "code")]),
                    step("review", "reviewer", &[("rejected", "code")]),
                ],
            ),
            workflow("resolve", vec![step("fix", "project_manager", &[])]),
        ],
        routings: vec![
            routing(
                "story",
                1,
                vec![
                    op("backlog", None),
                    Operation { produces: vec!["criteria".into()], ..op("interview", Some("interview")) },
                    build(),
                    dev(),
                    uat(),
                ],
            ),
            routing("issue", 1, vec![op("backlog", None), op("triage", Some("triage")), build(), dev(), uat()]),
            routing(
                "journey",
                1,
                vec![
                    op("backlog", None),
                    Operation { demands: vec![Demand::Parts("landed".into())], ..build() },
                    dev(),
                    uat(),
                ],
            ),
        ],
        hold: Hold { worker: Some("project_manager".into()), run: Some("resolve".into()) },
    }
}

/// The shop after its issue routing is changed: issues skip triage.
pub fn shop_v2() -> Config {
    let mut config = shop();
    let mut issue = config.routings[1].clone();
    issue.version = 2;
    issue.operations.remove(1);
    config.routings.push(issue);
    config
}

pub fn line(name: &str, stations: Vec<Station>) -> Line {
    Line { name: name.into(), stations }
}

pub fn station(name: &str, worker: Option<&str>, buffer: Buffer) -> Station {
    Station { name: name.into(), worker: worker.map(str::to_string), buffer, manual: false }
}

pub fn worker(name: &str, person: bool) -> Worker {
    Worker { name: name.into(), person }
}

pub fn workflow(name: &str, steps: Vec<Step>) -> Workflow {
    Workflow { name: name.into(), steps }
}

pub fn step(name: &str, actor: &str, on: &[(&str, &str)]) -> Step {
    Step { name: name.into(), actor: actor.into(), on: map(on) }
}

pub fn routing(kind: &str, version: u32, operations: Vec<Operation>) -> Routing {
    Routing { kind: kind.into(), version, operations }
}

pub fn op(at: &str, run: Option<&str>) -> Operation {
    Operation { at: at.into(), run: run.map(str::to_string), ..Default::default() }
}

pub fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}
