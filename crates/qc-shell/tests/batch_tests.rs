use qc_core::converter::{ConversionError, EngineId};
use qc_shell::{aggregate_invocation, max_parallelism_for, run_batch, BatchConfig, BatchRole};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

static TEST_PIPE_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_test_pipe_cfg(debounce_ms: u64, max_wait_ms: u64) -> BatchConfig {
    let pid = std::process::id();
    let seq = TEST_PIPE_SEQ.fetch_add(1, Ordering::Relaxed);
    BatchConfig {
        pipe_prefix: format!("QuickConvert-test-{pid}-{seq}"),
        debounce_ms,
        max_wait_ms,
    }
}

#[test]
fn concurrent_invocations_aggregate_into_single_coordinator_batch() {
    let cfg = unique_test_pipe_cfg(150, 800);
    let count = 8usize;
    let barrier = Arc::new(Barrier::new(count));

    let expected_paths: Vec<PathBuf> = (0..count)
        .map(|i| PathBuf::from(format!(r"C:\Users\Şükrü\photo {i}.jpg")))
        .collect();

    let handles: Vec<_> = expected_paths
        .iter()
        .cloned()
        .map(|path| {
            let cfg = cfg.clone();
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                aggregate_invocation("png", path, &cfg)
            })
        })
        .collect();

    let mut coordinators = Vec::new();
    let mut delegated = 0usize;
    for handle in handles {
        let role = handle
            .join()
            .expect("worker thread panicked")
            .expect("aggregate_invocation failed");
        match role {
            BatchRole::Coordinator(paths) => coordinators.push(paths),
            BatchRole::DelegatedToCoordinator => delegated += 1,
        }
    }

    assert_eq!(
        coordinators.len(),
        1,
        "expected exactly 1 coordinator, got {}",
        coordinators.len()
    );
    assert_eq!(delegated, count - 1);

    let collected: BTreeSet<PathBuf> = coordinators.into_iter().next().unwrap().into_iter().collect();
    let expected: BTreeSet<PathBuf> = expected_paths.into_iter().collect();
    assert_eq!(collected, expected, "zero paths may be dropped or altered");
}

#[test]
fn concurrent_15_invocations_never_drop_paths() {
    let cfg = unique_test_pipe_cfg(180, 1200);
    let count = 15usize;
    let barrier = Arc::new(Barrier::new(count));

    let expected_paths: Vec<PathBuf> = (0..count)
        .map(|i| PathBuf::from(format!(r"D:\Belgeler\Çok Güzel\dosya {i}.webp")))
        .collect();

    let handles: Vec<_> = expected_paths
        .iter()
        .cloned()
        .map(|path| {
            let cfg = cfg.clone();
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                aggregate_invocation(".PNG", path, &cfg)
            })
        })
        .collect();

    let mut all_collected = BTreeSet::new();
    let mut coordinator_count = 0usize;
    for handle in handles {
        match handle
            .join()
            .expect("thread panicked")
            .expect("aggregate_invocation failed")
        {
            BatchRole::Coordinator(paths) => {
                coordinator_count += 1;
                all_collected.extend(paths);
            }
            BatchRole::DelegatedToCoordinator => {}
        }
    }

    assert!(
        coordinator_count >= 1,
        "at least 1 coordinator must run"
    );
    assert_eq!(
        coordinator_count, 1,
        "all 15 threads should fit into a single coordinator window"
    );
    let expected: BTreeSet<PathBuf> = expected_paths.into_iter().collect();
    assert_eq!(all_collected, expected);
}

