#![no_main]

use adze::concurrency_caps::env::ConcurrencyCaps;
use adze::concurrency_caps::init::init_concurrency_caps_with_caps;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }

    // Keep real worker creation bounded, including the zero-normalization case.
    let rayon_threads = usize::from(data[0] % 5);
    let mut tokio_worker_threads = 0usize;

    if let Some(byte) = data.get(1) {
        tokio_worker_threads = usize::from(*byte);
    }

    init_concurrency_caps_with_caps(ConcurrencyCaps {
        rayon_threads,
        tokio_worker_threads,
    });
});
