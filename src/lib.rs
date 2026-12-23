//! A software factory, modelled on a shop floor: a workpiece follows a routing
//! through lines of stations, rests in stock between them, and carries a traveler.
//!
//! The workpiece itself (the ticket, the wheel, the post) lives outside. The
//! traveler is the one thing kept: where the workpiece is, which run holds it,
//! and the evidence of everything that happened to it. Everything else is
//! configuration. The engine is pure: no storage, no files, no clock. Whoever
//! holds a `Factory` loads and saves its travelers, under their own lock.

use std::collections::BTreeMap;

pub mod journeys;

/// The station every factory has, off every routing, for exceptions.
pub const HOLD: &str = "hold";
/// The verdict that moves work on.
pub const DONE: &str = "done";
/// The evidence a traveler is given each time it comes to rest at a station.
pub const ARRIVED: &str = "arrived";
/// The verdict of a workflow that ended because a step ran past its limit, or the same failure came three times.
pub const STUCK: &str = "stuck";
/// How an operation ends when its steps are done but evidence it produces is missing.
pub const INSUFFICIENT: &str = "insufficient";
/// The evidence that says which other travelers a workpiece cannot be started without: its kit.
pub const NEEDS: &str = "needs";
/// The evidence on a workpiece the factory ordered itself, by a standing order.
pub const ISSUED: &str = "issued";
/// The evidence that someone pulled a workpiece in by hand: it goes on whatever the stocks ahead of it hold.
pub const PULLED: &str = "pulled";

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(default))]
pub struct Worker {
    pub name: String,
    pub person: bool,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(default))]
pub struct Step {
    pub name: String,
    /// Who performs it. The engine does not read this; a hook does.
    pub actor: String,
    /// Verdict to the step the work goes back to, inside the operation.
    pub on: BTreeMap<String, String>,
    /// How many times it may be worked in one visit; 0 is no limit. Past it the workflow ends `stuck`.
    pub limit: usize,
    /// Seconds its command may run; 0 is no deadline. The engine does not read this; whoever runs the command does.
    pub timeout: u64,
    /// How many more times a command that ends in error is run. The engine does not read this.
    pub retries: u64,
    /// Which model does it. The engine does not read this; a hook does.
    pub model: String,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(default))]
pub struct Workflow {
    pub name: String,
    pub steps: Vec<Step>,
}

/// Where a worker works. What happens there, and to which kinds, is the routing's.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(default))]
pub struct Station {
    pub name: String,
    pub worker: String,
}

/// Stations a work goes through without being set down. A line carries one work,
/// and holds it until it leaves, also while it waits: to let the line go on,
/// end it there and let the next line take from a stock.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(default))]
pub struct Line {
    pub name: String,
    /// How many of this line there are, each carrying one work: its throughput. 0 is no limit.
    pub count: usize,
    pub stations: Vec<Station>,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(default))]
pub struct Operation {
    /// The station, or the stock.
    pub at: String,
    /// The workflow run there. With none nothing is worked: the traveler is
    /// finished on arrival, or, where the operation produces evidence, once
    /// that evidence is recorded from outside.
    pub run: Option<String>,
    /// Evidence that every traveler this one needs must have before it is taken on here: a full kit. Which they are
    /// is its own latest `needs` evidence. One not in the factory is missing.
    pub kit: Option<String>,
    /// Evidence that must exist before the operation counts as done.
    pub produces: Vec<String>,
    /// Outcome to station. `done` with no route waits to be pulled on; any
    /// other outcome with no route is an exception, and goes to hold.
    pub on: BTreeMap<String, String>,
}

/// The plan for one kind of workpiece. A traveler keeps the version it was issued from.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(default))]
pub struct Routing {
    pub kind: String,
    pub version: u32,
    pub operations: Vec<Operation>,
}

/// Work the factory orders itself: one of `kind`, once the evidence named `on` was `verdict` on the last `times` works
/// it was left on, one after the other. While one of its kind is open no other is ordered, and what was said before the
/// last one ended is not counted again.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(default))]
pub struct Standing {
    pub kind: String,
    pub on: String,
    pub verdict: String,
    pub times: usize,
}

/// Who works hold, and by which workflow. `done` there sends the traveler back where it came from.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(default))]
pub struct Hold {
    pub worker: Option<String>,
    pub run: Option<String>,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(default))]
pub struct Config {
    /// Where finished work rests until a line has room for it, in the
    /// factory's order. A line two stocks feed takes from the one named first.
    pub stocks: Vec<String>,
    /// How much ready work a stock is kept filled to. A line that would fill
    /// it takes nothing more in while that much is in it or on its way, so
    /// what the stock gives out is what sets the line going. 0 is by hand
    /// only; a stock not named here is filled with whatever there is.
    pub minimum: BTreeMap<String, usize>,
    pub lines: Vec<Line>,
    pub workers: Vec<Worker>,
    pub workflows: Vec<Workflow>,
    pub routings: Vec<Routing>,
    pub standing: Vec<Standing>,
    pub hold: Hold,
}