#[test]
fn sequential_batches_after_window_do_not_deadlock() {
    let cfg = unique_test_pipe_cfg(60, 300);

    // Batch 1: 3 concurrent invocations.
    let barrier1 = Arc::new(Barrier::new(3));
    let batch1_paths: Vec<PathBuf> = (0..3)
        .map(|i| PathBuf::from(format!(r"C:\Batch1\file_{i}.jpg")))
        .collect();
    let handles1: Vec<_> = batch1_paths
        .iter()
        .cloned()
        .map(|p| {
            let cfg = cfg.clone();
            let b = Arc::clone(&barrier1);
            std::thread::spawn(move || {
                b.wait();
                aggregate_invocation("webp", p, &cfg).unwrap()
            })
        })
        .collect();

    let mut batch1_collected = BTreeSet::new();
    let mut coords1 = 0usize;
    for h in handles1 {
        if let BatchRole::Coordinator(paths) = h.join().unwrap() {
            coords1 += 1;
            batch1_collected.extend(paths);
        }
    }
    assert_eq!(coords1, 1);
    assert_eq!(batch1_collected, batch1_paths.into_iter().collect());

    // Batch 2 on the exact same pipe name after batch 1 has finished.
    let barrier2 = Arc::new(Barrier::new(4));
    let batch2_paths: Vec<PathBuf> = (0..4)
        .map(|i| PathBuf::from(format!(r"C:\Batch2\file_{i}.jpg")))
        .collect();
    let handles2: Vec<_> = batch2_paths
        .iter()
        .cloned()
        .map(|p| {
            let cfg = cfg.clone();
            let b = Arc::clone(&barrier2);
            std::thread::spawn(move || {
                b.wait();
                aggregate_invocation("webp", p, &cfg).unwrap()
            })
        })
        .collect();

    let mut batch2_collected = BTreeSet::new();
    let mut coords2 = 0usize;
    for h in handles2 {
        if let BatchRole::Coordinator(paths) = h.join().unwrap() {
            coords2 += 1;
            batch2_collected.extend(paths);
        }
    }
    assert_eq!(coords2, 1);
    assert_eq!(batch2_collected, batch2_paths.into_iter().collect());
}

#[test]
fn staggered_arrivals_respect_debounce_and_max_wait_cap() {
    let cfg = unique_test_pipe_cfg(90, 220);
    let start = Instant::now();

    let cfg0 = cfg.clone();
    let h0 = std::thread::spawn(move || {
        aggregate_invocation("tar.gz", PathBuf::from(r"C:\Arc\a.txt"), &cfg0).unwrap()
    });

    // Arrive 50ms later (< 90ms debounce), extending debounce window.
    std::thread::sleep(Duration::from_millis(50));
    let cfg1 = cfg.clone();
    let h1 = std::thread::spawn(move || {
        aggregate_invocation(".TAR.GZ", PathBuf::from(r"C:\Arc\b.txt"), &cfg1).unwrap()
    });

    // Arrive another 60ms later (t=110ms, still within extended debounce).
    std::thread::sleep(Duration::from_millis(60));
    let cfg2 = cfg.clone();
    let h2 = std::thread::spawn(move || {
        aggregate_invocation("tar.gz", PathBuf::from(r"C:\Arc\c.txt"), &cfg2).unwrap()
    });

    let mut collected = BTreeSet::new();
    for h in [h0, h1, h2] {
        if let BatchRole::Coordinator(paths) = h.join().unwrap() {
            collected.extend(paths);
        }
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(700),
        "batch should finish near debounce/max_wait cap, took {elapsed:?}"
    );
    let expected: BTreeSet<PathBuf> = [
        PathBuf::from(r"C:\Arc\a.txt"),
        PathBuf::from(r"C:\Arc\b.txt"),
        PathBuf::from(r"C:\Arc\c.txt"),
    ]
    .into_iter()
    .collect();
    assert_eq!(collected, expected);
}

#[test]
fn default_config_matches_spec_and_single_file_returns_self() {
    let def = BatchConfig::default();
    assert_eq!(def.pipe_prefix, "QuickConvert-batch");
    assert_eq!(def.debounce_ms, 150);
    assert_eq!(def.max_wait_ms, 500);

    let cfg = unique_test_pipe_cfg(30, 60);
    let single = PathBuf::from(r"C:\Users\Şükrü\only one.png");
    let role = aggregate_invocation("jpg", single.clone(), &cfg).unwrap();
    assert_eq!(role, BatchRole::Coordinator(vec![single]));
}

