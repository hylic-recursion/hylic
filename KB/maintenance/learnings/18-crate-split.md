# 18 — `ExecutorSpec`, the Spec/Session/Exec triple, and the four-crate split

**Problem.** `Funnel` (parallel) and `Fused` (sequential) executors
look very different at the resource level — Funnel wants a thread
pool, Fused wants nothing. The user-facing API should hide this; each
executor manages its own resource lifecycle. The library expresses
this via two traits: `ExecutorSpec` (lifecycle + resource GAT) and
`Executor` (computation, what `run` does).

## Minified Rust problem statement

`hylic/src/exec/mod.rs:38` (ANCHOR `executor_trait`):

```rust
pub trait Executor<N: 'static, R: 'static, D: Domain<N>, G: TreeOps<N> + 'static> {
    fn run<H: 'static>(&self, fold: &D::Fold<H, R>, graph: &G, root: &N) -> R;
}
```

`hylic/src/exec/mod.rs:54` (ANCHOR `executor_spec`):

```rust
pub trait ExecutorSpec: Copy {
    type Resource<'r> where Self: 'r;
    type Session<'s>: 's where Self: 's;
    fn attach(self, resource: Self::Resource<'_>) -> Self::Session<'_>;
    fn with_session<R>(&self, f: impl for<'s> FnOnce(&Self::Session<'s>) -> R) -> R;
}
```

`hylic/src/exec/mod.rs:72` (ANCHOR `exec_struct`):

```rust
pub struct Exec<D, S>(pub(crate) S, PhantomData<D>);
```

## Two traits, three roles

`ExecutorSpec` carries two GATs: `Resource<'r>` (what the session
borrows — `&Pool<'_>` for Funnel, `()` for Fused) and `Session<'s>`
(the session value produced by `attach` — `Funnel::Session<'_, P>` or
`Fused::Spec` itself). Three orthogonal roles:

- **Spec.** Implements `ExecutorSpec`. Cheap, `Copy`, configures the
  executor without binding to a resource.
- **Session.** What `attach` returns. Computation-ready: implements
  `Executor` directly.
- **Exec<D, S>.** User-facing wrapper. `D` (Domain) is a struct
  parameter, not a trait parameter — this is the GAT-on-trait
  inference workaround. `S` is either a Spec or a Session.

`Exec<D, S>` is `repr(transparent)` over `S`:

```rust
pub struct Exec<D, S>(pub(crate) S, PhantomData<D>);
```

