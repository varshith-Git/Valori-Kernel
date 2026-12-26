use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::RwLock;
use valori_node::api_keys::KeyStore;
use valori_node::config::NodeConfig;
use valori_node::engine::Engine;
use valori_node::server::{build_router_with_keys, SharedEngine};
use valori_node::EngineFromNodeConfig;

#[tokio::main(flavor = "multi_thread")]
async fn main() {
    // Docker HEALTHCHECK probe — connect to own TCP port, exit 0/1.
    // Distroless images have no curl; the binary is its own health probe.
    if std::env::args().any(|a| a == "--health-check") {
        let bind = std::env::var("VALORI_BIND").unwrap_or_else(|_| "0.0.0.0:3000".to_string());
        let port = bind.rsplit(':').next().unwrap_or("3000");
        match std::net::TcpStream::connect(format!("127.0.0.1:{port}")) {
            Ok(_) => std::process::exit(0),
            Err(_) => std::process::exit(1),
        }
    }

    // Initialize Telemetry (Logs + Metrics)
    valori_node::telemetry::init_telemetry();

    // Per-node process metrics (RSS / virtual memory / CPU). Sampled on a
    // fixed interval rather than per-request — see process_metrics.rs for
    // why CPU percent can't be measured in a handler.
    valori_node::process_metrics::spawn_process_metrics_task();

    if let Some(root) = std::env::var_os("VALORI_SHARED_ROOT") {
        assert!(
            std::env::var_os("VALORI_CLUSTER_MEMBERS").is_none(),
            "shared hosting cannot run in Raft mode"
        );
        let token = std::env::var("VALORI_SHARED_ADMIN_TOKEN")
            .expect("VALORI_SHARED_ADMIN_TOKEN is required");
        let capacity = std::env::var("VALORI_SHARED_MAX_PROJECTS")
            .unwrap_or_else(|_| "100".into())
            .parse()
            .expect("VALORI_SHARED_MAX_PROJECTS must be a positive integer");
        let host =
            valori_node::shared::SharedHost::open(std::path::Path::new(&root), &token, capacity)
                .unwrap_or_else(|e| panic!("shared hosting startup failed: {e}"));
        let bind = std::env::var("VALORI_BIND").unwrap_or_else(|_| "0.0.0.0:3000".into());
        let listener = TcpListener::bind(&bind)
            .await
            .expect("cannot bind shared node");
        axum::serve(listener, host.router())
            .with_graceful_shutdown(cluster_shutdown_signal())
            .await
            .unwrap();
        return;
    }

    // ── Boot-mode decision (Phase 2) ──────────────────────────────────────────
    // VALORI_CLUSTER_MEMBERS present → Raft cluster mode.
    // Absent → the standalone path below, unchanged.
    // A malformed topology is a hard stop — silently booting standalone on a
    // typo would be how you accidentally run two databases that each think
    // they're the real one.
    match valori_node::cluster::ClusterConfig::from_env() {
        Err(e) => {
            eprintln!("FATAL: cluster configuration invalid: {e}");
            std::process::exit(1);
        }
        Ok(Some(cluster_cfg)) => {
            run_cluster(cluster_cfg).await;
            return;
        }
        Ok(None) => { /* standalone — fall through */ }
    }

    let cfg = NodeConfig::default();

    tracing::info!("Initializing Valori Node with config: {:?}", cfg);

    // WP1 closeout A1: VALORI_WAL_FLUSH_EVERY > 1 trades durability for
    // throughput (see docs/DURABILITY.md's "Opt-in batching" section) — a
    // loud, impossible-to-miss startup warning, not just a doc comment,
    // since this is exactly the kind of setting that's easy to copy into a
    // production/customer-facing deployment without re-reading why it
    // exists. Any node intended to serve a paying customer (the Valori
    // Cloud dedicated/Docker-provisioned path — see docs/DURABILITY.md)
    // must leave this unset; shared-worker ("free tier") hosting is
    // unaffected regardless, since `shared.rs` always forces synchronous
    // fsync for every project irrespective of this env var.
    if let Some(n) = cfg.event_log_flush_every {
        if n > 1 {
            tracing::warn!(
                "VALORI_WAL_FLUSH_EVERY={n} is set — this node will acknowledge up to {n} \
                 single-event writes before fsyncing them. A crash can lose any of those \
                 acknowledged-but-unflushed writes. This is NEVER safe for a customer-facing \
                 (Valori Cloud) deployment. See docs/DURABILITY.md before using this in \
                 production."
            );
        }
    }

    // ── Storage connectivity gate ───────────────────────────────────────────
    // If VALORI_OBJECT_STORE_URL is set, the node must prove it can actually
    // write to and read from it BEFORE accepting any traffic — otherwise the
    // scheduled snapshot/WAL sweep (the whole point of configuring object
    // storage) fails silently hours later, invisible until someone needs a
    // restore that isn't there. A misconfigured bucket/credentials/region is
    // a deploy-time failure, not a runtime one: exit non-zero here, never
    // bind the listener, so the node never becomes Ready.
    verify_object_storage_or_exit().await;

    let mut engine = Engine::new(&cfg);

    // ── Phase 2.3: StorageProvider-backed recovery, made the default path ──
    // When the node was started with both VALORI_STORAGE_ROOT and
    // VALORI_PROJECT_ID (the daemon sets both for every project it spawns —
    // see `valori-daemon`'s runtime launcher), configure Engine with a real
    // `LocalStorageProvider` BEFORE recovery runs. `Engine::try_recover()`
    // itself checks for this and, when present, uses the manifest-driven
    // snapshot+WAL-tail path FIRST — this is what makes it the actual live
    // default rather than a path only tests exercise. A node started
    // without either env var (any deployment that predates them) silently
    // keeps today's pre-existing whole-process recovery, unchanged — the
    // explicit, disclosed compatibility boundary.
    if let (Some(root), Some(project_id)) = (cfg.storage_root.clone(), cfg.project_id) {
        match valori_storage::provider::local::LocalStorageProvider::open(&root) {
            Ok(provider) => {
                engine.configure_storage_provider(
                    std::sync::Arc::new(provider),
                    project_id,
                    cfg.project_name.as_deref(),
                );
                tracing::info!(
                    "StorageProvider configured: root={:?} project_id={}",
                    root,
                    project_id
                );
            }
            Err(e) => {
                tracing::error!(
                    "Failed to open LocalStorageProvider at {:?}: {e} — falling back to the \
                     legacy event-log/WAL/snapshot recovery path",
                    root
                );
            }
        }
    }

    // ── Crash Recovery ────────────────────────────────────────────────────────
    // Priority order (Phase 2.3): StorageProvider-backed manifest+snapshot+
    // WAL-tail recovery (when configured above) → event log (canonical
    // truth) → snapshot → legacy WAL (replayed on top of the snapshot, if
    // any) → fresh start. try_recover() never panics; on failure it logs
    // and continues with the next source. A corrupt snapshot no longer
    // kills the process.
    let mode = engine.try_recover();
    match mode {
        valori_node::engine::RecoveryMode::EventLog(n) => {
            tracing::info!("Recovered {} events from event log", n)
        }
        valori_node::engine::RecoveryMode::Snapshot => tracing::info!("Recovered from snapshot"),
        valori_node::engine::RecoveryMode::Wal(n) => {
            tracing::info!("Recovered {} commands from legacy WAL", n)
        }
        valori_node::engine::RecoveryMode::Fresh => {
            tracing::info!("Starting fresh (no prior state found)")
        }
        valori_node::engine::RecoveryMode::StorageProvider(lsn) => {
            tracing::info!(
                "Recovered via StorageProvider (manifest-driven), highest LSN {}",
                lsn
            )
        }
    }

    let shared_state: SharedEngine = Arc::new(RwLock::new(engine));

    // ── Auto-snapshot task ────────────────────────────────────────────────────
    // WP1.3: flush the EventCommitter's write buffer under the SAME write
    // lock used to take the snapshot, so the snapshot can never be ahead of
    // what's durably on the WAL (previously this task only read-locked and
    // saved, so a buffered-but-unflushed commit — possible whenever an
    // operator opts into VALORI_WAL_FLUSH_EVERY > 1 — could be captured in
    // the snapshot but not yet on disk; `try_recover`'s event-log-first
    // priority would then silently regress past it on restart).
    if let (Some(path), Some(secs)) = (cfg.snapshot_path.clone(), cfg.auto_snapshot_interval_secs) {
        let state_clone = shared_state.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(secs));
            loop {
                interval.tick().await;

                tracing::debug!("Auto-snapshotting...");
                let state_for_snap = state_clone.clone();
                let path_for_snap = path.clone();
                match tokio::task::spawn_blocking(move || {
                    let mut guard = state_for_snap.blocking_write();
                    guard.flush_pending_events()?;
                    guard.save_snapshot(Some(&path_for_snap))
                })
                .await
                {
                    Ok(Ok(_)) => tracing::info!("Snapshot saved to {:?}", path),
                    Ok(Err(e)) => tracing::error!("Snapshot failed: {:?}", e),
                    Err(e) => tracing::error!("Snapshot task panicked: {:?}", e),
                }
            }
        });
    }

    // ── WAL flush backstop ───────────────────────────────────────────────────
    // WP1.1/1.2: bounds how long a buffered-but-unflushed commit can sit
    // before reaching disk. Only spawned when an operator has explicitly
    // opted into batching via VALORI_WAL_FLUSH_EVERY > 1 — under the default
    // (synchronous, flush_every=1) write_buf is always empty between commits,
    // so this task would be a pure no-op write-lock acquisition every tick
    // with zero benefit; not spawning it at all avoids that perpetual
    // contention point under the recommended default.
    if cfg.event_log_path.is_some() && cfg.event_log_flush_every.is_some_and(|n| n > 1) {
        let state_clone = shared_state.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(1));
            loop {
                interval.tick().await;
                let state_for_flush = state_clone.clone();
                match tokio::task::spawn_blocking(move || {
                    state_for_flush.blocking_write().flush_pending_events()
                })
                .await
                {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => tracing::error!("WAL flush backstop failed: {:?}", e),
                    Err(e) => tracing::error!("WAL flush backstop task panicked: {:?}", e),
                }
            }
        });
    }

    let key_store = Arc::new(KeyStore::new(cfg.keys_path.clone()));
    let receipt_store = Arc::new(valori_effect::ReceiptStore::new(256));
    let mut app = build_router_with_keys(
        shared_state.clone(),
        cfg.auth_token.clone(),
        cfg.cors_origin.clone(),
        key_store,
        receipt_store,
    );

    // ── Phase 2 WP2.1: private metrics listener ─────────────────────────────
    if cfg.metrics_enabled {
        app = app.layer(axum::middleware::from_fn(
            valori_node::private_metrics::block_public_metrics,
        ));
        valori_node::private_metrics::spawn_private_metrics_listener(
            cfg.metrics_bind,
            valori_node::server::build_metrics_only_router(shared_state.clone()),
        )
        .await;
    }

    let addr = cfg.bind_addr;
    tracing::info!("Listening on {}", addr);

    // ── Replication mode ──────────────────────────────────────────────────────
    if let valori_node::config::NodeMode::Follower { leader_url } = cfg.mode {
        tracing::info!("Node starting in FOLLOWER mode. Leader: {}", leader_url);
        let state_clone = shared_state.clone();
        tokio::spawn(async move {
            valori_node::replication::run_follower_loop(state_clone, leader_url).await;
        });
    } else {
        tracing::info!("Node starting in LEADER mode.");
    }

    let listener = TcpListener::bind(addr).await.unwrap_or_else(|e| {
        let msg = if e.kind() == std::io::ErrorKind::AddrInUse {
            format!(
                "Port {} is already in use — set VALORI_BIND to a free port (e.g. VALORI_BIND=0.0.0.0:3001)",
                addr
            )
        } else {
            format!("Cannot bind to {addr}: {e}")
        };
        eprintln!("FATAL: {msg}");
        std::process::exit(1);
    });
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal(
            shared_state.clone(),
            cfg.snapshot_path.clone(),
        ))
        .await
        .unwrap();
}

