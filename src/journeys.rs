//! The nine journeys that spec the factory, each with the factory it starts
//! from. The tests walk them; the page lets a person walk them by hand.

use crate::{BTreeMap, Buffer, Config, Demand, Evidence, Factory, Hold, Hooks, Line, Operation, Routing, Station, Step, Traveler, Worker, Workflow, DONE};

pub struct Journey {
    pub title: &'static str,
    pub on: &'static str,
    pub steps: &'static [&'static str],
    pub start: fn() -> Factory,
}

const JIRA: &str = "A ticket board: bugs and backlog are stock, then two build lines (doing), one review line, and done, a stock. The build lines take bugs before the backlog. Hold is worked by the lead.";
const SHOP: &str = "A bicycle workshop. Orders is stock, then the office (sorting, drawing) and the workshop: the bench (cut, measure, inspect; leaves measurements). Packed and shipped are stock. Wheels, repairs and bikes each have a routing.";

#[expect(clippy::too_many_lines, reason = "one literal per journey")]
#[expect(clippy::unwrap_used, reason = "fixtures: a broken fixture should fail loudly")]
pub fn journeys() -> Vec<Journey> {
    vec![
        Journey {
            title: "Backlog to done",
            on: JIRA,
            steps: &[
                "Pull with dev free 1. a is claimed at doing; the rest stay in the backlog.",
                "Record work: done for a. It is finished, and stays until review pulls it.",
                "Pull with reviewer free 1, record review: done, pull again. a is at done.",
                "Load a broken config. It is refused, naming the routing and the station.",
            ],
            start: || with(jira(), "ticket", "backlog", &["a", "b", "c", "d"]),
        },
        Journey {
            title: "A failed run goes back, then to hold, then returns",
            on: JIRA,
            steps: &[
                "Take a to review and record review: rejected. The routing sends it back to doing.",
                "Claim it again and record work: conflicted. Nothing routes that: it goes to hold.",
                "Pull with lead free 1 and record fix: done. It is back at doing, at its old position.",
            ],
            start: || with(jira(), "ticket", "backlog", &["a", "b", "c"]),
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
            start: || with(jira(), "ticket", "backlog", &["a", "b", "c"]),
        },
        Journey {
            title: "Two kinds take different routings",
            on: SHOP,
            steps: &[
                "Pull with planner free 2. Both repairs are at sorting under one run; the wheel is at drawing.",
                "Finish them. Pull with mechanic free 1: the bench takes the lowest position, whatever its kind.",
                "The wheel never visits sorting, and the repairs never visit drawing.",
            ],
            start: || {
                let mut f = with(shop(), "repair", "orders", &["i1", "i2"]);
                f.place("wheel", "s1", "orders").unwrap();
                f
            },
        },
        Journey {
            title: "Stock is put in order, bugs go first, and there are two build lines",
            on: JIRA,
            steps: &[
                "Move c to the top. Pull with dev free 1: c is claimed first.",
                "Place a bug x in bugs. Pull with dev free 1: x is claimed before the backlog, though it came last.",
                "Pull with dev free 1 again: both build lines are taken, so nothing is. Finish c, and the next one is.",
                "Place a at done by hand. Place is the one call that names a station.",
            ],
            start: || with(jira(), "ticket", "backlog", &["a", "b", "c"]),
        },
        Journey {
            title: "Work waits on the outside world",
            on: SHOP,
            steps: &[
                "Work a through the bench.",
                "Pull: a is at packed, waiting. Nothing works packed: its operation waits for evidence.",
                "Record boxed on a with no run. It is finished at packed.",
                "Record delivered on a traveler waiting at packed. It is already further on, so it moves to shipped.",
            ],
            start: || with(shop(), "repair", "orders", &["a", "b"]),
        },
        Journey {
            title: "The step is worked out from the evidence",
            on: SHOP,
            steps: &[
                "Claim a at the bench. Its step is cut. Record cut: done. Its step is measure.",
                "Record measure: failed. Its step is cut again; record cut: done and it is measure again.",
                "Record measure: done and measurements, then release the run. The next run starts at inspect.",
                "Record inspect: done. The operation is done because measurements were left this visit.",
                "Do the same for b without measurements. It goes to hold: missing evidence.",
            ],
            start: || with(shop(), "repair", "orders", &["a", "b"]),
        },
        Journey {
            title: "A bike waits for its wheels",
            on: SHOP,
            steps: &[
                "Only the bike j is placed. Pull: its parts s1 and s2 are issued travelers, from outside's answer.",
                "j stays at orders while either wheel has yet to be boxed.",
                "Draw, make and box both wheels. Now the bench takes j.",
                "A wheel the bike no longer lists goes to hold (the tests do this; here j's parts are fixed).",
            ],
            start: || with(shop(), "bike", "orders", &["j"]),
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
            start: || with(shop(), "repair", "orders", &["a"]),
        },
    ]
}

/// The outside world of the fixtures: says done to every step, leaves what the
/// make and draw workflows produce, and knows what `j` is made of.
pub struct Outside;