impl Config {
    /// A config written before there were stocks kept them on its lines, as stations with no worker: taken off, each is a stock.
    #[must_use]
    pub fn stocked(mut self) -> Config {
        for line in &mut self.lines {
            let (worked, rest) = std::mem::take(&mut line.stations).into_iter().partition(|s: &Station| !s.worker.is_empty());
            line.stations = worked;
            self.stocks.extend(rest.into_iter().map(|s| s.name));
        }
        self
    }

    /// Refuses a configuration that names something it does not have, saying where.
    pub fn validate(&self) -> Result<(), String> {
        let worker = |name: &String| self.workers.iter().any(|w| &w.name == name);
        let names: Vec<&String> = self.stocks.iter().chain(self.stations().map(|s| &s.name)).collect();
        for (i, name) in names.iter().enumerate() {
            if *name == HOLD {
                return Err("station hold: every factory has its own hold".into());
            }
            if names.iter().take(i).any(|o| o == name) {
                return Err(format!("station {name}: named twice"));
            }
        }
        // Nothing takes from the last stock of a routing, so one kept at a minimum fills once and stops the line for good.
        let drawn = |stock: &String| self.stocks.contains(stock) && self.routings.iter().all(|r| r.operations.last().is_none_or(|op| &op.at != stock));
        if let Some(stock) = self.minimum.keys().find(|stock| !drawn(stock)) {
            return Err(format!("minimum {stock}: it is not a stock that work is taken from"));
        }
        if let Some(s) = self.stations().find(|s| !worker(&s.worker)) {
            return Err(format!("station {}: its worker {:?} is not a worker of the factory", s.name, s.worker));
        }
        for w in &self.workflows {
            let at = format!("workflow {}", w.name);
            if w.steps.is_empty() {
                return Err(format!("{at}: has no steps"));
            }
            for (i, step) in w.steps.iter().enumerate() {
                if step.name == ARRIVED || w.steps.iter().take(i).any(|s| s.name == step.name) {
                    return Err(format!("{at}: the step name {} is taken", step.name));
                }
                if let Some((verdict, to)) = step.on.iter().find(|(_, to)| !w.steps.iter().any(|s| &&s.name == to)) {
                    return Err(format!("{at}: step {} sends {verdict} to {to}, which is not a step of it", step.name));
                }
            }
        }
        for (i, r) in self.routings.iter().enumerate() {
            let at = format!("routing {} v{}", r.kind, r.version);
            if self.routings.iter().take(i).any(|o| o.kind == r.kind && o.version == r.version) {
                return Err(format!("{at}: defined twice"));
            }
            for (j, op) in r.operations.iter().enumerate() {
                if !self.has(&op.at) {
                    return Err(format!("{at}: an operation is at {}, which is not a station or a stock", op.at));
                }
                if r.operations.iter().take(j).any(|o| o.at == op.at) {
                    return Err(format!("{at}: visits {} twice", op.at));
                }
                match &op.run {
                    Some(run) if self.workflow(run).is_none() => {
                        return Err(format!("{at}: runs {run} at {}, which is not a workflow", op.at));
                    }
                    Some(run) if self.station(&op.at).is_none() => {
                        return Err(format!("{at}: runs {run} at {}, which is a stock: nothing is worked there", op.at));
                    }
                    _ => {}
                }
                if let Some((outcome, to)) = op.on.iter().find(|(_, to)| *to != HOLD && !self.has(to)) {
                    return Err(format!("{at}: at {} it sends {outcome} to {to}, which is not a station or a stock", op.at));
                }
            }
        }
        for s in &self.standing {
            let at = format!("standing order {}", s.kind);
            if s.times == 0 || s.on.is_empty() || s.verdict.is_empty() {
                return Err(format!("{at}: it needs the evidence it is ordered on, its verdict, and how many times running"));
            }
            if self.latest(&s.kind).is_none_or(|r| r.operations.is_empty()) {
                return Err(format!("{at}: there is no routing for its kind"));
            }
        }
        if let Some(w) = self.hold.worker.as_ref().filter(|w| !worker(w)) {
            return Err(format!("hold: its worker {w} is not a worker of the factory"));
        }
        if let Some(run) = self.hold.run.as_ref().filter(|run| self.workflow(run).is_none()) {
            return Err(format!("hold: runs {run}, which is not a workflow"));
        }
        Ok(())
    }

    /// Every station, line after line.
    pub fn stations(&self) -> impl Iterator<Item = &Station> {
        self.lines.iter().flat_map(|l| &l.stations)
    }

    pub fn station(&self, name: &str) -> Option<&Station> {
        self.stations().find(|s| s.name == name)
    }

    fn line(&self, station: &str) -> Option<&Line> {
        self.lines.iter().find(|l| l.stations.iter().any(|s| s.name == station))
    }

    // Whether `name` is somewhere a traveler can be sent: a station or a stock.
    fn has(&self, name: &str) -> bool {
        self.station(name).is_some() || self.stocks.iter().any(|s| s == name)
    }

