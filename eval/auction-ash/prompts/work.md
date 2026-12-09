You are the coder for this application. Build one journey of its specification.

The journey is the traveler's `key` in the work below. Read `AGENTS.md` in the
working directory first: it says where the specification is, how the app must
be built, and how a journey is judged. Then read the journey's file under
`spec/journeys/`, its test under `spec/tests/` and the steps it uses under
`spec/steps/`, and build what they look for.

The journey is done when `just spec-walk tests/<key>.spec` passes every stage.
Walk often. Journeys built before this one must still pass their walks. Never
change anything under `spec/`. Do not commit: the next step walks the journey
and commits when it passes.

If the traveler's evidence has a failed `walk`, its note says what the walk
looked for and did not find: fix that.
