//! Spectrum identities made when they are asked for.

use rawbridge_msdata::model::SpectrumIdentity;
use std::sync::OnceLock;

/// Identities made at a time.
const CHUNK: usize = 1 << 12;

/// The identities of a list whose native IDs follow from the index. An ion mobility run can have
/// millions of spectra, and an identity takes over 100 bytes, so none is made on opening:
/// [`get`](Self::get) makes those around the one asked for and keeps them, because
/// `SpectrumList::spectrum_identity` returns a reference.
pub(crate) struct LazyIdentities {
    size: usize,
    chunks: Vec<OnceLock<Box<[SpectrumIdentity]>>>,
}

impl LazyIdentities {
    pub(crate) fn new(size: usize) -> Self {
        LazyIdentities {
            size,
            chunks: (0..size.div_ceil(CHUNK)).map(|_| OnceLock::new()).collect(),
        }
    }

    /// The identity of spectrum `index`, `None` past the end. `native_id` gives the ID of any
    /// spectrum of the list.
    pub(crate) fn get(
        &self,
        index: usize,
        native_id: impl Fn(usize) -> String,
    ) -> Option<&SpectrumIdentity> {
        let chunk = self.chunks.get(index / CHUNK)?.get_or_init(|| {
            let start = index / CHUNK * CHUNK;
            (start..self.size.min(start + CHUNK))
                .map(|index| identity(index, native_id(index)))
                .collect()
        });
        chunk.get(index % CHUNK)
    }

    /// [`get`](Self::get) without keeping anything.
    pub(crate) fn make(
        &self,
        index: usize,
        native_id: impl Fn(usize) -> String,
    ) -> Option<SpectrumIdentity> {
        (index < self.size).then(|| identity(index, native_id(index)))
    }
}

fn identity(index: usize, id: String) -> SpectrumIdentity {
    SpectrumIdentity {
        index,
        id,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn makes_only_the_chunk_asked_for_and_only_once() {
        let size = 2 * CHUNK + 3;
        let made = Cell::new(0);
        let id = |i: usize| {
            made.set(made.get() + 1);
            format!("scan={}", i + 1)
        };
        let list = LazyIdentities::new(size);
        assert_eq!(made.get(), 0);
        let last = list.get(size - 1, id).unwrap();
        assert_eq!((last.index, last.id.as_str()), (size - 1, "scan=8195"));
        assert_eq!(made.get(), 3);
        for i in [CHUNK, CHUNK + 1, 2 * CHUNK - 1] {
            let identity = list.get(i, id).unwrap();
            assert_eq!(
                (identity.index, &identity.id),
                (i, &format!("scan={}", i + 1))
            );
        }
        assert_eq!(made.get(), 3 + CHUNK);
        assert!(list.get(size, id).is_none());
        assert!(list.get(usize::MAX, id).is_none());
        assert!(LazyIdentities::new(0).get(0, id).is_none());
    }
}
