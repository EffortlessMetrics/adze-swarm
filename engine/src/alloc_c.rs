//! Memory that the caller frees, from the allocator that the caller may set.

pub use crate::arena::{free_spare_memory, ts_free_spare_memory};
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicPtr, Ordering};

unsafe extern "C" {
    fn malloc(size: usize) -> *mut c_void;
    fn calloc(count: usize, size: usize) -> *mut c_void;
    fn realloc(block: *mut c_void, size: usize) -> *mut c_void;
    fn free(block: *mut c_void);
}

/// `malloc`.
pub type MallocFn = unsafe extern "C" fn(usize) -> *mut c_void;
/// `calloc`.
pub type CallocFn = unsafe extern "C" fn(usize, usize) -> *mut c_void;
/// `realloc`.
pub type ReallocFn = unsafe extern "C" fn(*mut c_void, usize) -> *mut c_void;
/// `free`.
pub type FreeFn = unsafe extern "C" fn(*mut c_void);

// Scanners that are linked with this library use these names, as with C.
/// The function in use for `malloc`.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
#[allow(non_upper_case_globals, reason = "the C name")]
pub(crate) static ts_current_malloc: AtomicPtr<c_void> =
    AtomicPtr::new(malloc as MallocFn as *mut c_void);
/// The function in use for `calloc`.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
#[allow(non_upper_case_globals, reason = "the C name")]
pub(crate) static ts_current_calloc: AtomicPtr<c_void> =
    AtomicPtr::new(calloc as CallocFn as *mut c_void);
/// The function in use for `realloc`.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
#[allow(non_upper_case_globals, reason = "the C name")]
pub(crate) static ts_current_realloc: AtomicPtr<c_void> =
    AtomicPtr::new(realloc as ReallocFn as *mut c_void);
/// The function in use for `free`.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
#[allow(non_upper_case_globals, reason = "the C name")]
pub(crate) static ts_current_free: AtomicPtr<c_void> =
    AtomicPtr::new(free as FreeFn as *mut c_void);

/// Set the allocator. `None` sets the one of the C library.
///
/// # Safety
///
/// The functions work together like those of the C library. Memory from the
/// allocator before must not be given to the new one.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_set_allocator(
    new_malloc: Option<MallocFn>,
    new_calloc: Option<CallocFn>,
    new_realloc: Option<ReallocFn>,
    new_free: Option<FreeFn>,
) {
    crate::arena::free_spare_memory();
    let set = |place: &AtomicPtr<c_void>, function| place.store(function, Ordering::Release);
    set(
        &ts_current_malloc,
        new_malloc.unwrap_or(malloc) as *mut c_void,
    );
    set(
        &ts_current_calloc,
        new_calloc.unwrap_or(calloc) as *mut c_void,
    );
    set(
        &ts_current_realloc,
        new_realloc.unwrap_or(realloc) as *mut c_void,
    );
    set(&ts_current_free, new_free.unwrap_or(free) as *mut c_void);
}

/// Whether the caller has set an allocator.
pub(crate) fn has_custom_allocator() -> bool {
    ts_current_malloc.load(Ordering::Acquire) != malloc as MallocFn as *mut c_void
}

/// Memory for a caller that frees it.
#[must_use]
pub(crate) fn allocate(size: usize) -> *mut c_void {
    let function = ts_current_malloc.load(Ordering::Acquire);
    // SAFETY: the static always holds a function of this type.
    unsafe { std::mem::transmute::<*mut c_void, MallocFn>(function)(size) }
}

/// Free memory from [`allocate`].
///
/// # Safety
///
/// The block comes from the current allocator, and nobody uses it any more.
pub(crate) unsafe fn release(block: *mut c_void) {
    let function = ts_current_free.load(Ordering::Acquire);
    // SAFETY: the static always holds a function of this type.
    unsafe { std::mem::transmute::<*mut c_void, FreeFn>(function)(block) }
}

/// A copy of the text for a caller that frees it, with a zero at the end.
#[must_use]
pub(crate) fn c_string(text: &[u8]) -> *mut c_char {
    let copy = allocate(text.len() + 1).cast::<u8>();
    if !copy.is_null() {
        // SAFETY: the block has room for the text and the zero.
        unsafe {
            std::ptr::copy_nonoverlapping(text.as_ptr(), copy, text.len());
            copy.add(text.len()).write(0);
        }
    }
    copy.cast()
}

/// A copy of the items for a caller that frees it.
#[must_use]
pub(crate) fn c_array<T: Copy>(items: &[T]) -> *mut T {
    // C libraries may return null for nothing, but callers may not expect it.
    let copy = allocate(size_of_val(items).max(1)).cast::<T>();
    if !copy.is_null() {
        // SAFETY: the block has room for the items.
        unsafe { std::ptr::copy_nonoverlapping(items.as_ptr(), copy, items.len()) };
    }
    copy
}
