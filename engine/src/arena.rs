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
//! - Some memory stays in the process for the next document, at most
//!   [`MAX_SPARE_CHUNKS`] chunks of 1 MB. New memory from the system costs more
//!   than a tenth of a parse, for the system clears it page by page.

use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};
use std::ptr::{NonNull, null_mut};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Blocks of up to this many words have a free list for each size.
const SMALL_WORDS: usize = 64;
const FIRST_CHUNK_WORDS: usize = 256;
const MAX_CHUNK_WORDS: usize = 1 << 17;
/// How many chunks of the largest size [`SPARE`] keeps.
pub const MAX_SPARE_CHUNKS: usize = 32;

/// Chunks with [`MAX_CHUNK_WORDS`] that no arena uses. The last one is the next
/// one to use, as it is most likely still in the cache of the processor.
static SPARE: Mutex<SpareChunks> = Mutex::new(SpareChunks(Vec::new()));

struct SpareChunks(Vec<NonNull<u64>>);

// SAFETY: nobody else has a pointer to these chunks.
unsafe impl Send for SpareChunks {}

/// An arena that several trees can share.
#[derive(Clone, Default)]
pub struct SharedArena(Arc<Mutex<Arena>>);

impl SharedArena {
    /// Lock the arena to make, change, retain or release nodes.
    pub fn lock(&self) -> MutexGuard<'_, Arena> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether nobody else holds this arena. Its nodes need no release then.
    #[must_use]
    pub fn is_last(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }

    /// Whether both are the same arena.
    #[must_use]
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Memory in words of eight bytes. A released block is used again for the next
/// one of its size.
pub struct Arena {
    next: *mut u64,
    end: *mut u64,
    /// For each size in words, the first free block. It holds a pointer to the
    /// next one.
    free: [*mut u64; SMALL_WORDS + 1],
    /// Larger free blocks, with their sizes.
    free_large: Vec<(usize, NonNull<u64>)>,
    chunks: Vec<(NonNull<u64>, usize)>,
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
            chunks: Vec::new(),
            pending: Vec::new(),
        }
    }
}

impl Arena {
    /// Memory for `words` words, with any content.
    #[inline]
    pub fn alloc(&mut self, words: usize) -> *mut u64 {
        debug_assert!(words > 0);
        if words <= SMALL_WORDS {
            let block = self.free[words];
            if !block.is_null() {
                // SAFETY: a block in this list holds a pointer to the next one.
                self.free[words] = unsafe { block.cast::<*mut u64>().read() };
                return block;
            }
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
        if words > SMALL_WORDS {
            let fits = self.free_large.iter().position(|(size, _)| *size == words);
            if let Some(index) = fits {
                return self.free_large.swap_remove(index).1.as_ptr();
            }
        }
        // Keep the rest of the chunk for a small node.
        let left = (self.end as usize - self.next as usize) / size_of::<u64>();
        if (1..=SMALL_WORDS).contains(&left) {
            let rest = self.next;
            // SAFETY: the chunk has `left` words from `next` on, and no one
            // else uses them.
            unsafe { self.free(rest, left) };
            self.next = self.end;
        }
        let last = self.chunks.last().map_or(0, |(_, size)| *size);
        let size = (last * 2).clamp(FIRST_CHUNK_WORDS, MAX_CHUNK_WORDS);
        if words > size / 4 {
            // One of its own, so that the current chunk stays in use.
            let chunk = new_chunk(words);
            let place = self.chunks.len().saturating_sub(1);
            self.chunks.insert(place, (chunk, words));
            return chunk.as_ptr();
        }
        let chunk = new_chunk(size);
        self.chunks.push((chunk, size));
        // SAFETY: the new chunk has `size` words, and `words` is less.
        unsafe {
            self.end = chunk.as_ptr().add(size);
            self.next = chunk.as_ptr().add(words);
        }
        chunk.as_ptr()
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
        if words <= SMALL_WORDS {
            // SAFETY: the block has at least one word, and nobody uses it.
            unsafe { block.cast::<*mut u64>().write(self.free[words]) };
            self.free[words] = block;
        } else if let Some(block) = NonNull::new(block) {
            self.free_large.push((words, block));
        }
    }

    /// Bytes that the arena has from the system.
    #[must_use]
    pub fn size(&self) -> usize {
        let words: usize = self.chunks.iter().map(|(_, size)| size).sum();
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

fn new_chunk(words: usize) -> NonNull<u64> {
    if words == MAX_CHUNK_WORDS
        && let Some(chunk) = spare_chunks().0.pop()
    {
        return chunk;
    }
    // SAFETY: `words` is not zero.
    let chunk = unsafe { alloc(layout(words)) };
    NonNull::new(chunk.cast()).unwrap_or_else(|| handle_alloc_error(layout(words)))
}

impl Drop for Arena {
    fn drop(&mut self) {
        for (chunk, words) in self.chunks.iter().rev() {
            if *words == MAX_CHUNK_WORDS {
                let mut spare = spare_chunks();
                if spare.0.len() < MAX_SPARE_CHUNKS {
                    spare.0.push(*chunk);
                    continue;
                }
            }
            // SAFETY: `new_chunk` made it with the same layout.
            unsafe { dealloc(chunk.as_ptr().cast(), layout(*words)) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Arena, MAX_CHUNK_WORDS, MAX_SPARE_CHUNKS, SMALL_WORDS, spare_chunks};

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
    }
}