    pub fn workflow(&self, name: &str) -> Option<&Workflow> {
        self.workflows.iter().find(|w| w.name == name)
    }

    pub fn routing(&self, kind: &str, version: u32) -> Option<&Routing> {
        self.routings.iter().find(|r| r.kind == kind && r.version == version)
    }

    /// The newest version of a kind's routing: the one a new traveler is issued from.
    pub fn latest(&self, kind: &str) -> Option<&Routing> {
        self.routings.iter().filter(|r| r.kind == kind).max_by_key(|r| r.version)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(rename_all = "lowercase"))]
pub enum State {
    Waiting,
    Working,
    Finished,
}

/// A record of something that happened to the workpiece. The body, if there
/// is one, is wherever `pointer` says; the engine never opens it.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(default))]
pub struct Evidence {
    /// The step that ended, or what was produced (`measurements`, `sketch_ok`, `plan`).
    pub name: String,
    pub verdict: String,
    /// What the next worker needs to know.
    pub note: String,
    pub pointer: String,
    /// Where the traveler was when it was recorded, and under which run.
    pub station: String,
    pub run: Option<String>,
    /// When. The engine has no clock: whoever holds the factory stamps it.
    pub at: u64,
}

impl Evidence {
    pub fn new(name: &str, verdict: &str) -> Evidence {
        Evidence { name: name.into(), verdict: verdict.into(), ..Default::default() }
    }

    #[must_use]
    pub fn note(mut self, note: &str) -> Evidence {
        self.note = note.into();
        self
    }

    #[must_use]
    pub fn pointer(mut self, pointer: &str) -> Evidence {
        self.pointer = pointer.into();
        self
    }
}

/// One version of a routing, issued for one workpiece: the ticket.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct Traveler {
    pub kind: String,
    pub key: String,
    /// The version of its kind's routing it follows.
    pub version: u32,
    pub station: String,
    pub state: State,
    /// The factory's one order.
    pub position: usize,
    pub run: Option<String>,
    pub held_from: Option<String>,
    /// Which of the lines of its name it is on, from 1: the third production line is 3. Its own until it leaves the
    /// line, so each line can keep a workshop that work comes to. 0 on none, and where there is no limit to them.
    #[cfg_attr(feature = "json", serde(default))]
    pub line: usize,
    /// Its step waits on someone outside: no worker claims it until evidence is recorded on it.
    #[cfg_attr(feature = "json", serde(default))]
    pub parked: bool,
    /// The step it was parked at. A line changed under it may no longer wait there.
    #[cfg_attr(feature = "json", serde(default))]
    pub waits_at: String,
    /// What whoever ordered it said of it, in their own words. The factory keeps it and never reads it.
    #[cfg_attr(feature = "json", serde(default))]
    pub note: Option<String>,
    pub evidence: Vec<Evidence>,
}

impl Traveler {
    pub fn has(&self, name: &str) -> bool {
        self.evidence.iter().any(|e| e.name == name)
    }

    /// The keys of its kit: what it cannot be started without. What someone
    /// outside says is the whole kit; what a run says after them adds to it,
    /// since the run may have begun before they spoke.
    pub fn needs(&self) -> Vec<&str> {
        let mut said = self.evidence.iter().rev().filter(|e| e.name == NEEDS);
        let last = said.next();
        let outside = last.filter(|e| e.run.is_some()).and_then(|_| said.find(|e| e.run.is_none()));
        let mut keys: Vec<&str> = vec![];
        for key in last.into_iter().chain(outside).flat_map(|e| e.pointer.split(',')).map(str::trim) {
            if !key.is_empty() && !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys
    }

    /// What was recorded since it last came to rest at a station.
    pub fn visit(&self) -> &[Evidence] {
        let from = self.evidence.iter().rposition(|e| e.name == ARRIVED).map_or(0, |i| i + 1);
        self.evidence.get(from..).unwrap_or_default()
    }
}

/// Where the work is in its operation's workflow, worked out from the evidence.
#[derive(Clone, Debug, PartialEq)]
pub enum At {
    /// At this step, which has yet to end well.
    Step(String),
    /// The workflow is over, with this outcome.
    Ended(String),
    /// Nothing is worked where the traveler is.
    Nothing,
}

/// The fixed points where `work` asks the outside world. The engine itself asks nothing.
pub trait Hooks {
    /// Does the step's work, and gives the evidence it left: what it produced,
    /// and one record named for the step carrying its verdict. None named for
    /// the step means not yet.
    fn perform(&mut self, step: &Step, traveler: &Traveler) -> Vec<Evidence>;

    /// Judges what `perform` left. Evidence given back is recorded after it,
    /// so a failing verdict for the step overrules the step's own.
    fn check(&mut self, _step: &Step, _traveler: &Traveler, _left: &[Evidence]) -> Option<Evidence> {
        None
    }
}

pub struct Factory {
    pub config: Config,
    pub travelers: Vec<Traveler>,
    runs: usize,
}

impl Factory {
    pub fn new(config: Config) -> Result<Factory, String> {
        Factory::load(config, vec![])
    }

