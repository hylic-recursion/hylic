# Honest concerns

Real frictions and accepted trade-offs.

## (1) Chain-tip types mention `SeedNode<N>` for leaky lifts

When a lift's MapH or MapR embeds the chain's input N at runtime
positions (today: `explainer_lift`, `explainer_describe_lift`), the
chain-tip type for a seed-rooted chain reads:

```rust
let r: ExplainerResult<SeedNode<u64>, u64, u64> = pipe.lift().explain().run(...);
```

Accepted because: the alternative (sentinel value, `n_φ` or
`seed_φ`) requires runtime equality dispatch and user-discipline for
non-collision. The sum-type cut is more honest, more elegant, and
type-system-enforced. User uses accessors (`is_entry_root`, `as_node`,
`into_node`, `map_node`).

## (2) `SeedNode<N>` appears in `Debug` output of explainer traces

The pre-built formatters in `hylic/src/prelude/explainer_format.rs` use
`{:?}` on `heap.node`. Today renders `LiftedNode { inner: Entry }`;
after rename will render `SeedNode { inner: EntryRoot }`. Cosmetic
but worth a custom `Debug` impl that renders `<entry-root>` for the
EntryRoot variant and delegates to `n`'s Debug for `Node(n)`.

Action: ship custom `Debug` for `SeedNode<N>` in Phase 1.

## (3) The `Wrap` trait's GAT has a uniform `Clone + 'static` bound on UN

`type Of<UN: Clone + 'static>: Clone + 'static`. This propagates to
sugar trait bounds. Today's library already requires `Clone + 'static`
on chain N at the trait level, so no new constraint on users. But
domain-generic Lift bodies that wanted `!Clone` N would have been
foreclosed; this design does not regress that, but does not open it
either.

## (4) `Stage2SugarsShared` blanket impl has a heavy `where` clause

The blanket impl looks roughly:
```rust
impl<Base, L, UN, H, R> Stage2SugarsShared<UN, H, R> for Stage2Pipeline<Base, L>
where Base: Stage2Base<Domain = Shared, H = H, R = R, UserN = UN>,
      L: Lift<Shared, <Base::Wrap as Wrap>::Of<UN>, H, R>,
      UN: Clone + Send + Sync + 'static,
      H: Clone + Send + Sync + 'static,
      R: Clone + Send + Sync + 'static,
      <Base::Wrap as Wrap>::Of<UN>: Clone + Send + Sync + 'static,
```

The `Wrap::Of<UN>` projection plus the GAT makes this clause non-trivial
for the trait solver. Compile times for this one impl block grow
modestly. Acceptable; not a bug, just real Rust trait-solver work.

If compile times become a problem, the fallback is to split the impl
into per-Base impls (one for `TreeishPipeline`, one for `SeedPipeline`)
with concrete `Of<UN>` types. Same code, different presentation.

## (5) Sugar dispatch under `Identity` wrap has a dead branch

```rust
match Base::Wrap::project::<UN>(cn) {
    Some(un) => user_w(un, ...),
    None => orig(cn),  // dead under Identity
}
```

The optimiser elides it; binary size is not affected. `cargo expand`
output shows a `match` that didn't exist before, cosmetic only.

## (6) Per-domain `entry_seeds` requires `D::Domain<()>::Graph<Seed>` to construct

The Local domain's `make_graph` still has `Send + Sync` on its closure
input (the `(a-uniform)` rule). So Local users build the entry_seeds
Edgy via a `Send + Sync + 'static` closure even though the storage is
`Rc`. This matches the existing pattern; not a regression.

The crack we close (#4 in the phd_visit critiques) is the *type-level*
`Edgy<(), Seed>` always being Shared even on Local pipelines. That
forced `Seed: Send + Sync` even on Local. Per-domain `Graph` removes
that. The closure-input `Send + Sync` survives — but the user can use
`make_graph_local` (or the per-domain `make_graph` that the trait now
exposes) when they have non-Send captures.

Verify: confirm the Domain trait's `make_graph` signature is what
allows this; if it's still uniform (one signature for all domains),
the per-domain leak persists at a different level. If so, we accept
or extend the Domain trait with a per-domain `make_graph` analogous to
`make_fold_unchecked` (but safe).

## (7) Migration cost on consumer crates

`hylic-docs`, `hylic-parallel-lifts`, `hylic-benchmark`, `mb_resolver`
all reference `LiftedNode` and the old Stage-2 types. Mechanical rename
+ a few real updates where chain-tip types need re-annotation. ~407
references; bounded.

`mb_resolver/src/resolve/pipeline/mod.rs` references in `run_top` and
type aliases (`ResolutionPipeline`, etc.) — straightforward.

## (8) Custom user lifts that use LiftedNode internals

Any downstream user who pattern-matched on `LiftedNode::Entry` /
`LiftedNode::Node(n)` directly (which they shouldn't have, given the
sealed variants) will break. The accessors (`is_entry`, `as_node`)
remain (renamed to `is_entry_root`, `as_node`). The deprecation alias
keeps the type name working for one cycle.

If we find external users in the workspace that did pattern-match,
they migrate to accessors. Internal call sites in the library used
the doc-hidden `lifted_node_internal` re-export; those become
`seed_node_internal` (or use the public accessors directly post-Phase 4).

## (9) The `Wrap::map` consumes `Self::Of<UN1>` by value

Required for `SeedNode::into_inner` to release the inner. For
`Identity`: `map(w, f) = f(w)` — value passes through.

For `map_n_bi` sugars that need `Wrap::map` in their internal-N
threading: the closure consumes the wrap once. Same as today's
`SeedNode::map_node` semantic.

## (10) The two Stage-2 type aliases stay

`LiftedPipeline` and `LiftedSeedPipeline` are deprecated aliases for
`Stage2Pipeline`. They remain visible for one release cycle for ergonomic
backward compatibility and discoverability ("I know about
`LiftedSeedPipeline`; oh, it's just `Stage2Pipeline` now").

After one cycle, drop the aliases entirely.

## (11) `mb_resolver`'s explainer test depends on the rename

The test `mb_resolver/src/resolve/pipeline/...` uses
`SeedExplainerResult::from_lifted` (or similar). After Phase 7 the call
becomes `.into()`. Mechanical migration.

## Things this design does NOT have problems with

- Composability: every sugar composes with every other; no typestate
  dead-end.
- Full generality: any Lift trait implementer can be composed.
- Type-level discipline: synthetic-root distinction enforced at compile
  time; no runtime invariant the user must maintain.
- User surface: lambdas type at `&UN` (= `&N`), readable.
- Local domain ergonomics: closures need not be `Send + Sync` for
  storage; only at construction (existing `(a-uniform)` discipline,
  not regressed).

## Open questions to resolve during execution

- (a) Should `lifted_node_internal` (renamed `seed_node_internal`) be
  deletable after Phase 4? Likely yes; verify in Phase 10.
- (b) Should the deprecated type aliases remain forever or one cycle?
  Recommendation: one cycle then remove.
- (c) Should `SeedExplainerResult` be renamed (e.g. `ForestExplainerResult`)?
  No — name is honest; "Seed" carries the provenance.
- (d) Should `Wrap` trait be public API or library-internal? Public —
  users authoring custom Bases (rare but possible) need it.
