extern crate alloc;

pub(super) fn push<T>(pair: (alloc::vec::Vec<T>, T)) -> alloc::vec::Vec<T> {
    let (mut vec, item) = pair;
    vec.push(item);
    vec
}

pub(super) fn len<T>(vec: alloc::vec::Vec<T>) -> (u64, alloc::vec::Vec<T>) {
    (vec.len() as u64, vec)
}

pub(super) fn pop<T>(mut vec: alloc::vec::Vec<T>) -> (T, alloc::vec::Vec<T>) {
    let last = vec.pop().expect("pop is only called on a non-empty vector");
    (last, vec)
}
