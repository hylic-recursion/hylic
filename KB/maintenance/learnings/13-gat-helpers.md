# 13 — GAT non-normalisation: where Rust gives up and what to do

**Problem.** Inside an `impl<D: Domain<N>> Foo for Bar<D, ...> { ... }` body,
the trait solver does not reduce `<D as Domain<N>>::Grow<Seed, N>` to its
storage form (`Arc<dyn Fn(&Seed) -> N + Send + Sync>` for `D = Shared`,
`Rc<dyn Fn(&Seed) -> N>` for `D = Local`) — even when the impl bound or call
context will, monomorphically, fix `D = Shared`. The equivalence holds at
the equality level but not at goal-resolution time. To get the storage form
where the user-facing `SeedLift::from_arc_grow` / `from_rc_grow` constructors
demand it, every call must happen in a scope where `Self` is pinned to one
concrete domain.

## Minified Rust problem statement

The fix lives in `hylic-pipeline/src/stage2/run/gat_helpers.rs` (the entire
file, 39 lines, two functions). Verbatim from
`hylic-pipeline/src/stage2/run/gat_helpers.rs:27`:

```rust,ignore
#[inline]
pub(crate) fn shared_grow_as_arc<Seed: 'static, NOut: 'static>(
    g: <Shared as Domain<NOut>>::Grow<Seed, NOut>,
) -> Arc<dyn Fn(&Seed) -> NOut + Send + Sync> {
    g
}

#[inline]
pub(crate) fn local_grow_as_rc<Seed: 'static, NOut: 'static>(
    g: <Local as Domain<NOut>>::Grow<Seed, NOut>,
) -> Rc<dyn Fn(&Seed) -> NOut> {
    g
}
```

The body of each helper is one line: the parameter, returned. No `into()`,
no `unsafe`, no transmute. The return type is the storage form of the GAT;
because `Self` is fixed to a single concrete domain inside the function
signature, the GAT normalises, and the implicit identity coercion type-checks.
At runtime, both calls are zero cost.

## Where the helpers are called from

The entire reason these exist is to bridge from the SeedPipeline's stored
grow GAT into `SeedLift::from_arc_grow` / `SeedLift::from_rc_grow`.

`hylic-pipeline/src/seed/stage2_base_shared.rs:46`:

```rust,ignore
let grow_arc: Arc<dyn Fn(&Seed) -> N + Send + Sync> =
    shared_grow_as_arc::<Seed, N>(self.grow.clone());
let pre = SeedLift::from_arc_grow(
    grow_arc,
    root_seeds,
    move || entry_heap.clone(),
);
```

The mirror in `hylic-pipeline/src/seed/stage2_base_local.rs:39`:

```rust,ignore
let grow_rc: Rc<dyn Fn(&Seed) -> N> =
    local_grow_as_rc::<Seed, N>(self.grow.clone());
let pre = SeedLift::from_rc_grow(
    grow_rc,
    root_seeds,
    move || entry_heap.clone(),
);
```

`self.grow.clone()` returns `<Shared as Domain<N>>::Grow<Seed, N>` (or
`<Local as Domain<N>>::Grow<Seed, N>`). Even though `Domain`'s GAT is defined
identically per-domain (see
`hylic/src/domain/mod.rs:92` for Shared and `:132` for Local), inside the
generic `impl Stage2Base for SeedPipeline<Shared, ...>` body the projection
type is *not* reduced. Without these helpers the assignment fails to
type-check. The helper bodies pin `Self`; assignment now succeeds.

The annotation on the let-binding of `grow_arc` is load-bearing — it asks
the compiler to coerce, and the coercion only succeeds because the helper's
return type is the concrete `Arc<dyn …>`. If you write `let grow_arc =
shared_grow_as_arc(self.grow.clone());`, you get back a value typed as the
helper's return — which is what's wanted.

## Why this is a quirk and not a bug

The trait `Domain<N>` (`hylic/src/domain/mod.rs:40`) declares
`type Grow<Seed: 'static, NOut: 'static>`. The Shared impl
(`hylic/src/domain/mod.rs:92`) sets it equal to `Arc<dyn Fn(&Seed) -> NOut +
Send + Sync>`. That is a definitional equality. Inside an impl that is
generic over `D: Domain<N>`, projecting `<D as Domain<N>>::Grow<Seed, N>` is
opaque — the solver has no impl to specialise against. Even if you add a
where-clause `where D = Shared`, that's not how trait solving works in
Rust today; equality constraints over `Self` parameters do not propagate
the impl's GAT body into the impl block's body.

The "fix" Rust would need is: when an impl body has equality constraints
that pin `Self` to one impl, normalise `Self`'s GATs against that impl. This
is a known long-tail rustc enhancement; until it lands, the only reliable
workaround is to leave the generic impl block, enter a per-domain scope,
and let the GAT normalise there. The helpers in `gat_helpers.rs` do exactly
that.

## Why there used to be 12 of these and now there are 2

Pre `stage2-base-run-unification`, the run path threaded the GAT shape
through manual fold-fusion and graph-fusion calls; each crossing required
its own helper. Post-unification, the run body
(`hylic-pipeline/src/stage2/run/mod.rs:98`) goes through
`TreeishSource::with_treeish` (which already speaks the GAT shape the
executor needs) and through `provide_run_essentials`, which is per-domain
and gives the GAT helpers a single calling site each. The doc-comment at
the top of `gat_helpers.rs` records the retirement explicitly:

> The graph/fold conversion helpers that previously lived here were retired
> when the unified Stage-2 run body switched from manual `D::fuse_grow_with_seeds`
> re-fusion to going through `TreeishSource::with_treeish`.

## How to recognise this pattern when adding new code

Symptom: in a generic-over-`D` impl body, you have a value of type `<D as
Domain<N>>::Grow<...>` (or `Graph<...>` or `Fold<...>`) and want to use a
constructor or call site that takes the storage form (`Arc<...>` etc.).
The compiler complains the types don't match. The diagnostic is unhelpful —
it shows the projected form on one side and the storage form on the other,
and does not tell you "they are equal but the solver won't normalise here."

Resolution: don't add a turbofish or a `transmute`. Add a `pub(crate) fn`
with the exact signature you need, body `g`, in `gat_helpers.rs`. Call it
from the per-domain impl. Keep the existing helpers' style (`#[inline]`,
zero-line body, the `Self`-pinning return type).

Helpers must live outside the generic impl. Putting the helper as an
associated function on a per-domain trait would also work (and is what
`Wrap`'s `WrapShared::build_*` does for the chain-tip type — see doc 10),
but for the simple GAT-normalisation case a free function is cheaper.

## See also

- [02 — The Domain system](./02-domain-system.md): the GAT trait declarations
  these helpers bridge.
- [10 — Wrap dispatch](./10-wrap-dispatch.md): the per-domain `WrapShared::build_*`
  pattern that uses the same `Self`-pinning trick at the trait-method level
  (the chain-tip `<Wrap as Wrap>::Of<UN>` projection).
- [11 — Stage2 base run unification](./11-stage2-base-run.md): why the
  graph/fold helpers retired and only the grow-helpers remain.
- [12 — The trait-twin Shared/Local pattern](./12-trait-twin.md): the
  duplication these helpers participate in.
- [19 — Accepted debts](./19-accepted-debts.md): "GAT non-normalisation in
  generic-impl bodies" is one of the entries.
- `hylic-docs/book/src/concepts/lifts.md`: the user-facing GAT view.
- `hylic-docs/book/src/pipeline/wrap_dispatch.md`: the chain-tip projection,
  same family of issue.