#[test]
fn worker_pool_respects_parallelism_bound_and_cancellation() {
    let items: Vec<PathBuf> = (0..6)
        .map(|i| PathBuf::from(format!("input_{i}.png")))
        .collect();
    let cancel = AtomicBool::new(false);
    let active = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);

    let results = run_batch(items.clone(), 2, &cancel, |path| {
        let cur = active.fetch_add(1, Ordering::SeqCst) + 1;
        peak.fetch_max(cur, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(20));
        active.fetch_sub(1, Ordering::SeqCst);
        Ok(path.to_string_lossy().into_owned())
    });

    let max_seen = peak.load(Ordering::SeqCst);
    assert!((1..=2).contains(&max_seen), "peak concurrency was {max_seen}");
    assert_eq!(results.len(), 6);
    for (idx, (path, res)) in results.into_iter().enumerate() {
        assert_eq!(path, items[idx], "output order must preserve input order");
        assert_eq!(res.unwrap(), format!("input_{idx}.png"));
    }

    // Cancellation sub-test: cancel after 1 item with max_workers = 1 (deterministic).
    let cancel_after_one = AtomicBool::new(false);
    let started_count = AtomicUsize::new(0);
    let cancel_results = run_batch(items.clone(), 1, &cancel_after_one, |path| {
        started_count.fetch_add(1, Ordering::SeqCst);
        cancel_after_one.store(true, Ordering::SeqCst);
        Ok(path.to_path_buf())
    });

    assert_eq!(started_count.load(Ordering::SeqCst), 1);
    assert_eq!(cancel_results.len(), 6);
    assert!(cancel_results[0].1.is_ok());
    for (idx, (path, res)) in cancel_results.into_iter().enumerate().skip(1) {
        assert_eq!(path, items[idx]);
        assert!(
            matches!(res, Err(ConversionError::Cancelled)),
            "item {idx} should be Cancelled"
        );
    }

    // Bounded worker pool with max_workers = 2 also stops unstarted items on cancel.
    let cancel_bounded = AtomicBool::new(false);
    let started_bounded = AtomicUsize::new(0);
    let bounded_results = run_batch(items.clone(), 2, &cancel_bounded, |path| {
        started_bounded.fetch_add(1, Ordering::SeqCst);
        cancel_bounded.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(15));
        Ok(path.to_path_buf())
    });
    let ran = started_bounded.load(Ordering::SeqCst);
    assert!((1..=2).contains(&ran), "at most 2 workers could start before cancel: ran={ran}");
    let ok_count = bounded_results.iter().filter(|(_, r)| r.is_ok()).count();
    let cancelled_count = bounded_results
        .iter()
        .filter(|(_, r)| matches!(r, Err(ConversionError::Cancelled)))
        .count();
    assert_eq!(ok_count, ran);
    assert_eq!(ok_count + cancelled_count, 6);
    assert!(cancelled_count >= 4);
}

#[test]
fn max_parallelism_for_matches_engine_tiers() {
    let builtin = max_parallelism_for(EngineId::Builtin);
    assert!((1..=4).contains(&builtin), "Builtin parallelism was {builtin}");
    assert_eq!(max_parallelism_for(EngineId::MsOffice), 1);
    assert_eq!(max_parallelism_for(EngineId::Ffmpeg), 2);
    assert_eq!(max_parallelism_for(EngineId::LibreOffice), 2);
    assert_eq!(max_parallelism_for(EngineId::PdfRenderer), 2);
    assert_eq!(max_parallelism_for(EngineId::ImageMagick), 2);
}

#[test]
fn boundary_race_stress_never_drops_or_duplicates_paths() {
    for round in 0..20usize {
        let cfg = unique_test_pipe_cfg(15, 35);
        let count = 10usize;
        let barrier = Arc::new(Barrier::new(count));
        let expected_paths: Vec<PathBuf> = (0..count)
            .map(|i| PathBuf::from(format!(r"C:\Stress\round_{round}\item_{i}.png")))
            .collect();

        let handles: Vec<_> = expected_paths
            .iter()
            .enumerate()
            .map(|(idx, path)| {
                let cfg = cfg.clone();
                let path = path.clone();
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    // Stagger half the threads right around the 15-35ms debounce/max_wait boundary
                    // to hammer CancelIoEx / CloseHandle / ERROR_FILE_NOT_FOUND handoff races.
                    if idx >= 5 {
                        std::thread::sleep(Duration::from_millis(((idx - 4) * 7) as u64));
                    }
                    aggregate_invocation("jpg", path, &cfg).expect("aggregate_invocation")
                })
            })
            .collect();

        let mut seen = Vec::new();
        for h in handles {
            if let BatchRole::Coordinator(paths) = h.join().expect("stress thread panicked") {
                seen.extend(paths);
            }
        }

        let unique: BTreeSet<PathBuf> = seen.iter().cloned().collect();
        let expected: BTreeSet<PathBuf> = expected_paths.into_iter().collect();
        assert_eq!(
            unique, expected,
            "round {round}: dropped or corrupted path under boundary race"
        );
        assert_eq!(
            seen.len(),
            expected.len(),
            "round {round}: duplicate path emitted across coordinators: {seen:?}"
        );
    }
}

