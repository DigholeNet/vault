// SPDX-License-Identifier: MIT
use super::*;

async fn rejection_timeout(keep_receiving: bool) {
    let (errors_tx, mut errors) = mpsc::unbounded_channel();
    let mut data_loop = DataLoop::start_with_errors(Some(errors_tx)).await;
    let started = Instant::now();
    data_loop.send_raw(&[protocol::REJECTED]).await;
    let mut traffic = interval(Duration::from_millis(10));
    let error = tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            tokio::select! {
                error = errors.recv() => break error,
                _ = traffic.tick(), if keep_receiving => {
                    // Repeated unauthenticated packets must neither refresh
                    // liveness nor restart the three-second rejection window.
                    data_loop.send_raw(&[protocol::REJECTED]).await;
                }
            }
        }
    })
    .await
    .expect("rejected sessions must exit even while UDP packets keep arriving");
    assert_eq!(error.as_deref(), Some("session rejected by server"));
    assert!(started.elapsed() >= Duration::from_secs(3));
    tokio::time::timeout(Duration::from_secs(1), &mut data_loop.task)
        .await
        .expect("data loop should finish after reporting rejection")
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejected_idle() {
    rejection_timeout(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejected_busy() {
    rejection_timeout(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejection_cleared() {
    let (errors_tx, mut errors) = mpsc::unbounded_channel();
    let mut data_loop = DataLoop::start_with_errors(Some(errors_tx)).await;
    data_loop.send_raw(&[protocol::REJECTED]).await;
    data_loop.send(false).await;
    data_loop.wait_for_delivery().await;
    // Wait beyond the rejection deadline. Authenticated traffic proves the
    // existing session is alive even if the server previously sent REJECTED.
    assert!(
        tokio::time::timeout(Duration::from_secs(4), errors.recv())
            .await
            .is_err()
    );
    data_loop.stop().await;
}
