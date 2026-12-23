# Factory

**Build a factory for any knowledge work.**

Set up the stations. Give each step to an AI agent, a script or a person. Nothing moves on until its step is done and its checks pass.

Write blog posts, build software, answer support tickets, close the books. If you can write down the steps, you can put them on a line.

New to the idea? Read [what a software factory is](https://codemyspec.com/blog/software-factory). For a full software line built on this engine, see the [CodeMySpec harness](https://github.com/Code-My-Spec/codemyspec-harness).

```mermaid
flowchart LR
  ideas --> draft
  subgraph write
    draft["draft (agent)"] --> lint["lint (script)"]
    lint -- failed --> draft
  end
  lint -- done --> approve["approve (person)"]
  approve -- rejected --> draft
  approve -- done --> ready
```

> **This is early.** The engine and runner work, and there is no release yet, so you build it from source. It has only been run on a Mac. Linux should work but is untested, and the examples need `sh`.

## Run a blog factory

For a longer walkthrough of this example, read [Build your first software factory](https://codemyspec.com/blog/build-your-first-software-factory).

You need [Rust](https://rustup.rs) and [Claude Code](https://claude.com/claude-code), signed in. To use another agent, change one line in [`examples/blog/step.sh`](examples/blog/step.sh).

```sh
git clone https://github.com/Code-My-Spec/factory
cd factory
cargo build --release --workspace
```

Start the factory:

```sh
target/release/harness serve examples/blog/factory.json --db blog.db --port 7879
```

In a second terminal, start the workers:

```sh
target/release/harness work --url http://127.0.0.1:7879 --free writer=1 --free editor=1
```

In a third, order a post:

```sh
curl -X POST localhost:7879/travelers \
  -d '{"kind": "post", "key": "why-factories-work", "station": "ideas"}'
```

The reply says `"state": "finished"`. `ideas` is a stock: the post rests there until the writer is free.

The workers' terminal prints each step as it starts and ends. To see where the post is at any time:

```sh
curl -s localhost:7879/travelers/why-factories-work
```

Claude writes the post to `posts/why-factories-work.md`, and a script checks its length. Then it stops and waits for you. Read it, and approve it:

```sh
curl -X POST localhost:7879/travelers/why-factories-work/evidence \
  -d '{"evidence": [{"name": "approve", "verdict": "done"}]}'
```

Send `"rejected"` instead of `"done"`, with a `"note"` beside it saying why, and it goes back to be written again. If you have `jq`, the writer is given your note.

To build software with GitHub Spec Kit on the factory, see [factory-spec-kit](https://github.com/Code-My-Spec/factory-spec-kit).

## How it works

| Word | What it means |
|---|---|
| **Station** | A place where work is done. |
| **Line** | Stations a piece of work goes through without being set down. Each line carries one piece, so how many there are of it is how much is worked at once. A piece holds its line until it leaves it, even while it waits. The step is told which one it is on, so each line can keep a workshop of its own. |
| **Stock** | An ordered list of work waiting between lines. A free line takes the top. One fed by two stocks takes from the one named first. |
| **Minimum** | How much ready work a stock is kept filled to. The line before it stops once that much is there or on its way, and starts again when some is taken. Work pulled in by hand goes on regardless. |
| **Standing order** | Work the factory orders itself: one of a kind, when the same evidence has come out the same way so many times running. No other is ordered while one is open. |
| **Worker** | Who does the work at a station, and how many pieces they can take at once. |
| **Kit** | The other work a piece needs finished first. It stays in stock, and the next one is taken, until its kit is full. |
| **Workflow** | The steps done at a station, in order. A failed step can send the work back to an earlier one. |
| **Routing** | The stations one kind of work visits. Different kinds can share stations and take different routes. |
| **Traveler** | The ticket that follows each piece of work, with a record of everything that happened to it. |
| **Hold** | Where work goes when something happens that no route covers, so a person can look. |

All of that is one JSON file. The steps themselves are any command you like: it gets its step and its work in the environment, and prints a verdict. That means you can use any agent, plugin or script you already have.

The engine in `src` is pure Rust, with no storage, files or clock. The `harness` adds those: it keeps the travelers in SQLite, answers HTTP and runs your commands.

## Build your own with a skill

The skills that build on this engine live in the Foreman plugin for Claude Code: [Code-My-Spec/plugins, `plugins/foreman/skills`](https://github.com/Code-My-Spec/plugins/tree/main/plugins/foreman/skills).

- `factory-builder` walks you from an interview to a running `factory.json` and step runner.
- `tooling-builder` equips one worker at one station: its skills, MCP config, scripts and guardrails.
- `stack-plugin-builder` adds a language or framework to the CodeMySpec harness.

A worked example built with them: [factory-django](https://github.com/Code-My-Spec/factory-django).

## Contribute

The most useful things right now:

- **Build a factory** and add it to `examples`. Pick work you know well.
- **Run it on Linux or Windows** and tell us what broke.
- **Use it with another agent** and show us the step.

Run the tests with `cargo test --workspace`. If you're planning something big, open an issue first.

## Who makes this

The factory comes from [CodeMySpec](https://codemyspec.com), which is like owning your own software company.

[Apache-2.0](LICENSE)