#[test]
fn separate_target_formats_aggregate_independently_and_deduplicate_paths() {
    let cfg = unique_test_pipe_cfg(100, 300);
    let barrier = Arc::new(Barrier::new(4));

    let dup_png = PathBuf::from(r"C:\Mix\shared.jpg");
    let unique_png = PathBuf::from(r"C:\Mix\other.jpg");
    let webp_a = PathBuf::from(r"C:\Mix\w1.jpg");
    let webp_b = PathBuf::from(r"C:\Mix\w2.jpg");

    let specs = [
        ("png", dup_png.clone()),
        (".PNG", dup_png.clone()),
        ("png", unique_png.clone()),
        ("webp", webp_a.clone()),
    ];

    let handles: Vec<_> = specs
        .into_iter()
        .map(|(ext, path)| {
            let cfg = cfg.clone();
            let b = Arc::clone(&barrier);
            std::thread::spawn(move || {
                b.wait();
                (ext, aggregate_invocation(ext, path, &cfg).unwrap())
            })
        })
        .collect();

    // Also join webp_b slightly after barrier so webp has 2 items.
    let cfg_w = cfg.clone();
    let hw = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(15));
        aggregate_invocation("webp", webp_b, &cfg_w).unwrap()
    });

    let mut png_paths = Vec::new();
    let mut webp_paths = Vec::new();
    for h in handles {
        let (ext, role) = h.join().unwrap();
        if let BatchRole::Coordinator(paths) = role {
            if ext.eq_ignore_ascii_case("webp") {
                webp_paths.extend(paths);
            } else {
                png_paths.extend(paths);
            }
        }
    }
    if let BatchRole::Coordinator(paths) = hw.join().unwrap() {
        webp_paths.extend(paths);
    }

    assert_eq!(png_paths.len(), 2, "duplicate png path should dedup: {png_paths:?}");
    let png_set: BTreeSet<PathBuf> = png_paths.into_iter().collect();
    assert_eq!(
        png_set,
        [dup_png, unique_png].into_iter().collect::<BTreeSet<_>>()
    );
    assert_eq!(webp_paths.len(), 2, "webp paths: {webp_paths:?}");
}

#[test]
fn coordinator_preserves_delegated_paths_when_later_client_aborts_mid_handshake() {
    let cfg = unique_test_pipe_cfg(150, 500);
    let path1 = PathBuf::from(r"C:\AbortTest\first.jpg");
    let path2 = PathBuf::from(r"C:\AbortTest\second.jpg");
    let path3 = PathBuf::from(r"C:\AbortTest\third.jpg");

    let cfg1 = cfg.clone();
    let p1 = path1.clone();
    let h1 = std::thread::spawn(move || aggregate_invocation("png", p1, &cfg1).unwrap());

    std::thread::sleep(Duration::from_millis(15));
    let r2 = aggregate_invocation("png", path2.clone(), &cfg).unwrap();
    assert_eq!(r2, BatchRole::DelegatedToCoordinator);

    // Simulate an aborted client opening the pipe and closing without sending any payload.
    let pipe_path = format!(r"\\.\pipe\{}-png", cfg.pipe_prefix);
    if let Ok(aborted_client) = std::fs::OpenOptions::new().write(true).open(&pipe_path) {
        drop(aborted_client);
    }

    std::thread::sleep(Duration::from_millis(15));
    let r3 = aggregate_invocation("png", path3.clone(), &cfg).unwrap();

    let mut all_paths = BTreeSet::new();
    if let BatchRole::Coordinator(paths) = h1.join().unwrap() {
        all_paths.extend(paths);
    }
    if let BatchRole::Coordinator(paths) = r3 {
        all_paths.extend(paths);
    }

    let expected: BTreeSet<PathBuf> = [path1, path2, path3].into_iter().collect();
    assert_eq!(
        all_paths, expected,
        "coordinator must never drop previously delegated paths on mid-batch client abort"
    );
}
