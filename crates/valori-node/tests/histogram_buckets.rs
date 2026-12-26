// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.7 — verifies the REAL production bucket configuration
//! (`valori_node::telemetry::configure_histogram_buckets`, not a re-typed
//! copy) renders both duration and count histograms as real Prometheus
//! histograms (`_bucket`/`_sum`/`_count`), each with its own, different
//! bucket ladder.

use metrics_exporter_prometheus::PrometheusBuilder;
use valori_node::telemetry::configure_histogram_buckets;

#[test]
fn duration_and_count_metrics_use_different_bucket_ladders_and_render_as_histograms() {
    let recorder = configure_histogram_buckets(PrometheusBuilder::new()).build_recorder();
    let handle = recorder.handle();
    metrics::set_boxed_recorder(Box::new(recorder))
        .expect("this test is the only one in this binary that installs a recorder");

    // A duration metric (matched by the `_duration_seconds` suffix rule).
    metrics::histogram!("valori_http_request_duration_seconds", 0.01);
    // A count metric (matched by the explicit Matcher::Full list).
    metrics::histogram!("valori_vector_batch_size", 42.0);

    let text = handle.render();

    assert!(
        text.contains("# TYPE valori_http_request_duration_seconds histogram"),
        "duration metric must render as a real histogram: {text}"
    );
    assert!(
        text.contains("# TYPE valori_vector_batch_size histogram"),
        "count metric must render as a real histogram: {text}"
    );

    // Different ladders: the duration metric's buckets are sub-second
    // fractions (e.g. le="0.0001"); the count metric's are whole-number
    // item counts (e.g. le="5000") — they must not be the same bucket set.
    assert!(
        text.contains(r#"valori_http_request_duration_seconds_bucket{le="0.0001"}"#),
        "duration metric must use DURATION_BUCKETS: {text}"
    );
    assert!(
        text.contains(r#"valori_vector_batch_size_bucket{le="5000"}"#),
        "count metric must use COUNT_BUCKETS, not DURATION_BUCKETS: {text}"
    );
    assert!(
        !text.contains(r#"valori_vector_batch_size_bucket{le="0.0001"}"#),
        "count metric must NOT inherit the duration ladder"
    );

    // Both are histogram_quantile()-compatible (+Inf bucket present).
    assert!(text.contains(r#"valori_http_request_duration_seconds_bucket{le="+Inf"}"#));
    assert!(text.contains(r#"valori_vector_batch_size_bucket{le="+Inf"}"#));
}