/// No-op if `VALORI_OBJECT_STORE_URL` is unset (object storage is optional).
/// If it's set, this must succeed or the process exits before ever binding
/// its listener — see the FATAL log line below for exactly what to check
/// (bucket/prefix, credentials, region, endpoint, network reachability from
/// this host to the object store).
async fn verify_object_storage_or_exit() {
    let Some(url) = std::env::var("VALORI_OBJECT_STORE_URL").ok() else {
        return;
    };

    let backend = match valori_storage::object_store::ObjectStoreBackend::from_url(&url) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("FATAL: VALORI_OBJECT_STORE_URL={url:?} is set but invalid: {e}");
            std::process::exit(1);
        }
    };

    match backend.check_connectivity().await {
        Ok(()) => {
            tracing::info!("object store connectivity check passed ({url})");
        }
        Err(e) => {
            eprintln!(
                "FATAL: object store connectivity check failed for {url:?}: {e} — \
                 refusing to start (check bucket/prefix, credentials, region, \
                 endpoint, and network reachability)"
            );
            std::process::exit(1);
        }
    }
}

/// Resolve on SIGTERM / Ctrl-C. Before returning (which lets axum drain and exit)
/// write a final snapshot if a snapshot path is configured. The WAL already
/// guarantees durability — this just keeps the next start instant. Snapshot-on-close.
async fn shutdown_signal(state: SharedEngine, snapshot_path: Option<std::path::PathBuf>) {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c   => {}
        _ = terminate => {}
    }

    // S8 fix: flush any single-event commits (create_collection/
    // drop_collection) still buffered in the EventCommitter before
    // shutdown — previously relied solely on Engine::drop(), which is not
    // guaranteed to fire (background tasks can keep the Arc<RwLock<Engine>>
    // alive past this point).
    //
    // WP1 closeout A2: flush and save MUST happen under ONE write-lock
    // acquisition, not two separate ones (the previous version of this
    // function took a write lock to flush, released it, then took a
    // SEPARATE read lock to snapshot — its own comment claimed "in the same
    // locked scope," which was not actually true of the code). The gap
    // between two separate acquisitions lets an in-flight write (still
    // draining during axum's graceful shutdown) land in between, so the
    // snapshot step could capture a version newer than what was just
    // flushed, or — combined with a concurrent manual snapshot call — this
    // step's own publish could race another caller's. `save_snapshot`'s
    // per-process publish-version guard (`Engine::snapshot_publish_version`)
    // defends against the resulting symptom regardless, but holding one
    // lock across both steps here removes the actual gap that created it.
    tracing::info!("Shutdown signal received — flushing pending events and saving final snapshot");
    let result = tokio::task::spawn_blocking(move || {
        let mut guard = state.blocking_write();
        guard.flush_pending_events()?;
        match &snapshot_path {
            Some(path) => guard.save_snapshot(Some(path.as_path())).map(Some),
            None => Ok(None),
        }
    })
    .await;
    match result {
        Ok(Ok(Some(_))) => tracing::info!("Pending events flushed; final snapshot saved"),
        Ok(Ok(None)) => tracing::info!("Pending events flushed (no snapshot path configured)"),
        Ok(Err(e)) => tracing::error!(
            "Shutdown flush/snapshot failed (WAL remains the durable source of truth): {:?}",
            e
        ),
        Err(e) => tracing::error!("Shutdown flush/snapshot task panicked: {:?}", e),
    }
}

