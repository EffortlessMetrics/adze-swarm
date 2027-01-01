//! The memory for the nodes of one document and of its edited versions.
//!
//! A first parse makes a new arena. A parse after an edit puts its nodes into
//! the arena of the old tree, because the new tree shares most nodes with it.
//! Each [`TSTree`](crate::abi::TSTree) keeps its arena alive.
//!
//! # Rules
//!
//! - Whoever makes a node, changes one, or reads or changes its count of
//!   references holds the lock of the arena, so a count needs no locked
//!   instruction. Reading the rest of the nodes below a tree needs no lock: a
//!   node that a tree can reach never changes, except in `ts_tree_edit`, whose
//!   caller owns the tree.
//! - The last owner of an arena drops it as a whole. Nobody has to walk the
//!   nodes then. See [`SharedArena::is_last`].
//! - At most 32 MB stay in the process for the next document, as with `free` of
//!   the C library. New memory from the system costs more than a tenth of a
//!   parse, for the system clears it page by page. [`free_spare_memory`] gives
//!   it back. After `ts_set_allocator` the nodes come from that allocator, and
//!   nothing stays.

use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};
use std::ptr::{NonNull, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};

/// The allocator that the caller may have set.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
mod custom {
    pub(super) use crate::alloc_c::{allocate, has_custom_allocator as is_set, release};
}

/// This target has no C library, and so no caller that sets an allocator. The
/// functions must not ask for one.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod custom {
    use std::ffi::c_void;

    pub(super) fn is_set() -> bool {
        false
    }

    pub(super) fn allocate(_size: usize) -> *mut c_void {
        std::ptr::null_mut()
    }

    pub(super) unsafe fn release(_block: *mut c_void) {}
}

/// Blocks of up to this many words have a free list for each size.
const SMALL_WORDS: usize = 64;
const FIRST_CHUNK_WORDS: usize = 256;
const MAX_CHUNK_WORDS: usize = 1 << 17;
/// How many chunks of the largest size [`SPARE`] keeps.
const MAX_SPARE_CHUNKS: usize = 32;
/// An arena with at most this many bytes never counts as outgrown.
const MIN_OUTGROWN: usize = 1 << 24;
/// An arena with less than this does not merge its free blocks.
const MIN_MERGE_WORDS: usize = 1 << 13;

/// Chunks with [`MAX_CHUNK_WORDS`] that no arena uses. The last one is the next
/// one to use, as it is most likely still in the cache of the processor.
static SPARE: Mutex<SpareChunks> = Mutex::new(SpareChunks(Vec::new()));

struct SpareChunks(Vec<NonNull<u64>>);

// SAFETY: nobody else has a pointer to these chunks.
unsafe impl Send for SpareChunks {}

/// Memory of an arena.
struct Chunk {
    start: NonNull<u64>,
    words: usize,
    is_custom: bool,
}

/// An arena that several trees can share.
#[derive(Clone, Default)]
pub struct SharedArena(Arc<Shared>);

#[derive(Default)]
struct Shared {
    arena: Mutex<Arena>,
    /// How many threads wait for the arena.
    waiting: AtomicUsize,
}

impl SharedArena {
    /// Lock the arena to make, change, retain or release nodes.
    pub fn lock(&self) -> MutexGuard<'_, Arena> {
        match self.0.arena.try_lock() {
            Ok(guard) => return guard,
            Err(TryLockError::Poisoned(error)) => return error.into_inner(),
            Err(TryLockError::WouldBlock) => {}
        }
        self.0.waiting.fetch_add(1, Relaxed);
        let guard = (self.0.arena.lock()).unwrap_or_else(PoisonError::into_inner);
        self.0.waiting.fetch_sub(1, Relaxed);
        guard
    }

    /// Whether another thread waits for the arena.
    #[inline]
    #[must_use]
    pub(crate) fn is_wanted(&self) -> bool {
        self.0.waiting.load(Relaxed) > 0
    }

    /// Whether nobody else holds this arena. Its nodes need no release then.
    #[must_use]
    pub fn is_last(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }
}

/// Memory in words of eight bytes. A released block is used again for the next
/// one of its size, or put together with its neighbors when memory runs out.
pub struct Arena {
    next: *mut u64,
    end: *mut u64,
    /// For each size in words, the first free block. It holds a pointer to the
    /// next one.
    free: [*mut u64; SMALL_WORDS + 1],
    /// Larger free blocks, with their sizes.
    free_large: Vec<(usize, NonNull<u64>)>,
    /// The size in words from which on it is worth while to merge free blocks.
    next_merge: usize,
    /// Whether a parse after an edit uses this arena.
    is_edited: bool,
    /// How many bytes there were for each visible node before the first edit.
    first_share: usize,
    chunks: Vec<Chunk>,
    /// Whether the external scanner knew more than it had saved when the parser
    /// read a document of this arena. Then a part of the text that did not
    /// change can get other tokens, so an edit needs a parse from the start.
    pub(crate) has_forgetful_scanner: bool,
    /// Scratch space for `Subtree::release`, kept to save the allocation.
    pub(crate) pending: Vec<crate::subtree::Subtree>,
}