The `D` ride-along moves the Domain choice from the call site (`run::<D>(...)`,
which Rust can't always infer) into the type of the wrapper itself.
`Exec<Shared, S>` and `Exec<Local, S>` are different types; the
inherent `run` method on each picks the right `D::Fold` projection.

## The user surface

Three call patterns, listed in `hylic/src/exec/mod.rs:7-22`:

```rust
// One-shot
dom::exec(funnel::Spec::default(8)).run(&fold, &treeish, &root);

// Session scope
dom::exec(funnel::Spec::default(8)).session(|s| {
    s.run(&fold, &treeish, &root);
});

// Explicit attach
funnel::Pool::with(8, |pool| {
    dom::exec(funnel::Spec::default(8)).attach(pool).run(&fold, &treeish, &root);
});
```

`dom::FUSED` (`hylic/src/domain/shared/mod.rs:21`) is a const for the
zero-resource Fused case:

```rust
pub const FUSED: Exec<super::Shared, fused::Spec> = Exec::new(fused::Spec);
```

Each domain ships its own `FUSED` const and `exec()` helper:
`hylic/src/domain/shared/mod.rs:24`,
`hylic/src/domain/local/mod.rs:22`,
`hylic/src/domain/owned/mod.rs:16`.

## Why both Specs and Sessions implement `Executor`

A Spec can run by routing through `with_session` — the spec creates a
resource internally, calls the session's `run`, and tears the
resource down. From `hylic/src/exec/variant/funnel/mod.rs:169`:

```rust
impl<N, R, D: Domain<N>, G, P: FunnelPolicy> Executor<N, R, D, G> for Spec<P>
where N: Clone + Send + 'static, R: Send + 'static,
      G: crate::ops::TreeOps<N> + Send + Sync + 'static,
{
    fn run<H: 'static>(&self, fold: &D::Fold<H, R>, graph: &G, root: &N) -> R {
        self.with_session(|session| Executor::<N, R, D, G>::run(session, fold, graph, root))
    }
}
```

The Session's `Executor` impl at `funnel/mod.rs:190` is the direct
dispatch path — resource is bound, no creation/teardown:

```rust
impl<N, R, D: Domain<N>, G, P: FunnelPolicy> Executor<N, R, D, G> for Session<'_, P>
where /* same bounds */ {
    fn run<H: 'static>(&self, fold: &D::Fold<H, R>, graph: &G, root: &N) -> R {
        dispatch::run_fold::<_, _, _, _, _, P>(fold, graph, root, self.pool_state, &self.spec)
    }
}
```

Fused short-circuits the lifecycle entirely
(`hylic/src/exec/variant/fused/mod.rs:18`):

```rust
impl ExecutorSpec for Spec {
    type Resource<'r> = ();
    type Session<'s> = Self;
    fn attach(self, _: Self::Resource<'_>) -> Self::Session<'_> { self }
    fn with_session<R>(&self, f: impl for<'s> FnOnce(&Self) -> R) -> R { f(self) }
}
```

Spec == Session for Fused; `attach(())` is identity. Funnel splits
the two — its Session holds `&'s pool::PoolState`.

## Funnel: `Resource<'r> = &'r Pool<'r>`

`hylic/src/exec/variant/funnel/mod.rs:154`:

```rust
impl<P: FunnelPolicy> ExecutorSpec for Spec<P> {
    type Resource<'r> = &'r Pool<'r>;
    type Session<'s> = Session<'s, P>;
    fn attach(self, pool: <Self as ExecutorSpec>::Resource<'_>) -> Session<'_, P> {
        Session { pool_state: pool.state, spec: self }
    }
    fn with_session<R>(&self, f: impl for<'s> FnOnce(&Session<'s, P>) -> R) -> R {
        Pool::with(self.default_pool_size, |pool| f(&(*self).attach(pool)))
    }
}
```

`Pool::with(n_workers, |pool| …)` is the scoped-thread-pool entry
point (covered in doc 16). `with_session` builds an internal pool
sized at `default_pool_size`; `attach(pool)` lets the user pass an
existing pool.

## The four-crate split

Workspace at `mb_resolver/Cargo.toml:1`:

```toml
[workspace]
members = [".", "hylic", "hylic-pipeline", "hylic-docs", "hylic-parallel-lifts", "hylic-benchmark"]
```

Pivots since the original monolith:

- **`hylic`** — core primitives. `Domain`, `Lift`, `ShapeLift`,
  `SeedLift`, `SeedNode`, `Fused`, `Funnel`, `LiftBare`, prelude.
- **`hylic-pipeline`** — Stage-1 (`SeedPipeline`, `TreeishPipeline`,
  `OwnedPipeline`) and Stage-2 (`Stage2Pipeline<Base, L>`) typestates,
  the per-domain sugar trait twins.
- **`hylic-benchmark`** — Rayon, Sequential, HyloSheque executors;
  microbenchmarks. Opt-in dev dep; never pulled in by `hylic` consumers.
- **`hylic-parallel-lifts`** — `WorkPool`, `ParEager`, `ParLazy`.
  `Lift` impls; combine with `LiftBare::run_on` or
  `Stage2Pipeline::then_lift`.

Connected via path deps. Each crate lives independently — adding a
sibling `hylic-frobnicate` requires no upstream change.

## Why split

- Removed ~4000 LOC of executor variants (Rayon, HyloSheque,
  Sequential) from hylic core. The core now ships only Fused +
  Funnel; benchmark infrastructure is opt-in via dev dep.
- `WorkPool` (in `hylic-parallel-lifts`) is now reusable by any
  consumer that wants scoped fork-join without inheriting the full
  hylic API. See doc 16.
- `hylic-pipeline` can evolve its typestate without breaking
  consumers who only use `LiftBare::run_on`.

## See also

- [05-funnel-executor.md](./05-funnel-executor.md) — Funnel internals
- [06-funnel-policies.md](./06-funnel-policies.md) — `Policy<Q, A, W>`
  axes; how the Spec composes them
- [15-parallel-lifts.md](./15-parallel-lifts.md) — `ParEager` /
  `ParLazy` in `hylic-parallel-lifts`
- [16-pool-executor.md](./16-pool-executor.md) — `WorkPool` (the
  fork-join sibling)
- [17-bare-lift.md](./17-bare-lift.md) — `LiftBare::run_on(&exec, …)`
  consumes any `Executor`
- `hylic-docs/book/src/executor-design/exec_pattern.md`
- `hylic-docs/book/src/executor-design/domain_integration.md`
- `hylic-docs/book/src/executor-design/policy_traits.md`
