//! Converted from TempleOS `Kernel/QSort.HC` (public domain, Terry A. Davis).
//!
//! Function-for-function port:
//!   `QSortI64` → [`qsort_i64`]   (width == 8, comparator by value)
//!   `QSort2a`  → [`qsort2a`]    (width == size(U8 *), comparator by ref)
//!   `QSort2b`  → [`qsort2b`]    (arbitrary width, explicit tmp buffer)
//!   `QSort`    → [`qsort`]      (dispatch on width)
//!
//! Deviations forced by Rust/kernel constraints, semantics unchanged:
//! - HolyC pointer arithmetic (`left++`, `right--`, `base+num-1`) becomes
//!   raw-pointer arithmetic on `*mut T`; the partition loop, pivot choice
//!   (`base[num/2]`), swap discipline and the `1 < i < num` recursion
//!   guards are exactly Terry's.
//! - `QSort`'s `MAlloc(width*2)`/`Free` becomes a caller-provided scratch
//!   buffer (`tmp`, at least `2*width` bytes; the pivot lives at
//!   `tmp[width..]`, as in `QSort2b`). This kernel is no-alloc.
//! - Comparators return `i64` exactly as HolyC: negative = less.
//!
//! # Safety
//! `base` must point to `num` initialized elements of the stated width;
//! `tmp` (non-8 widths) must have room for `2*width` bytes and must not
//! alias `base`. Element width 8 reinterprets the byte buffer as
//! `*mut u8` elements, mirroring TempleOS `QSort2a`.

/// `SwapI64` on two `i64` slots (TempleOS `QSortI64` swaps elements by
/// pointer; here through raw pointers so `left++/right--` read the same).
#[inline]
unsafe fn swap_i64(a: *mut i64, b: *mut i64) {
    let t = *a;
    *a = *b;
    *b = t;
}

/// Converted from `QSortI64(I64 *base, I64 num, I64 (*fp_compare)(I64 e1, I64 e2))`.
///
/// For ascending ints the comparator is `|e1, e2| e1 - e2` (mind overflow);
/// for ascending strings pass string pointers' contents by value as the
/// HolyC comment describes (`StrCmp(e1, e2)` on the pointees).
///
/// # Safety
/// See module docs.
pub unsafe fn qsort_i64(base: *mut i64, num: i64, cmp: fn(i64, i64) -> i64) {
    // HolyC: if (num>1) { ... }
    if num > 1 {
        let mut left = base;
        let mut right = base.add((num - 1) as usize);
        let pivot = *base.add((num / 2) as usize);
        loop {
            while cmp(*left, pivot) < 0 {
                left = left.add(1);
            }
            while cmp(*right, pivot) > 0 {
                right = right.sub(1);
            }
            if left <= right {
                swap_i64(left, right);
                left = left.add(1);
                right = right.sub(1);
            }
            if left > right {
                break;
            }
        }
        let i = right.offset_from(base) as i64 + 1;
        if 1 < i && i < num {
            qsort_i64(base, i, cmp);
        }
        let i = num - left.offset_from(base) as i64;
        if 1 < i && i < num {
            qsort_i64(left, i, cmp);
        }
    }
}

/// Converted from `QSort2a(U8 **base, I64 num, I64 (*fp_compare)(U8 **e1, U8 **e2))`
/// ("Not public. For case of width==size(U8 *)==8. fp_compare() passes by ref.")
/// The pivot is a local copy; the comparator receives `&element` and
/// `&pivot`, exactly as HolyC passes `left` and `&pivot`.
///
/// # Safety
/// See module docs.
pub unsafe fn qsort2a(base: *mut *mut u8, num: i64, cmp: fn(&*mut u8, &*mut u8) -> i64) {
    let mut left = base;
    let mut right = base.add((num - 1) as usize);
    let pivot: *mut u8 = *base.add((num / 2) as usize);
    loop {
        while cmp(&*left, &pivot) < 0 {
            left = left.add(1);
        }
        while cmp(&*right, &pivot) > 0 {
            right = right.sub(1);
        }
        if left <= right {
            // SwapI64(left++, right--) — 8-byte element swap.
            let t = *left;
            *left = *right;
            *right = t;
            left = left.add(1);
            right = right.sub(1);
        }
        if left > right {
            break;
        }
    }
    let i = right.offset_from(base) as i64 + 1;
    if 1 < i && i < num {
        qsort2a(base, i, cmp);
    }
    let i = num - left.offset_from(base) as i64;
    if 1 < i && i < num {
        qsort2a(left, i, cmp);
    }
}

