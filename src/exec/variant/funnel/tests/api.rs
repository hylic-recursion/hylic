//! User-facing API tests.
//!
//! These test the public API surface as a user would write it —
//! one-shot, session scope, explicit attach, axis transformation,
//! named presets, arena tuning.

use super::*;

// ── One-shot execution ──────────────────────────────

#[test]
fn one_shot_default() {
    let fold = sum_fold();
    let graph = n_graph();
    let tree = big_tree(60, 4);
    let expected = Fused.run(&graph, &fold, tree);
    let result = Spec::default(n_threads()).run(&graph, &fold, tree);
    assert_eq!(result, expected);
}

// ── Session scope ───────────────────────────────────

#[test]
fn session_multi_run() {
    let fold = sum_fold();
    let graph = n_graph();
    let tree = big_tree(60, 4);
    let expected = Fused.run(&graph, &fold, tree);

    Spec::default(n_threads()).session(|s| {
        assert_eq!(s.run(&graph, &fold, tree), expected);
        assert_eq!(s.run(&graph, &fold, tree), expected);
    });
}

// ── Explicit attach ─────────────────────────────────

#[test]
fn explicit_attach() {
    let fold = sum_fold();
    let graph = n_graph();
    let tree = big_tree(60, 4);
    let expected = Fused.run(&graph, &fold, tree);

    Pool::with(n_threads(), |pool| {
        let exec = Spec::default(n_threads()).attach(pool);
        assert_eq!(exec.run(&graph, &fold, tree), expected);
    });
}

#[test]
fn attach_multi_run() {
    let fold = sum_fold();
    let graph = n_graph();
    let tree = big_tree(200, 6);
    let expected = Fused.run(&graph, &fold, tree);

    Pool::with(n_threads(), |pool| {
        let exec = Spec::default(n_threads()).attach(pool);
        for _ in 0..100 {
            assert_eq!(exec.run(&graph, &fold, tree), expected);
        }
    });
}

// ── All named presets ───────────────────────────────

#[test]
fn all_presets_correct() {
    let fold = sum_fold();
    let graph = n_graph();
    let tree = big_tree(200, 8);
    let expected = Fused.run(&graph, &fold, tree);
    let nt = n_threads();

    assert_eq!(Spec::default(nt).run(&graph, &fold, tree), expected, "Default");
    assert_eq!(Spec::for_wide_light(nt).run(&graph, &fold, tree), expected, "WideLight");
    assert_eq!(
        Spec::for_low_overhead(nt).run(&graph, &fold, tree),
        expected,
        "LowOverhead"
    );
    assert_eq!(
        Spec::for_high_throughput(nt).run(&graph, &fold, tree),
        expected,
        "HighThroughput"
    );
    assert_eq!(
        Spec::for_streaming_wide(nt).run(&graph, &fold, tree),
        expected,
        "StreamingWide"
    );
    assert_eq!(
        Spec::for_deep_narrow(nt).run(&graph, &fold, tree),
        expected,
        "DeepNarrow"
    );
}

#[test]
fn perworker_arrival_preset() {
    let fold = sum_fold();
    let graph = n_graph();
    let tree = big_tree(200, 6);
    let expected = Fused.run(&graph, &fold, tree);
    let nt = n_threads();

    let spec = Spec::<policy::PerWorkerArrival>::new(
        nt,
        super::super::queue::per_worker::PerWorkerSpec,
        super::super::accumulate::on_arrival::OnArrivalSpec,
        super::super::wake::every_push::EveryPushSpec,
    );
    assert_eq!(spec.run(&graph, &fold, tree), expected);
}

#[test]
fn shared_default_preset() {
    let fold = sum_fold();
    let graph = n_graph();
    let tree = big_tree(200, 6);
    let expected = Fused.run(&graph, &fold, tree);
    let nt = n_threads();

    let spec = Spec::<policy::SharedDefault>::new(
        nt,
        super::super::queue::shared::SharedSpec,
        super::super::accumulate::on_finalize::OnFinalizeSpec,
        super::super::wake::every_push::EveryPushSpec,
    );
    assert_eq!(spec.run(&graph, &fold, tree), expected);
}

// ── Axis transformation chains ──────────────────────

#[test]
fn transform_single_axis() {
    let fold = sum_fold();
    let graph = n_graph();
    let tree = big_tree(200, 8);
    let expected = Fused.run(&graph, &fold, tree);
    let nt = n_threads();

    // Change queue only
    let spec = Spec::default(nt).with_queue::<super::super::queue::Shared>(super::super::queue::shared::SharedSpec);
    assert_eq!(spec.run(&graph, &fold, tree), expected, "with_queue");

    // Change accumulate only
    let spec = Spec::default(nt)
        .with_accumulate::<super::super::accumulate::OnArrival>(super::super::accumulate::on_arrival::OnArrivalSpec);
    assert_eq!(spec.run(&graph, &fold, tree), expected, "with_accumulate");

    // Change wake only
    let spec = Spec::default(nt)
        .with_wake::<super::super::wake::OncePerBatch>(super::super::wake::once_per_batch::OncePerBatchSpec);
    assert_eq!(spec.run(&graph, &fold, tree), expected, "with_wake");
}

#[test]
fn transform_all_axes() {
    let fold = sum_fold();
    let graph = n_graph();
    let tree = big_tree(200, 8);
    let expected = Fused.run(&graph, &fold, tree);

    let spec = Spec::default(n_threads())
        .with_queue::<super::super::queue::Shared>(super::super::queue::shared::SharedSpec)
        .with_accumulate::<super::super::accumulate::OnArrival>(super::super::accumulate::on_arrival::OnArrivalSpec)
        .with_wake::<super::super::wake::OncePerBatch>(super::super::wake::once_per_batch::OncePerBatchSpec);
    assert_eq!(spec.run(&graph, &fold, tree), expected);
}

// ── Preset == default + transforms ──────────────────

#[test]
fn preset_equals_transformation() {
    let fold = sum_fold();
    let graph = n_graph();
    let tree = big_tree(200, 20);
    let nt = n_threads();

    let expected = Fused.run(&graph, &fold, tree);

    // WideLight preset
    let from_preset = Spec::for_wide_light(nt).run(&graph, &fold, tree);

    // Same axes via transformation
    let from_chain = (Spec::default(nt)
        .with_queue::<super::super::queue::Shared>(super::super::queue::shared::SharedSpec)
        .with_accumulate::<super::super::accumulate::OnArrival>(super::super::accumulate::on_arrival::OnArrivalSpec))
    .run(&graph, &fold, tree);

    assert_eq!(from_preset, expected);
    assert_eq!(from_chain, expected);
    assert_eq!(from_preset, from_chain);
}

// ── Growable arena ──────────────────────────────────

#[test]
fn growable_arena_small_and_large() {
    let fold = sum_fold();
    let graph = n_graph();
    let spec = Spec::default(n_threads());

    // Small tree: few arena allocations
    let small = big_tree(20, 3);
    let expected = Fused.run(&graph, &fold, small);
    assert_eq!(spec.run(&graph, &fold, small), expected);

    // Large tree: many arena allocations across multiple segments
    let large = big_tree(500, 8);
    let expected = Fused.run(&graph, &fold, large);
    assert_eq!(spec.run(&graph, &fold, large), expected);
}
