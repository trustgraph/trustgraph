# Director session report

Additions to pr-session-report's sections. The improver reads it as the run's summary: the board's view and
a line per lane.

## When

- At each daily rotation, before the fresh session (`references/seats.md`, "A fresh session").
- At the stop rule, before `board.py close`.
- When the owner says Pause.

## The lanes

List the coordinator reports written since this session started:

```sh
../pr-protocol/scripts/aos-reports.py list --since <this session's start> --role pr-coordinator
```

One line each under Summary: lane, PRs merged, its worst Biting item. A lane with no report: say so, with its
thread id. Never read a lane's transcript yourself.

## Numbers

Count from the state file, the Log and the board.

```
board: #<n>
goal: <the Plan's goal, short>
lanes: <names>
seats_launched: <coordinators>, <adopters>
designers: <count>; councils: <count> (<members each>)
threads_settled: <count>
wakes: <count>; heartbeats: <count>
issues_scheduled: <count>; superseded: <count>; open_issues: <start> -> <end>
prs_merged: <count across lanes>
owner_messages: <count you wrote to the owner>
dead_seats: <count>; orphans: <count>
```

## Biting: what to look for

- A sweep line with no clear action, or a false flag (kind, frequency).
- A failed launch, or a seat or designer that never answered.
- A compaction or rotation that waited on a subagent, and for how long.
- A wake that read more than it needed.
- A lane that ran dry, and how long before you saw it.