impl Hooks for Outside {
    fn perform(&mut self, step: &Step, _: &Traveler) -> Vec<Evidence> {
        let made = match step.name.as_str() {
            "measure" => Some(Evidence::new("measurements", DONE).pointer("reports/measurements.json")),
            "sketch" => Some(Evidence::new("sketch_ok", DONE)),
            _ => None,
        };
        made.into_iter().chain([Evidence::new(&step.name, DONE)]).collect()
    }

    fn parts(&self, traveler: &Traveler) -> Vec<(String, String)> {
        match traveler.key.as_str() {
            "j" => vec![("wheel".into(), "s1".into()), ("wheel".into(), "s2".into())],
            _ => vec![],
        }
    }
}

/// A factory with `keys` placed at `stock`.
#[expect(clippy::unwrap_used, reason = "fixtures: a broken fixture should fail loudly")]
fn with(config: Config, kind: &str, stock: &str, keys: &[&str]) -> Factory {
    let mut f = Factory::new(config).unwrap();
    for key in keys {
        f.place(kind, key, stock).unwrap();
    }
    f
}

pub fn jira() -> Config {
    Config {
        stocks: vec!["bugs".into(), "backlog".into(), "done".into()],
        lines: vec![line("build", 2, vec![station("doing", "dev", Buffer::None)]), line("review", 1, vec![station("review", "reviewer", Buffer::None)])],
        workers: vec![worker("dev", false), worker("reviewer", true), worker("lead", true)],
        workflows: vec![
            workflow("build", vec![step("work", "dev", &[])]),
            workflow("review", vec![step("review", "reviewer", &[])]),
            workflow("resolve", vec![step("fix", "lead", &[])]),
        ],
        routings: [("ticket", "backlog"), ("bug", "bugs")]
            .map(|(kind, stock)| {
                let review = Operation { on: map(&[("rejected", "doing")]), ..op("review", Some("review")) };
                routing(kind, 1, vec![op(stock, None), op("doing", Some("build")), review, op("done", None)])
            })
            .into(),
        hold: Hold { worker: Some("lead".into()), run: Some("resolve".into()) },
    }
}

/// The ticket board with a route to a station it does not have.
#[expect(clippy::indexing_slicing, reason = "fixtures: a broken fixture should fail loudly")]
pub fn broken() -> Config {
    let mut config = jira();
    config.routings[0].operations[2].on = map(&[("rejected", "nowhere")]);
    config
}

pub fn shop() -> Config {
    let bench = || Operation { produces: vec!["measurements".into()], ..op("bench", Some("make")) };
    let packed = || Operation { produces: vec!["boxed".into()], ..op("packed", None) };
    let shipped = || Operation { produces: vec!["delivered".into()], ..op("shipped", None) };
    Config {
        stocks: vec!["orders".into(), "packed".into(), "shipped".into()],
        lines: vec![
            line("office", 0, vec![station("sorting", "planner", Buffer::All), station("drawing", "planner", Buffer::None)]),
            line("workshop", 0, vec![station("bench", "mechanic", Buffer::None)]),
        ],
        workers: vec![worker("planner", false), worker("mechanic", false), worker("foreman", false)],
        workflows: vec![
            workflow("sort", vec![step("sort", "planner", &[])]),
            workflow("draw", vec![step("sketch", "planner", &[])]),
            workflow(
                "make",
                vec![
                    step("cut", "mechanic", &[]),
                    step("measure", "gauge", &[("failed", "cut")]),
                    step("inspect", "inspector", &[("rejected", "cut")]),
                ],
            ),
            workflow("resolve", vec![step("fix", "foreman", &[])]),
        ],
        routings: vec![
            routing(
                "wheel",
                1,
                vec![
                    op("orders", None),
                    Operation { produces: vec!["sketch_ok".into()], ..op("drawing", Some("draw")) },
                    bench(),
                    packed(),
                    shipped(),
                ],
            ),
            routing("repair", 1, vec![op("orders", None), op("sorting", Some("sort")), bench(), packed(), shipped()]),
            routing(
                "bike",
                1,
                vec![
                    op("orders", None),
                    Operation { demands: vec![Demand::Parts("boxed".into())], ..bench() },
                    packed(),
                    shipped(),
                ],
            ),
        ],
        hold: Hold { worker: Some("foreman".into()), run: Some("resolve".into()) },
    }
}

/// The shop after its repair routing is changed: repairs skip sorting.
#[expect(clippy::indexing_slicing, reason = "fixtures: a broken fixture should fail loudly")]
pub fn shop_v2() -> Config {
    let mut config = shop();
    let mut repair = config.routings[1].clone();
    repair.version = 2;
    repair.operations.remove(1);
    config.routings.push(repair);
    config
}

pub fn line(name: &str, count: usize, stations: Vec<Station>) -> Line {
    Line { name: name.into(), count, stations }
}

pub fn station(name: &str, worker: &str, buffer: Buffer) -> Station {
    Station { name: name.into(), worker: worker.into(), buffer }
}

pub fn worker(name: &str, person: bool) -> Worker {
    Worker { name: name.into(), person }
}

pub fn workflow(name: &str, steps: Vec<Step>) -> Workflow {
    Workflow { name: name.into(), steps }
}

pub fn step(name: &str, actor: &str, on: &[(&str, &str)]) -> Step {
    Step { name: name.into(), actor: actor.into(), on: map(on), ..Step::default() }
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
