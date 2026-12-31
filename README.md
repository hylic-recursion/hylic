# hylic

Computations over trees in Rust, sequential or in parallel.

One half says what the children of a node are, the other what a node comes to
once its children are done. An executor runs the two.

```rust
use hylic::prelude::*;

struct Dir { size: u64, children: Vec<Dir> }

let sizes = hylo(
    treeish_in(|d: &Dir| &d.children[..]),
    fold(|d: &&Dir| d.size, |sum: &mut u64, child: u64| *sum += child, |sum| sum),
);

let total = sizes.run(&Fused, &root);                     // on this thread
let total = sizes.run(&funnel::Spec::default(4), &root);  // and on four more
```

In the terms of recursion schemes this is a hylomorphism, `h = φ ∘ F h ∘ ψ`.
`Coalgebra` is ψ, `Algebra` is φ, and an `Executor` is `h`. The tree in
between is never built.

- **Any tree.** In memory, in a table, computed, or found on the way from
  seeds.
- **Children in order.** The funnel gives what the sequential run gives, for
  any `accumulate`.
- **Borrowing.** Closures may borrow, on the funnel as well. Nodes, heaps and
  results need no `Clone`.
- **Lifts.** `zip` adds a second computation to the pass, `filter` cuts
  branches, `explain` records how each result came about. The compiler
  inlines the chain.

The [book](https://hylic-recursion.github.io/hylic-docs) has a [quick
start](https://hylic-recursion.github.io/hylic-docs/quickstart.html), [the
design](https://hylic-recursion.github.io/hylic-docs/concepts/hylomorphism.html),
[the funnel in
depth](https://hylic-recursion.github.io/hylic-docs/funnel/overview.html),
[benchmarks](https://hylic-recursion.github.io/hylic-docs/cookbook/benchmarks.html)
and [how to move from
0.8](https://hylic-recursion.github.io/hylic-docs/moving.html).

## License

Licensed under the [MIT License](./LICENSE).