// SAFETY: the pointers lead to memory that only this arena owns.
unsafe impl Send for Arena {}

impl Default for Arena {
    fn default() -> Self {
        Self {
            next: null_mut(),
            end: null_mut(),
            free: [null_mut(); SMALL_WORDS + 1],
            free_large: Vec::new(),
            next_merge: MIN_MERGE_WORDS,
            is_edited: false,
            first_share: 0,
            chunks: Vec::new(),
            has_forgetful_scanner: false,
            pending: Vec::new(),
        }
    }
}

impl Arena {
    /// Memory for `words` words, with any content.
    #[inline]
    pub fn alloc(&mut self, words: usize) -> *mut u64 {
        debug_assert!(words > 0);
        if let Some(list) = self.free.get_mut(words)
            && !list.is_null()
        {
            let block = *list;
            // SAFETY: a block in this list holds a pointer to the next one.
            *list = unsafe { block.cast::<*mut u64>().read() };
            return block;
        }
        let left = (self.end as usize - self.next as usize) / size_of::<u64>();
        if words <= left {
            let block = self.next;
            // SAFETY: the chunk has `left` words from `next` on.
            self.next = unsafe { block.add(words) };
            return block;
        }
        self.alloc_slow(words)
    }

    #[cold]
    fn alloc_slow(&mut self, words: usize) -> *mut u64 {
        if let Some(block) = self.take_large(words) {
            return block;
        }
        if self.chunks.iter().map(|chunk| chunk.words).sum::<usize>() >= self.next_merge {
            self.merge_free();
            if let Some(block) = self.take_large(words) {
                return block;
            }
        }
        let last = self.chunks.last().map_or(0, |chunk| chunk.words);
        let size = (last * 2).clamp(FIRST_CHUNK_WORDS, MAX_CHUNK_WORDS);
        if words > size / 4 {
            // One of its own, so that the current chunk stays in use.
            let chunk = new_chunk(words);
            let place = self.chunks.len().saturating_sub(1);
            let start = chunk.start.as_ptr();
            self.chunks.insert(place, chunk);
            return start;
        }
        self.free_rest();
        let chunk = new_chunk(size);
        let start = chunk.start.as_ptr();
        self.chunks.push(chunk);
        // SAFETY: the new chunk has `size` words, and `words` is less.
        unsafe {
            self.end = start.add(size);
            self.next = start.add(words);
        }
        start
    }

    /// Memory from a large free block. A small node takes the first part of one,
    /// and the next nodes the rest.
    fn take_large(&mut self, words: usize) -> Option<*mut u64> {
        if words <= SMALL_WORDS {
            let (size, start) = self.free_large.pop()?;
            self.free_rest();
            // SAFETY: the block has `size` words, which is more than `words`.
            unsafe {
                self.next = start.as_ptr().add(words);
                self.end = start.as_ptr().add(size);
            }
            return Some(start.as_ptr());
        }
        let sizes = self.free_large.iter().map(|(size, _)| *size).enumerate();
        let (index, size) = (sizes.filter(|(_, size)| *size >= words)).min_by_key(|(_, s)| *s)?;
        let (_, start) = self.free_large.swap_remove(index);
        if size > words {
            // SAFETY: the rest of the block is not in use.
            unsafe { self.put_back(start.as_ptr().add(words), size - words) };
        }
        Some(start.as_ptr())
    }

    /// Give back what is left of the current chunk.
    fn free_rest(&mut self) {
        let left = (self.end as usize - self.next as usize) / size_of::<u64>();
        if left > 0 {
            let rest = self.next;
            self.next = self.end;
            // SAFETY: the chunk has `left` words from there on, and no one else
            // uses them.
            unsafe { self.put_back(rest, left) };
        }
    }

    /// Expect nodes that replace those of an old tree. That leaves more gaps
    /// than a parse from the start. `nodes` is how many visible nodes the old
    /// tree has.
    pub(crate) fn expect_edits(&mut self, nodes: u32) {
        if !self.is_edited {
            self.is_edited = true;
            self.next_merge = MIN_MERGE_WORDS;
            self.first_share = self.share(nodes);
        }
    }

    /// Whether the arena is far too large for a tree with so many visible
    /// nodes. Then most of its memory was for a text that is gone, and only a
    /// new arena lets the process have that back.
    pub(crate) fn is_outgrown(&self, nodes: u32) -> bool {
        self.is_edited && self.size() > MIN_OUTGROWN && self.share(nodes) / 16 > self.first_share
    }

