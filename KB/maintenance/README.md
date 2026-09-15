# Maintenance plan — `mb_resolver` workspace

The forward-looking ownership document for this workspace. Replaces
the rolling per-feature plan tradition with a single index of:

- where the **library lives** today (high-level overview);
- the **development history** that produced it;
- a **technical-learnings library** distilled from the closed plans —
  serves as onboarding for new contributors AND a recall reference for
  the existing maintainer;
- a **mb_resolver architecture map** for the bash-side work.

Active per-feature plans (in `KB/.plans/<name>/`) continue to be the
right shape for non-trivial work-in-progress; this directory is where
their lessons land once they close.

## Layout

```
KB/
├── .plans/
│   ├── maintenance/                 # ← you are here
│   │   ├── README.md                # this file
│   │   ├── development-history.md   # timeline of major work
│   │   └── learnings/               # ← the synthesized content
│   │       ├── INDEX.md             # entry point
│   │       └── NN-topic.md          # one per rabbit hole
│   ├── seed-pipeline-unification/   # closed (kept for reference)
│   ├── stage2-base-run-unification/ # closed
│   ├── phd_visit/                   # architectural review notes
│   └── project-entry-refactor/      # closed
│
├── archive/                         # snapshots of past plans
│   └── pre-housekeeping-2026-04-28/
│       ├── mb_resolver-plans/
│       ├── hylic-plans/
│       ├── hylic-other/
│       └── RECENT.md
│
├── hylic/                           # hylic-crate KB (merged from hylic/KB/)
│   ├── creative-ideas/
│   ├── .performance-apr-1/
│   └── .performance-review/
│
├── mb_resolver/                     # mb_resolver-side architecture docs
│   ├── README.md
│   └── architecture/
│       ├── bash-interop.md
│       ├── mb-extraction.md
│       ├── resolution-engine.md
│       └── bashcap.md
│
├── .scratch-notes/                  # untouched
├── graph_and_tree_types.md
├── interesting_urls.txt
└── rake_compress.md
```

## What's in `learnings/`

Each `NN-<topic>.md` is one rabbit hole — a self-contained explanation of
a typing / runtime / architectural choice with concrete Rust code from the
real source. Documents are deliberately verbose at core points: GAT
projections, CPS signatures, `Wrap::Of<UN>` chains, `Send + Sync`
decoration on `Domain<N>::Grow<Seed, N>` are spelled out, not hidden
behind English. The first paragraph of each document states the problem
the way you would minimally describe it in Rust source.

## What's in `mb_resolver/`

mb_resolver-specific architecture: the bash interop layer (PTY+FIFO,
value marshalling, instrumentation codegen, capture trie), the
ManageBash extraction surface, the module-resolution engine that uses
hylic as its catamorphism backbone, and the bashcap tool. Onboarding
here is independent of the hylic side; the only shared concept is
`SeedPipeline` (reused for resolution) plus the executor.

## What's in `hylic/`

The non-plan parts of the hylic crate's old `KB/`: creative-ideas
catalogue (folds, lifts, treeishes that *could* be written),
performance review notes, benchmark snapshots from earlier sessions.
Kept verbatim; not synthesized into `learnings/` because the technical
content of these is mostly aspirational or session-specific rather
than load-bearing knowledge.

## How to use this directory

- **Onboarding:** start at `learnings/INDEX.md`. Each chapter cross-links
  to `hylic-docs/` for user-facing reference and to source files for
  ground truth.
- **Recall:** look up topics in `learnings/INDEX.md` by name; each entry
  has a one-line gloss and code-shape preview.
- **History:** see `development-history.md` for what shipped when and
  why; cross-references closed plans in `KB/.plans/<name>/` and the
  archive.
- **Active work:** prefer creating a new `KB/.plans/<plan-name>/` folder
  with `PLAN.md` + `STATUS.md` (the existing convention), then folding
  the lessons into `learnings/` once it closes.
