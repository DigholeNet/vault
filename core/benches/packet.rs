// SPDX-License-Identifier: MIT
//! In-process data frame round trip. No network, privileges or external targets.
use std::{hint::black_box, io::Write, time::Instant};
use vault_core::{
    AlgorithmType, Buffer, CryptoCore, EXTRA_LEN, Role, create_ecdh_keypair, protocol,
};

const PACKETS: usize = 20_000;

fn measure(algorithm: AlgorithmType, size: usize) {
    let (a, ap) = create_ecdh_keypair().unwrap();
    let (b, bp) = create_ecdh_keypair().unwrap();
    let tx = CryptoCore::new(a, &algorithm, bp.bytes(), Role::Initiator, b"benchmark").unwrap();
    let rx = CryptoCore::new(b, &algorithm, ap.bytes(), Role::Responder, b"benchmark").unwrap();
    let payload = vec![0x5a; size];
    let mut buf = Buffer::new(EXTRA_LEN + 1);
    let mut samples = [0u128; 9];
    for round in 0..=samples.len() {
        let start = Instant::now();
        for _ in 0..PACKETS {
            buf.clear();
            buf.write_all(black_box(&payload)).unwrap();
            protocol::build_data_interface(&mut buf, &tx).unwrap();
            let kind = buf.take_prefix();
            rx.decrypt(&mut buf, kind).unwrap();
            black_box(buf.as_ref());
        }
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(buf.as_ref(), payload);
        if round != 0 {
            samples[round - 1] = elapsed;
        }
    }
    samples.sort_unstable();
    let median = samples[samples.len() / 2] as f64 / PACKETS as f64;
    println!("{algorithm:?},{size},{median:.2}");
}

fn main() {
    println!("algorithm,bytes,median_ns");
    for algorithm in [
        AlgorithmType::Aes128Gcm,
        AlgorithmType::Aes256Gcm,
        AlgorithmType::Chacha20Poly1305,
    ] {
        for size in [64, 512, 1400] {
            measure(algorithm, size);
        }
    }
}