// ── Cluster mode (Phase 2) ────────────────────────────────────────────────────

async fn run_cluster(cluster_cfg: valori_node::cluster::ClusterConfig) {
    use valori_node::cluster::bootstrap_cluster;
    use valori_node::cluster_server::build_cluster_router;

    let node_cfg = NodeConfig::default();

    tracing::info!(
        node_id = cluster_cfg.node_id,
        members = cluster_cfg.members.len(),
        tls = cluster_cfg.tls.is_some(),
        persistent_raft_log = cluster_cfg.raft_log_path.is_some(),
        "Booting in CLUSTER mode"
    );

    // Same storage connectivity gate as the standalone path above — cluster
    // nodes must also refuse to become Ready on a misconfigured object store.
    verify_object_storage_or_exit().await;

    if node_cfg.event_log_path.is_none() {
        tracing::warn!(
            "VALORI_EVENT_LOG_PATH is not set — cluster running WITHOUT an \
             audit log. Committed events are replicated but not chained to \
             disk on this node."
        );
    }

    // WP2 B8: API keys are per-node, never Raft-replicated — a key created
    // via this node is invisible to every other node in the cluster, and
    // (separately) revoking a key here does not revoke it anywhere else.
    // This is a real, documented limitation, not a bug this repo can fix
    // with bounded effort (see docs/AUTHORIZATION.md's "Cluster behavior"
    // section) — a loud startup warning, same pattern as the WP1 durability
    // warning above, since it's easy to assume key management "just works"
    // the way everything else in this router does across the cluster.
    tracing::warn!(
        "CLUSTER MODE: API keys created via this node's /v1/keys endpoint are \
         NOT replicated to other cluster nodes and are NOT visible to them. \
         Revoking a key on this node does not revoke it on any other node. \
         For cluster deployments, prefer the shared VALORI_AUTH_TOKEN (works \
         identically on every node) for consistent cluster-wide \
         authentication. See docs/AUTHORIZATION.md before relying on \
         per-key scoping in a cluster deployment."
    );

    // Phase S13: bootstrap_cluster builds a real per-shard audit sink for
    // every shard itself (quorum-committed events land in each shard's own
    // chained events.log, same format the standalone path and valori-verify
    // use) — this just passes the raw path + rotation config through instead
    // of pre-constructing a single EventLogWriter/EventLogAuditSink here.
    let rotation_bytes = match node_cfg.event_log_rotation_bytes {
        Some(0) => None,
        other => other,
    };
    let handle = bootstrap_cluster(
        &cluster_cfg,
        node_cfg.event_log_path.as_deref(),
        rotation_bytes,
    )
    .await
    .unwrap_or_else(|e| {
        eprintln!("FATAL: cluster bootstrap failed: {e}");
        std::process::exit(1);
    });
    tracing::info!("Raft listening on {}", handle.raft_addr);

    let mut app = build_cluster_router(&handle, handle.event_log_writer.clone());

    // ── Phase 2 WP2.1: private metrics listener (cluster mode) ──────────────
    if node_cfg.metrics_enabled {
        app = app.layer(axum::middleware::from_fn(
            valori_node::private_metrics::block_public_metrics,
        ));
        valori_node::private_metrics::spawn_private_metrics_listener(
            node_cfg.metrics_bind,
            valori_node::cluster_server::build_metrics_only_router(),
        )
        .await;
    }

    let addr = node_cfg.bind_addr;
    tracing::info!("HTTP API listening on {addr}");

    let listener = TcpListener::bind(addr).await.unwrap_or_else(|e| {
        let msg = if e.kind() == std::io::ErrorKind::AddrInUse {
            format!(
                "Port {} is already in use — set VALORI_BIND to a free port (e.g. VALORI_BIND=0.0.0.0:3001)",
                addr
            )
        } else {
            format!("Cannot bind to {addr}: {e}")
        };
        eprintln!("FATAL: {msg}");
        std::process::exit(1);
    });
    axum::serve(listener, app)
        .with_graceful_shutdown(cluster_shutdown_signal())
        .await
        .unwrap();
}

/// Resolve on SIGTERM / Ctrl-C so axum drains in-flight requests and the
/// process exits cleanly — Raft's redb log is the durable store in cluster
/// mode, and a clean exit lets redb release its file lock and flush.
async fn cluster_shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c   => {}
        _ = terminate => {}
    }
    tracing::info!("Shutdown signal received — draining and exiting (Raft log is durable)");
}