    /// A factory with the travelers its holder kept.
    pub fn load(config: Config, travelers: Vec<Traveler>) -> Result<Factory, String> {
        let config = config.stocked();
        config.validate()?;
        // Run names are never given out twice, so a lost run's late evidence is always refused.
        let number = |run: &Option<String>| run.as_ref()?.rsplit('#').next()?.parse::<usize>().ok();
        let runs = travelers.iter().flat_map(|t| t.evidence.iter().map(|e| &e.run).chain([&t.run])).filter_map(number).max();
        let mut factory = Factory { config, travelers, runs: runs.unwrap_or(0) };
        // Seen live: a line lost the step a work was parked at, and the work waited there for good.
        let moved: Vec<String> = factory.travelers.iter().filter(|t| t.parked && factory.at(t) != At::Step(t.waits_at.clone())).map(|t| t.key.clone()).collect();
        for t in factory.travelers.iter_mut().filter(|t| moved.contains(&t.key)) {
            t.parked = false;
        }
        // The steps it lost may have been all that was left of its workflow.
        for i in 0..factory.travelers.len() {
            if factory.travelers.get(i).is_some_and(|t| t.state == State::Waiting) {
                factory.settle(i);
            }
        }
        Ok(factory)
    }

    pub fn get(&self, key: &str) -> Option<&Traveler> {
        self.travelers.iter().find(|t| t.key == key)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Traveler> {
        self.travelers.iter_mut().find(|t| t.key == key)
    }

    /// Puts the traveler `key` at `station`, at rest there. One the factory
    /// does not have is issued from the newest routing of `kind`, at the back
    /// of the order. The only call that names a station.
    #[expect(clippy::indexing_slicing, reason = "traveler indices come from position() or 0..len, and no call shrinks travelers")]
    pub fn place(&mut self, kind: &str, key: &str, station: &str) -> Result<&mut Traveler, String> {
        if station != HOLD && !self.config.has(station) {
            return Err(format!("{station} is not a station or a stock of the factory"));
        }
        let i = match self.travelers.iter().position(|t| t.key == key) {
            Some(i) => i,
            None if key.is_empty() => return Err("a traveler needs a key".into()),
            None => {
                let routing = self.config.latest(kind).ok_or(format!("there is no routing for the kind {kind:?}"))?;
                self.travelers.push(Traveler {
                    kind: kind.into(),
                    key: key.into(),
                    version: routing.version,
                    station: station.into(),
                    state: State::Waiting,
                    position: self.travelers.iter().map(|t| t.position).max().unwrap_or(0) + 1,
                    run: None,
                    held_from: None,
                    line: 0,
                    parked: false,
                    waits_at: String::new(),
                    note: None,
                    evidence: vec![],
                });
                self.travelers.len() - 1
            }
        };
        self.move_to(i, station, "", "");
        Ok(&mut self.travelers[i])
    }

    /// The one rule. What stands to be ordered is ordered. Until nothing more moves, each stock takes what is
    /// finished for it, then each line, back to front, moves on what it
    /// carries and, where one of it is free and the stock it fills is below its
    /// minimum, takes the next finished traveler whose kit is full: from the
    /// stock named first, lowest position first.
    /// Then each free worker claims the lowest-position waiting travelers at
    /// its stations. Gives each claimed key with its run.
    #[expect(clippy::indexing_slicing, reason = "traveler indices come from position() or 0..len, and no call shrinks travelers")]
    pub fn pull(&mut self, by: &str, free: &[(&str, usize)]) -> Vec<(String, String)> {
        let (stocks, lines) = (self.config.stocks.clone(), self.config.lines.clone());
        self.issue();
        let rank = |t: &Traveler| (stocks.iter().position(|s| *s == t.station).unwrap_or(usize::MAX), t.position);
        loop {
            let mut moved = false;
            for stock in &stocks {
                for i in 0..self.travelers.len() {
                    if self.next(i).as_ref() == Some(stock) {
                        self.move_to(i, stock, "", "");
                        moved = true;
                    }
                }
            }
            for line in lines.iter().rev() {
                let on = |station: &str| line.stations.iter().position(|s| s.name == station);
                // What the line carries goes before what would come onto it, the furthest along first.
                let mut feed: Vec<(usize, String)> = (0..self.travelers.len()).filter_map(|i| Some((i, self.next(i)?))).filter(|(_, to)| on(to).is_some()).collect();
                feed.sort_by_key(|&(i, _)| (std::cmp::Reverse(on(&self.travelers[i].station)), rank(&self.travelers[i])));
                for (i, to) in feed {
                    let carried = on(&self.travelers[i].station).is_some();
                    if self.room(&to, free) > 0 && (carried || self.wanted(i) && (line.count == 0 || self.carries(line, false) < line.count)) {
                        // Why it was sent back to stock goes with it onto the line.
                        let sent = self.travelers[i].evidence.last().filter(|e| e.name == ARRIVED).cloned().unwrap_or_default();
                        self.move_to(i, &to, &sent.verdict, &sent.note);
                        moved = true;
                    }
                }
            }
            if !moved {
                break;
            }
        }

        // What came onto a line is given the first of them with no work.
        for line in lines.iter().filter(|line| line.count > 0) {
            let mut on: Vec<usize> = (0..self.travelers.len()).filter(|&i| line.stations.iter().any(|s| s.name == self.travelers[i].station)).collect();
            on.sort_by_key(|&i| self.travelers[i].position);
            for &i in &on {
                if self.travelers[i].line == 0 {
                    self.travelers[i].line = (1..=line.count).find(|n| on.iter().all(|&other| self.travelers[other].line != *n)).unwrap_or(0);
                }
            }
        }

        let mut claimed = vec![];
        for &(worker, count) in free {
            let mut waiting: Vec<usize> = (0..self.travelers.len()).filter(|&i| self.claimable(i, worker)).collect();
            waiting.sort_by_key(|&i| self.travelers[i].position);
            let mut left = count;
            for i in waiting {
                let line = self.config.line(&self.travelers[i].station);
                if left == 0 || line.is_some_and(|line| line.count > 0 && self.carries(line, true) >= line.count) {
                    continue;
                }
                // Sent back from hold when every such line has a work, it waits for one.
                if line.is_some_and(|line| line.count > 0) && self.travelers[i].line == 0 {
                    continue;
                }
                left -= 1;
                self.runs += 1;
                let run = format!("{by}#{}", self.runs);
                let t = &mut self.travelers[i];
                t.state = State::Working;
                t.run = Some(run.clone());
                claimed.push((t.key.clone(), run));
            }
        }
        claimed
    }

    // Orders what stands to be ordered, read off the travelers: nothing is counted or kept beside them.
    fn issue(&mut self) {
        for Standing { kind, on, verdict, times } in self.config.standing.clone() {
            let (own, others): (Vec<&Traveler>, Vec<&Traveler>) = self.travelers.iter().partition(|t| t.kind == kind);
            let open = |t: &&Traveler| self.operations(t).last().is_some_and(|op| op.at != t.station);
            let since = own.iter().flat_map(|t| &t.evidence).map(|e| e.at).max();
            // A work says it once: what it said last is what it landed with.
            let mut said: Vec<&Evidence> = others.iter().filter_map(|t| t.evidence.iter().rev().find(|e| e.name == on)).filter(|e| since.is_none_or(|since| e.at > since)).collect();
            said.sort_by_key(|e| std::cmp::Reverse(e.at));
            let running = said.iter().take(times).filter(|e| e.verdict == verdict).count();
            let Some(last) = said.first().filter(|_| running == times && !own.iter().any(open)) else { continue };
            let why = if last.note.is_empty() { format!("{on} was {verdict} {times} times running") } else { last.note.clone() };
            let key = format!("{kind}-{}", own.len() + 1);
            let first = self.config.latest(&kind).and_then(|r| r.operations.first()).map(|op| op.at.clone());
            if let Some(Ok(t)) = first.map(|first| self.place(&kind, &key, &first)) {
                t.note = Some(why.clone());
                t.evidence.push(Evidence { station: t.station.clone(), ..Evidence::new(ISSUED, DONE).note(&why) });
            }
        }
    }

    /// Appends evidence to the traveler `key`: from the run that holds it, or,
    /// with no run, from outside (a person's decision, a deploy). A run that
    /// does not hold the traveler is refused. When the evidence ends the
    /// workflow the traveler is finished where it is, or sent where its
    /// routing says. Evidence named `hold` from outside sends it to hold, at
    /// the end of the step a run is on.
    #[expect(clippy::indexing_slicing, reason = "traveler indices come from position() or 0..len, and no call shrinks travelers")]
    pub fn record(&mut self, key: &str, run: Option<&str>, evidence: Vec<Evidence>) -> Result<(), String> {
        let i = match run {
            Some(run) => self.held(key, run)?,
            None => self.travelers.iter().position(|t| t.key == key).ok_or(format!("nothing named {key} is on the line"))?,
        };
        if evidence.iter().any(|e| e.name == ARRIVED) {
            return Err(format!("evidence may not be named {ARRIVED}"));
        }
        let t = &mut self.travelers[i];
        // News for a traveler that waited on some: its step is asked again. What it needs first is no news to its step.
        t.parked &= evidence.iter().all(|e| e.name == NEEDS);
        for mut e in evidence {
            e.station.clone_from(&t.station);
            e.run = run.map(str::to_string);
            t.evidence.push(e);
        }
        self.settle(i);
        // Someone outside asked for it to be held, by evidence named so: it goes once no run is in the middle of a step.
        let t = &self.travelers[i];
        let between = t.state == State::Waiting || t.state == State::Working && run.is_some();
        if let Some(ask) = t.visit().iter().rev().find(|e| e.name == HOLD).filter(|_| between && t.station != HOLD && self.steps(t).is_some()) {
            let note = ask.note.clone();
            self.move_to(i, HOLD, "held", &note);
        }
        Ok(())
    }

    /// The run `run` went away: `key` waits at its station again. Its evidence
    /// stays, so the next run takes up at the step it had reached.
    #[expect(clippy::indexing_slicing, reason = "traveler indices come from position() or 0..len, and no call shrinks travelers")]
    pub fn release(&mut self, key: &str, run: &str) -> Result<(), String> {
        let i = self.held(key, run)?;
        let t = &mut self.travelers[i];
        t.state = State::Waiting;
        t.run = None;
        // The line may have changed under the run, and nothing be left of its workflow.
        self.settle(i);
        Ok(())
    }

    /// The run `run` found `key`'s step waiting on someone outside (a person's
    /// decision, a check that has not reported): it waits at its station, and
    /// no worker is given it again until evidence is recorded on it.
    pub fn park(&mut self, key: &str, run: &str) -> Result<(), String> {
        self.release(key, run)?;
        let at = self.get(key).map(|t| self.at(t));
        if let (Some(t), Some(At::Step(step))) = (self.get_mut(key), at) {
            t.parked = true;
            t.waits_at = step;
        }
        Ok(())
    }

    /// Puts the travelers named in `keys` in that order among themselves: they
    /// share out the positions they already hold, so no other traveler's changes.
    #[expect(clippy::indexing_slicing, reason = "traveler indices come from position() or 0..len, and no call shrinks travelers")]
    pub fn reorder(&mut self, keys: &[&str]) {
        let mut named: Vec<usize> = (0..self.travelers.len()).filter(|&i| keys.contains(&self.travelers[i].key.as_str())).collect();
        let mut positions: Vec<usize> = named.iter().map(|&i| self.travelers[i].position).collect();
        positions.sort_unstable();
        named.sort_by_key(|&i| keys.iter().position(|k| *k == self.travelers[i].key));
        for (i, position) in named.into_iter().zip(positions) {
            self.travelers[i].position = position;
        }
    }

    /// Where `t` is in the workflow of the operation it is at. A step is done
    /// when its latest evidence this visit is `done` and is newer than the step
    /// before it and than any evidence that sends the work back to it. The
    /// work is at the first step that is not.
    pub fn at(&self, t: &Traveler) -> At {
        let Some(steps) = self.steps(t) else { return At::Nothing };
        let visit = t.visit();
        let mut before = None;
        for step in steps {
            let sent_back = visit.iter().rposition(|e| steps.iter().any(|s| s.name == e.name && s.on.get(&e.verdict) == Some(&step.name)));
            let mine = visit.iter().rposition(|e| e.name == step.name).filter(|&i| Some(i) > before && Some(i) > sent_back);
            match mine.and_then(|i| visit.get(i)).map(|e| e.verdict.as_str()) {
                Some(DONE) => before = mine,
                // A verdict no step routes ends the workflow, for the routing to send on.
                Some(verdict) if !step.on.contains_key(verdict) => return At::Ended(verdict.into()),
                _ => {
                    // Sent back three times running for the same reason: another try would be the fourth.
                    let same = sent_back.and_then(|i| visit.get(i)).is_some_and(|back| {
                        let last = visit.iter().rev().filter(|e| e.name == back.name).take(3);
                        last.filter(|e| e.verdict == back.verdict && e.note == back.note).count() == 3
                    });
                    if same || (step.limit > 0 && visit.iter().filter(|e| e.name == step.name).count() >= step.limit) {
                        return At::Ended(STUCK.into());
                    }
                    return At::Step(step.name.clone());
                }
            }
        }
        if self.missing(t).is_empty() {
            At::Ended(DONE.into())
        } else {
            At::Ended(INSUFFICIENT.into())
        }
    }

    /// The step the traveler `key` is to be worked at now, while a run holds it.
    pub fn step(&self, key: &str) -> Option<Step> {
        let t = self.get(key).filter(|t| t.state == State::Working)?;
        let At::Step(name) = self.at(t) else { return None };
        self.steps(t)?.iter().find(|s| s.name == name).cloned()
    }

    /// The step the traveler `key` waits at for someone outside (a person's decision, a check), while it is parked.
    pub fn waits(&self, key: &str) -> Option<Step> {
        let t = self.get(key).filter(|t| t.state == State::Waiting && t.parked)?;
        let At::Step(name) = self.at(t) else { return None };
        self.steps(t)?.iter().find(|s| s.name == name).cloned()
    }

    /// The operation of its routing the traveler is at; none at hold, or at a station its routing does not visit.
    pub fn operation(&self, t: &Traveler) -> Option<&Operation> {
        self.operations(t).iter().find(|o| o.at == t.station)
    }

    /// What the operation `t` is at produces that has not been recorded: this
    /// visit where a workflow runs, ever where the evidence comes from outside.
    pub fn missing(&self, t: &Traveler) -> Vec<String> {
        let Some(op) = self.operation(t) else { return vec![] };
        let there = |name: &String| match op.run {
            Some(_) => t.visit().iter().any(|e| &e.name == name),
            None => t.has(name),
        };
        op.produces.iter().filter(|name| !there(name)).cloned().collect()
    }

    fn operations(&self, t: &Traveler) -> &[Operation] {
        self.config.routing(&t.kind, t.version).map_or(&[], |r| &r.operations)
    }

    fn steps(&self, t: &Traveler) -> Option<&Vec<Step>> {
        let run = match t.station.as_str() {
            HOLD => self.config.hold.run.as_ref(),
            _ => self.operation(t)?.run.as_ref(),
        }?;
        self.config.workflow(run).map(|w| &w.steps)
    }

    fn held(&self, key: &str, run: &str) -> Result<usize, String> {
        self.travelers
            .iter()
            .position(|t| t.key == key && t.state == State::Working && t.run.as_deref() == Some(run))
            .ok_or(format!("{key} is not being worked by {run}"))
    }

    // Whether everything `t` needs has what `op` asks of its kit.
    fn ready(&self, t: &Traveler, op: &Operation) -> bool {
        op.kit.as_ref().is_none_or(|name| t.needs().iter().all(|key| self.get(key).is_some_and(|other| other.has(name))))
    }

    // Where finished traveler `i` is to go next, once its kit is full.
    #[expect(clippy::indexing_slicing, reason = "traveler indices come from position() or 0..len, and no call shrinks travelers")]
    fn next(&self, i: usize) -> Option<String> {
        let t = &self.travelers[i];
        let ops = self.operations(t);
        let next = ops.iter().position(|o| o.at == t.station).and_then(|at| ops.get(at + 1))?;
        (t.state == State::Finished && self.ready(t, next)).then(|| next.at.clone())
    }

    // Whether the stock that traveler `i` would be made for is short of it, or someone pulled it in. It is asked of
    // what rests in a stock: work under way goes on, from line to line too.
    #[expect(clippy::indexing_slicing, reason = "traveler indices come from position() or 0..len, and no call shrinks travelers")]
    fn wanted(&self, i: usize) -> bool {
        let t = &self.travelers[i];
        let ahead = self.operations(t).iter().skip_while(|op| op.at != t.station || !self.config.stocks.contains(&op.at)).skip(1).find(|op| self.config.stocks.contains(&op.at));
        let Some((stock, minimum)) = ahead.and_then(|op| self.config.minimum.get_key_value(&op.at)) else { return true };
        t.has(PULLED) || self.travelers.iter().filter(|t| self.supplies(t, stock)).count() < *minimum
    }

    // Whether `t` is ready work in `stock`, or on a line on its way there. One whose kit is not full is no use to who takes from it.
    fn supplies(&self, t: &Traveler, stock: &str) -> bool {
        let mut ahead = self.operations(t).iter().skip_while(|op| op.at != t.station).skip_while(|op| !self.config.stocks.contains(&op.at));
        ahead.next().is_some_and(|op| op.at == stock) && ahead.next().is_some_and(|op| self.ready(t, op))
    }

    #[expect(clippy::indexing_slicing, reason = "traveler indices come from position() or 0..len, and no call shrinks travelers")]
    fn claimable(&self, i: usize, worker: &str) -> bool {
        let t = &self.travelers[i];
        if t.state != State::Waiting || t.parked || self.steps(t).is_none() {
            return false;
        }
        match self.operation(t) {
            Some(op) => self.config.station(&t.station).is_some_and(|s| s.worker == worker) && self.ready(t, op),
            None => t.station == HOLD && self.config.hold.worker.as_deref() == Some(worker),
        }
    }

    // How many works are on `line`, or only those being worked. One at the end of its routing has left it.
    fn carries(&self, line: &Line, worked: bool) -> usize {
        let last = |t: &Traveler| t.state == State::Finished && self.operations(t).last().is_some_and(|op| op.at == t.station);
        let on = |t: &Traveler| line.stations.iter().any(|s| s.name == t.station) && !last(t);
        self.travelers.iter().filter(|t| on(t) && (!worked || t.state == State::Working)).count()
    }

    // How many more travelers `station` takes: as many as its worker is free for, past those already waiting there.
    // One parked waits on someone outside, not on a worker: it takes no worker's time.
    fn room(&self, station: &str, free: &[(&str, usize)]) -> usize {
        let Some(s) = self.config.station(station) else { return 0 };
        let here = self.travelers.iter().filter(|t| t.station == s.name && t.state == State::Waiting && !t.parked).count();
        free.iter().find(|(name, _)| *name == s.worker).map_or(0, |(_, count)| count.saturating_sub(here))
    }

    // How traveler `i` rests at `station`: waiting where something is still to happen, finished where nothing is.
    #[expect(clippy::indexing_slicing, reason = "traveler indices come from position() or 0..len, and no call shrinks travelers")]
    fn rest(&self, i: usize, station: &str) -> State {
        let t = &self.travelers[i];
        match self.operations(t).iter().find(|o| o.at == station) {
            Some(op) if op.run.is_none() && op.produces.iter().all(|name| t.has(name)) => State::Finished,
            None if station != HOLD => State::Finished,
            _ => State::Waiting,
        }
    }

    // Every move is on the traveler: where it came to rest, why, and what whoever sent it said.
    #[expect(clippy::indexing_slicing, reason = "traveler indices come from position() or 0..len, and no call shrinks travelers")]
    fn move_to(&mut self, i: usize, station: &str, why: &str, note: &str) {
        let state = self.rest(i, station);
        let line = |station: &str| self.config.line(station).map(|line| &line.name);
        let leaves = line(station) != line(&self.travelers[i].station);
        let t = &mut self.travelers[i];
        if leaves {
            t.line = 0;
        }
        // Hold remembers where it was taken off; anywhere else forgets.
        t.held_from = match (station, t.station.as_str()) {
            (HOLD, HOLD) => t.held_from.take(),
            (HOLD, from) => Some(from.to_string()),
            _ => None,
        };
        t.station = station.to_string();
        t.state = state;
        t.run = None;
        t.evidence.push(Evidence { station: station.into(), ..Evidence::new(ARRIVED, why).note(note) });
    }

    // New evidence is on traveler `i`: see what it changes.
    #[expect(clippy::indexing_slicing, reason = "traveler indices come from position() or 0..len, and no call shrinks travelers")]
    fn settle(&mut self, i: usize) {
        let t = &self.travelers[i];
        if t.state == State::Working {
            if let At::Ended(outcome) = self.at(t) {
                self.end(i, &outcome);
            }
            return;
        }
        // Waiting on someone outside at a step of a workflow, and they have said: the workflow may be over
        // (a check went green, an owner approved), with no worker there to end it.
        if t.state == State::Waiting && self.steps(t).is_some() {
            if let At::Ended(outcome) = self.at(t) {
                self.end(i, &outcome);
            }
            return;
        }
        // Nothing is worked here: evidence from outside may finish it, or show
        // it is already further on. It is never moved back.
        let ops = self.operations(t);
        let Some(at) = ops.iter().position(|o| o.at == t.station).filter(|&at| ops[at].run.is_none()) else { return };
        let waits = ops[at..].iter().take_while(|o| o.run.is_none());
        let reached = waits.enumerate().filter(|(_, o)| !o.produces.is_empty() && o.produces.iter().all(|name| t.has(name))).last();
        match reached {
            Some((0, _)) => self.travelers[i].state = State::Finished,
            Some((_, op)) => {
                let station = op.at.clone();
                self.move_to(i, &station, "", "");
            }
            None => {}
        }
    }

    // The workflow traveler `i` was in is over, with `outcome`.
    #[expect(clippy::indexing_slicing, reason = "traveler indices come from position() or 0..len, and no call shrinks travelers")]
    fn end(&mut self, i: usize, outcome: &str) {
        let t = &self.travelers[i];
        let note = match outcome {
            INSUFFICIENT => format!("missing evidence: {}", self.missing(t).join(", ")),
            _ => t.evidence.last().map_or_else(String::new, |e| e.note.clone()),
        };
        let to = match (t.station.as_str(), outcome) {
            // Put right at hold, it goes back where it came from.
            (HOLD, DONE) => t.held_from.clone(),
            (HOLD, _) => Some(HOLD.to_string()),
            _ => self.operation(t).and_then(|op| op.on.get(outcome)).cloned(),
        };
        match to {
            Some(to) => self.move_to(i, &to, outcome, &note),
            None if outcome == DONE => {
                let t = &mut self.travelers[i];
                t.state = State::Finished;
                t.run = None;
            }
            // An outcome the routing does not map is an exception.
            None => self.move_to(i, HOLD, outcome, &note),
        }
    }
}

/// One turn of a worker: pull, then work each traveler handed back, step by
/// step, until its run ends or a step is not yet done, which parks it until
/// evidence comes from outside. Gives the keys worked.
pub fn work(factory: &mut Factory, by: &str, free: &[(&str, usize)], hooks: &mut dyn Hooks) -> Vec<String> {
    let claimed = factory.pull(by, free);
    for (key, run) in &claimed {
        while let Some(step) = factory.step(key) {
            let Some(traveler) = factory.get(key).cloned() else { break };
            let mut left = hooks.perform(&step, &traveler);
            if !left.iter().any(|e| e.name == step.name) {
                #[expect(clippy::let_underscore_must_use, reason = "best effort: the run parks the traveler whether or not this was accepted")]
                let _ = factory.record(key, Some(run), left);
                #[expect(clippy::let_underscore_must_use, reason = "the run was just claimed, so it still holds the traveler")]
                let _ = factory.park(key, run);
                break;
            }
            left.extend(hooks.check(&step, &traveler, &left));
            if factory.record(key, Some(run), left).is_err() {
                break;
            }
        }
    }
    claimed.into_iter().map(|(key, _)| key).collect()
}
