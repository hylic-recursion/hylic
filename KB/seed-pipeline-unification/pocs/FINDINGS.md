# POC findings — Phase 4 architectural exploration

## Summary

The Phase 4 unification (one canonical Stage-2 sugar surface for both
treeish-rooted and seed-rooted Bases) is **achievable in current Rust
(1.83+, current trait solver) without macros and without fidelity
loss** — by moving the lift-construction methods onto the `Wrap`
trait itself, and having the sugar-trait body forward through them
using exactly the same projection that appears in its own return
type.

The previous Phase 4 attempts failed because they tried to bridge
*two different* projections (sugar trait's return-type projection
versus a helper trait's associated type) inside a default body.
That specific bridge is what the solver refuses. A direct return
through the same projection works in every position we need.

## What POC-3 established about the solver

POC-3 (`poc-3-projection-probes/`) is a battery of diagnostic mod
files, each isolating one position where a multi-hop GAT projection
might or might not normalise.

| Probe | What it tests | Outcome |
|-------|---------------|---------|
| A | `<Self::W as Wrap>::Of<U>` in trait+impl method **return type** | ✅ reduces |
| B | Same projection in **argument** position | ✅ reduces |
| C | Same projection in **method where-clause** | ✅ reduces |
| D | Same projection in **trait header where-clause** | ✅ reduces |
| **E** | **Default body forwards through a *different* helper-trait projection** | ❌ **E0308** |
| F | Same projection on both sides of the impl signature | ✅ trivially |
| G | **Two-hop** projection `<<Self::B as Base>::W as Wrap>::Of<U>` in return type | ✅ reduces |

**E is the only failure.** The solver does not bridge two
extensionally-equal but syntactically-distinct projections inside a
default method body — even when both reduce to `U` for the same
impl. Every other position works, including the two-hop projection
that the actual Phase-4 problem uses.

## What POC-1 validated

POC-1 (`poc-1-wrap-method-dispatch/`) builds the actual architecture:

```text
Wrap                      -- trait with type Of<UN> + lift-builder methods
├── Identity              --   Of<UN> = UN; build_* methods are pass-through
└── SeedW                 --   Of<UN> = SeedNode<UN>; build_* methods peel

Stage2Base                -- selects which Wrap applies
├── TreeishBase           --   W = Identity
└── SeedBase              --   W = SeedW

Stage2Sugars (one trait)  -- single canonical body per sugar.
                             Default body forwards through
                             <Self::B::W as Wrap>::build_*::<UN, …>(w),
                             whose return type is exactly
                             <Self::B::W as Wrap>::Of<UN>-shaped.
```

5/5 tests pass, including:

- `chained_sugars_compose` — `pipe.wrap_init(…).wrap_init(…)` on a
  seed-rooted base, two sugars stacking, both with user closures
  over `&u64`. The chain N at the tip is `SeedNode<u64>`, witnessed
  by the static type assertion.
- `chain_n_witnesses` — compile-time proof that the projection
  reduces through both hops to the concrete `SeedNode<u64>` /
  `u64` for the respective Bases.

The trick that makes this work: **the sugar trait body and the
Wrap trait method use the SAME projection in their return types.**
The solver sees both as `<<B as Stage2Base>::W as Wrap>::Of<UN>`.
At the impl call site, that projection reduces (probe G's
two-hop case). Probe E's failure mode never arises because there's
only one projection chain, not two.

## What POC-2 ruled out

POC-2 (`poc-2-cps-sugar-dispatch/`) sketches a CPS-style alternative
where each sugar method takes a continuation receiving the new
pipeline. The CPS form compiles fine but produces this call shape:

```rust
pipe.wrap_init_cps(w, |p1|
    p1.wrap_init_cps(w2, |p2|
        p2.run(&exec, &seeds, h0)))
```

versus POC-1's:

```rust
pipe.wrap_init(w).wrap_init(w2).run(&exec, &seeds, h0)
```

CPS is unnecessary. Direct dispatch through `Wrap` works without it.

## What this implies for the actual codebase

To land Phase 4 in `hylic` + `hylic-pipeline`:

1. **Promote `Wrap` from a type-only trait to a dispatcher trait.**
   Add one method per Stage-2 sugar: `build_wrap_init`,
   `build_wrap_accumulate`, `build_wrap_finalize`, `build_zipmap`,
   `build_map_r_bi`, `build_filter_edges`, `build_wrap_visit`,
   `build_memoize_by`, `build_map_n_bi`, `build_explain`.

2. **Implement them on `Identity` and `SeedWrap`.** Identity bodies
   are pass-through to the existing `Domain::xxx_lift` constructors;
   SeedWrap bodies do the closure-peeling adaptation that the
   per-Base inherent files currently do.

3. **Replace the two sugar surfaces** (`LiftedSugarsShared/Local`
   blanket trait + `lifted_seed/sugars_*.rs` inherent files) with
   one `Stage2SugarsShared/Local` blanket trait. Body of each sugar
   becomes one line: `self.then_lift(<Self::Base::Wrap>::build_*::<…>(args))`.

4. **The Send/Sync split between Shared and Local** lives where it
   already does — on the closure-storage side of `Wrap`'s build
   methods, parameterised by domain. Two `Wrap` traits are not
   needed; one trait with domain-generic bounds suffices because
   the build method takes `D: ShapeCapable<Self::Of<UN>>` and the
   Send/Sync requirements ride on that.

5. **The mechanical-duplication accepted-debt entry** for
   `lifted_seed/sugars_*.rs` becomes obsolete. Shared/Local mirroring
   in the trait files remains its own (pre-existing) accepted debt.

Estimated LOC delta: −250 to −400 (the four sugar files collapse to
one trait + two thin Wrap impls).

## Order of work

To land cleanly:

1. Extend `Wrap` with `build_wrap_init` (one sugar). Implement on
   `Identity` and `SeedWrap`. Verify a smoke-test composition still
   runs.
2. One sugar at a time, port the rest. After each, delete the
   per-Base equivalent and verify tests stay green.
3. Once all sugars are on `Wrap`, write the `Stage2SugarsShared`
   blanket trait that forwards to them. Delete the four old sugar
   files.
4. Update docs (`pipeline_transformability.md` Appendix B, the
   sugars chapter).
5. Update the seed-pipeline-unification STATUS.md to mark Phase 4
   as `[x]`.

The architectural bet is now backed by a working POC. No solver
maturity wait. No macros. No fidelity loss.
