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

The reply says `"state": "finished"`. That is the state of the post at the `ideas` station, which has no work to do, so it moves on by itself.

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
| **Station** | A place where work stops to be worked on or to wait. Stations sit on **lines**. |
| **Worker** | Who does the work at a station, and how many pieces they can take at once. |
| **Workflow** | The steps done at a station, in order. A failed step can send the work back to an earlier one. |
| **Routing** | The stations one kind of work visits. Different kinds can share a line and take different routes. |
| **Traveler** | The ticket that follows each piece of work, with a record of everything that happened to it. |
| **Hold** | Where work goes when something happens that no route covers, so a person can look. |

All of that is one JSON file. The steps themselves are any command you like: it gets its step and its work in the environment, and prints a verdict. That means you can use any agent, plugin or script you already have.

The engine in `src` is pure Rust, with no storage, files or clock. The `harness` adds those: it keeps the travelers in SQLite, answers HTTP and runs your commands.

## Build your own with a skill

`skills/factory-builder/` is a skill for Claude Code and other agents that read skills. It interviews you about your process, designs the line on paper, writes the config and the step runner, and walks every route in a dry run before an agent spends anything. Copy the folder into `.claude/skills/` in your project and say "build a factory".

`sh skills/factory-builder/check.sh path/to/factory.json` checks a config on its own.

## Equip a worker with a skill

`skills/tooling-builder/` is the second skill. The engine moves the work. The tooling at each station is what makes the worker good at it. This skill builds one worker's tooling as a folder: its skills, its MCP config, its scripts and its guardrails. `equip.py` hands the folder to the agent and checks afterwards that it stayed out of the files it was told to. The Django line uses it: see `tooling/` in [factory-django](https://github.com/Code-My-Spec/factory-django).

## Contribute

The most useful things right now:

- **Build a factory** and add it to `examples`. Pick work you know well.
- **Run it on Linux or Windows** and tell us what broke.
- **Use it with another agent** and show us the step.

Run the tests with `cargo test --workspace`. If you're planning something big, open an issue first.

## Who makes this

The factory comes from [CodeMySpec](https://codemyspec.com), which is like owning your own software company.

[Apache-2.0](LICENSE)
