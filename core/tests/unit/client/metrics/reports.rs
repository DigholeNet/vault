// SPDX-License-Identifier: MIT
use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn periodic_report() {
    let mut data_loop = DataLoop::start().await;
    let started = Instant::now();
    // Failures retain the short reporting window even though healthy
    // traffic now emits only a thirty-second summary.
    data_loop.send(true).await;
    // There is never a one-second idle gap: the old sleep recreated inside
    // select would not fire until after this entire stream had ended.
    for _ in 0..65 {
        data_loop.send(false).await;
        data_loop.wait_for_delivery().await;
        sleep(Duration::from_millis(100)).await;
    }
    assert!(started.elapsed() >= Duration::from_secs(6));
    let periodic = data_loop.events.snapshots();
    let report = periodic
        .iter()
        .find(|fields| fields.get("final_window").map(String::as_str) == Some("false"))
        .expect("metrics must be emitted while packets keep arriving, before cancellation");
    assert_eq!(number(report, "generation"), 17.0);
    assert!(number(report, "elapsed_s") >= 5.0);
    assert!(number(report, "decrypted_packets") > 0.0);
    assert!(number(report, "batches") > 0.0);
    assert_eq!(number(report, "decrypt_failures"), 1.0);
    assert!(number(report, "callback_avg_ms") >= 1.0);
    assert!(number(report, "callback_max_ms") >= number(report, "callback_avg_ms"));

    let reports = data_loop.stop().await;
    let packets: f64 = reports
        .iter()
        .map(|fields| number(fields, "decrypted_packets"))
        .sum();
    assert_eq!(
        packets, 65.0,
        "periodic and final windows must not lose or recount packets"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn final_report() {
    let mut data_loop = DataLoop::start().await;
    data_loop.send(true).await;
    data_loop.send(false).await;
    data_loop.wait_for_delivery().await;
    // The one-packet successful callback proves both datagrams have been
    // processed by the serial receive/decrypt path before cancellation.
    let reports = data_loop.stop().await;
    assert_eq!(
        reports.len(),
        1,
        "short sessions should have one final window"
    );
    let report = &reports[0];
    assert_eq!(report.get("final_window").map(String::as_str), Some("true"));
    assert_eq!(number(report, "decrypted_packets"), 1.0);
    assert_eq!(number(report, "payload_bytes"), 64.0);
    assert_eq!(number(report, "decrypt_failures"), 1.0);
    assert_eq!(number(report, "batches"), 1.0);
    assert_eq!(number(report, "batch_packets_max"), 1.0);
    assert!(number(report, "callback_avg_ms") >= 1.0);
}