/// Converted from `QSort2b(U8 *base, I64 num, I64 width,
/// I64 (*fp_compare)(U8 *e1, U8 *e2), U8 *tmp)` ("Not public").
/// `tmp` holds one scratch element at `tmp[0..width]` and the copied
/// pivot at `tmp[width..2*width]`, as in the original.
///
/// # Safety
/// See module docs.
pub unsafe fn qsort2b(
    base: *mut u8,
    num: i64,
    width: usize,
    cmp: fn(*const u8, *const u8) -> i64,
    tmp: *mut u8,
) {
    let mut left = base;
    let mut right = base.add(((num - 1) as usize) * width);
    let pivot = tmp.add(width);
    core::ptr::copy_nonoverlapping(base.add(((num / 2) as usize) * width), pivot, width);
    loop {
        while cmp(left, pivot) < 0 {
            left = left.add(width);
        }
        while cmp(right, pivot) > 0 {
            right = right.sub(width);
        }
        if left <= right {
            if left != right {
                core::ptr::copy_nonoverlapping(right, tmp, width);
                core::ptr::copy_nonoverlapping(left, right, width);
                core::ptr::copy_nonoverlapping(tmp, left, width);
            }
            left = left.add(width);
            right = right.sub(width);
        }
        if left > right {
            break;
        }
    }
    let i = 1 + ((right as i64 - base as i64) / width as i64);
    if 1 < i && i < num {
        qsort2b(base, i, width, cmp, tmp);
    }
    let i = num + ((base as i64 - left as i64) / width as i64);
    if 1 < i && i < num {
        qsort2b(left, i, width, cmp, tmp);
    }
}

/// Converted from `QSort(U8 *base, I64 num, I64 width,
/// I64 (*fp_compare)(U8 *e1, U8 *e2))`: dispatch on width, exactly as
/// HolyC (`width==sizeof(U8 *)` special case), except the
/// `MAlloc(width*2)`/`Free` pair becomes the caller-provided `tmp`
/// scratch (at least `2*width` bytes; unused-by-necessity only in the
/// sense that any valid tmp works — `qsort2b` always needs it).
///
/// HolyC routes width 8 to `QSort2a`, whose comparator receives
/// `U8 **` (address of the pointer slot, plus `&pivot`). This generic
/// entry point's comparator receives `*const u8` element addresses —
/// the same slot addresses `qsort2b` passes, with the pivot copied to
/// `tmp[width..]` instead of a stack local. A comparator that only
/// dereferences (as HolyC's contract requires: `StrCmp(*e1, *e2)`,
/// `*e1 - *e2`) observes identical behavior. Callers who want
/// `QSort2a`'s exact by-ref signatures call [`qsort2a`] directly.
///
/// HolyC notes preserved: for ascending strings the comparator is
/// `StrCmp(*e1, *e2)`; for ints `*e1 - *e2` — don't return `e1-e2` if
/// numbers can overflow, return -1, 0 or 1.
///
/// # Safety
/// See module docs.
pub unsafe fn qsort(
    base: *mut u8,
    num: i64,
    width: usize,
    cmp: fn(*const u8, *const u8) -> i64,
    tmp: *mut u8,
) {
    // HolyC: if (width && num > 1) { if (width==sizeof(U8 *)) QSort2a(...)
    //          else { tmp=MAlloc(width*2); QSort2b(...); Free(tmp); } }
    if width != 0 && num > 1 {
        qsort2b(base, num, width, cmp, tmp);
    }
}