    /// Bytes for each of so many nodes.
    fn share(&self, nodes: u32) -> usize {
        self.size() / (nodes as usize + 1)
    }

    /// Put free blocks together that are next to each other.
    ///
    /// The nodes of an edited document have other sizes than the ones that they
    /// replace. Without this an arena would grow with each edit.
    #[cold]
    fn merge_free(&mut self) {
        self.free_rest();
        // For each chunk with free blocks, a bit for each word at which one
        // begins. The block holds its size then.
        let mut places: Vec<(usize, NonNull<u64>, Vec<u64>)> = (self.chunks.iter())
            .map(|chunk| (chunk.words, chunk.start, Vec::new()))
            .collect();
        places.sort_unstable_by_key(|(_, start, _)| *start);
        let mut add = |block: *mut u64, words: usize| {
            let index = places.partition_point(|(_, start, _)| start.as_ptr() <= block);
            let place = index.checked_sub(1).and_then(|i| places.get_mut(i));
            if let Some((size, start, bits)) = place {
                if bits.is_empty() {
                    bits.resize(size.div_ceil(64), 0);
                }
                let offset = (block as usize - start.as_ptr() as usize) / size_of::<u64>();
                if let Some(bits) = bits.get_mut(offset / 64) {
                    *bits |= 1 << (offset % 64);
                }
            }
            // SAFETY: a free block has at least one word, and nobody uses it.
            unsafe { block.write(words as u64) };
        };
        for (words, list) in self.free.iter_mut().enumerate() {
            let mut block = std::mem::replace(list, null_mut());
            while !block.is_null() {
                // SAFETY: a block in this list holds a pointer to the next one.
                let next = unsafe { block.cast::<*mut u64>().read() };
                add(block, words);
                block = next;
            }
        }
        for (words, block) in self.free_large.drain(..) {
            add(block.as_ptr(), words);
        }
        for (_, start, bits) in places {
            let mut give = |from: usize, to: usize| {
                if from < to {
                    // SAFETY: this part of the chunk consists of free blocks.
                    unsafe { self.put_back(start.as_ptr().add(from), to - from) };
                }
            };
            let (mut from, mut to) = (0, 0);
            for (index, mut bits) in bits.into_iter().enumerate() {
                while bits != 0 {
                    let offset = index * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    // SAFETY: a free block begins here, and holds its size.
                    let words = unsafe { start.as_ptr().add(offset).read() } as usize;
                    if offset != to {
                        give(from, to);
                        from = offset;
                    }
                    to = offset + words;
                }
            }
            give(from, to);
        }
        // Wait for more if that was not worth the time.
        let size: usize = self.chunks.iter().map(|chunk| chunk.words).sum();
        let found: usize = self.free_large.iter().map(|(words, _)| words).sum();
        let wait = if self.is_edited { size / 4 } else { size };
        self.next_merge = size + if found < size / 8 { wait } else { 0 };
    }

    /// Give a block back.
    ///
    /// # Safety
    ///
    /// The block has this size, comes from this arena, and is not in use.
    #[inline]
    pub unsafe fn free(&mut self, block: *mut u64, words: usize) {
        if cfg!(debug_assertions) {
            // Keep it out of use, with a value that is easy to notice.
            // SAFETY: nobody uses the block.
            unsafe { block.write_bytes(0xee, words) };
            return;
        }
        // SAFETY: as above.
        unsafe { self.put_back(block, words) };
    }

    /// The same, always for another use.
    ///
    /// # Safety
    ///
    /// As [`Self::free`].
    #[inline]
    unsafe fn put_back(&mut self, block: *mut u64, words: usize) {
        if let Some(list) = self.free.get_mut(words) {
            // SAFETY: the block has at least one word, and nobody uses it.
            unsafe { block.cast::<*mut u64>().write(*list) };
            *list = block;
        } else if let Some(block) = NonNull::new(block) {
            self.free_large.push((words, block));
        }
    }

    /// Bytes that the arena has from the system.
    pub(crate) fn size(&self) -> usize {
        let words: usize = self.chunks.iter().map(|chunk| chunk.words).sum();
        words * size_of::<u64>()
    }
}

fn layout(words: usize) -> Layout {
    // A node or a chunk is far smaller than the address space.
    Layout::array::<u64>(words).unwrap_or(Layout::new::<u64>())
}

fn spare_chunks() -> MutexGuard<'static, SpareChunks> {
    SPARE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Give back the memory that is kept for the next document: at most 32 MB. The
