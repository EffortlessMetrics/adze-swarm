#![no_main]

use adze::stack_pool::StackPool;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }

    let limit = (data[0] as usize % 64) + 1;
    let pool = StackPool::<u8>::new(limit);
    let mut stacks: Vec<Vec<u8>> = Vec::new();

    for &raw in data[1..].iter().take(1024) {
        match raw % 5 {
            0 => {
                let stack = pool.acquire();
                assert!(stack.is_empty());
                stacks.push(stack);
            }
            1 => {
                let capacity = usize::from(raw) % 256 + 1;
                let stack = pool.acquire_with_capacity(capacity);
                assert!(stack.is_empty());
                assert!(stack.capacity() >= capacity);
                stacks.push(stack);
            }
            2 => {
                if let Some(mut stack) = stacks.pop() {
                    for i in 0..(usize::from(raw) % 8) {
                        stack.push(i as u8);
                    }
                    pool.release(stack);
                }
            }
            3 => {
                if !stacks.is_empty() {
                    let index = (raw as usize) % stacks.len();
                    let mut copied = pool.clone_stack(&stacks[index]);
                    assert_eq!(copied, stacks[index]);
                    copied.push(raw);
                    stacks.push(copied);
                }
            }
            _ => {
                let stats = pool.stats();
                assert_eq!(stats.total_allocations, stats.pool_misses);
                assert_eq!(stats.reuse_count, stats.pool_hits);
                assert!(stats.max_pool_depth <= limit);
            }
        }
    }

    for stack in stacks {
        pool.release(stack);
    }
});