/// memory of trees in use is not affected.
pub fn free_spare_memory() {
    let chunks = std::mem::take(&mut spare_chunks().0);
    for chunk in chunks {
        // SAFETY: `new_chunk` made it with the same layout.
        unsafe { dealloc(chunk.as_ptr().cast(), layout(MAX_CHUNK_WORDS)) };
    }
}

/// Not in Tree-sitter: see [`free_spare_memory`].
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub extern "C" fn ts_free_spare_memory() {
    free_spare_memory();
}

/// Memory with this many words, and whether it is from the allocator that the
/// caller has set.
fn new_chunk(words: usize) -> Chunk {
    let layout = layout(words);
    let is_custom = custom::is_set();
    let start: *mut u8 = if is_custom {
        custom::allocate(layout.size()).cast()
    } else {
        if words == MAX_CHUNK_WORDS
            && let Some(start) = spare_chunks().0.pop()
        {
            return Chunk {
                start,
                words,
                is_custom,
            };
        }
        // SAFETY: `words` is not zero.
        unsafe { alloc(layout) }
    };
    Chunk {
        start: NonNull::new(start.cast()).unwrap_or_else(|| handle_alloc_error(layout)),
        words,
        is_custom,
    }
}

impl Drop for Chunk {
    fn drop(&mut self) {
        if self.is_custom {
            // SAFETY: it comes from `allocate`, and nobody uses it any more.
            unsafe { custom::release(self.start.as_ptr().cast()) };
            return;
        }
        if self.words == MAX_CHUNK_WORDS && !custom::is_set() {
            let mut spare = spare_chunks();
            if spare.0.len() < MAX_SPARE_CHUNKS {
                spare.0.push(self.start);
                return;
            }
        }
        // SAFETY: `new_chunk` made it with the same layout.
        unsafe { dealloc(self.start.as_ptr().cast(), layout(self.words)) };
    }
}

impl Drop for Arena {
    fn drop(&mut self) {
        // The first ones are the next ones to use.
        while let Some(chunk) = self.chunks.pop() {
            drop(chunk);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Arena, MAX_CHUNK_WORDS, MAX_SPARE_CHUNKS, MIN_OUTGROWN, SMALL_WORDS, free_spare_memory,
        spare_chunks,
    };

    #[test]
    fn an_arena_merges_free_blocks() {
        let mut arena = Arena::default();
        let mut used = Vec::new();
        let (mut seed, mut peak) = (1_u64, 0);
        for round in 0..40_u64 {
            // Each round has other sizes, and fills as much memory.
            let mut words_left = 40_000;
            while words_left > 0 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let words = 1 + (seed >> 40) as usize % (20 + round as usize * 3);
                let block = arena.alloc(words);
                // SAFETY: the block has that many words.
                unsafe { block.write_bytes(round as u8, words) };
                used.push((block, words, round as u8));
                words_left -= words.min(words_left);
            }
            used.retain(|&(block, words, value)| {
                // SAFETY: the block is in use, and goes back once.
                unsafe {
                    let bytes = std::slice::from_raw_parts(block.cast::<u8>(), words * 8);
                    assert!(bytes.iter().all(|byte| *byte == value));
                    if u64::from(value) < round {
                        arena.put_back(block, words);
                    }
                }
                u64::from(value) == round
            });
            if round == 2 {
                peak = arena.size();
            }
        }
        assert!(arena.size() <= peak * 3 / 2, "{} {peak}", arena.size());
    }

    #[test]
    fn an_arena_for_a_text_that_is_gone_is_outgrown() {
        let mut arena = Arena::default();
        while arena.size() <= MIN_OUTGROWN {
            arena.alloc(SMALL_WORDS);
        }
        assert!(!arena.is_outgrown(0));
        arena.expect_edits(100_000);
        assert!(!arena.is_outgrown(100_000));
        assert!(!arena.is_outgrown(10_000));
        assert!(arena.is_outgrown(1_000));
        // A small one never is.
        let mut arena = Arena::default();
        arena.alloc(1);
        arena.expect_edits(100_000);
        assert!(!arena.is_outgrown(0));
    }

    #[test]
    fn the_memory_kept_for_the_next_document_has_a_limit() {
        for _ in 0..2 {
            let mut arena = Arena::default();
            while arena.size() < (MAX_SPARE_CHUNKS + 3) * MAX_CHUNK_WORDS * size_of::<u64>() {
                let block = arena.alloc(SMALL_WORDS);
                // SAFETY: the block has that many words.
                unsafe { block.write_bytes(1, SMALL_WORDS) };
            }
            drop(arena);
            assert!(spare_chunks().0.len() <= MAX_SPARE_CHUNKS);
        }
        // Other tests can add one at any time.
        free_spare_memory();
        assert!(spare_chunks().0.len() < MAX_SPARE_CHUNKS);
    }
}
