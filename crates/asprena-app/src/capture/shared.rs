//! One source that several readers share, each of them getting each new item once.
//!
//! For Desktop Duplication: a screen can be duplicated once per program, so the panels that
//! show the same screen share one duplicate (see `CaptureManager::duplicate`). Free of
//! Windows, so that its tests run anywhere:
//! `rustc --edition 2021 --test crates/asprena-app/src/capture/shared.rs -o shared && ./shared`

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::{Rc, Weak};

struct Entry<T> {
    source: T,
    /// How many new items `source` gave.
    number: u64,
    /// It failed: each of its readers is told so, and no new reader joins it.
    failed: Option<String>,
}

/// The open sources, by key. A source is dropped (closed) with its last reader.
pub struct Pool<K, T> {
    open: HashMap<K, Weak<RefCell<Entry<T>>>>,
}

impl<K: Eq + Hash + Clone, T> Pool<K, T> {
    pub fn new() -> Self {
        Self { open: HashMap::new() }
    }

    /// A new reader of the source open for `key`, if one is and has not failed. It gets the
    /// newest item at its first `poll`.
    pub fn join(&mut self, key: &K) -> Option<Reader<K, T>> {
        self.open.retain(|_, entry| entry.strong_count() > 0);
        let entry = self.open.get(key)?.upgrade()?;
        if entry.borrow().failed.is_some() {
            return None;
        }
        Some(Reader { key: key.clone(), entry, seen: 0 })
    }

    /// The first reader of `source`, newly open for `key`. A failed source that was there
    /// stays with its readers until they let it go.
    pub fn open(&mut self, key: K, source: T) -> Reader<K, T> {
        let entry = Rc::new(RefCell::new(Entry { source, number: 0, failed: None }));
        self.open.insert(key.clone(), Rc::downgrade(&entry));
        Reader { key, entry, seen: 0 }
    }
}

pub struct Reader<K, T> {
    key: K,
    entry: Rc<RefCell<Entry<T>>>,
    /// The number of the newest item this reader got.
    seen: u64,
}

impl<K, T> Reader<K, T> {
    pub fn key(&self) -> &K {
        &self.key
    }

    /// Asks the source for news (`poll` gives true when it has a new item), then gives its
    /// newest item (`latest`) unless this reader had it already. Whichever reader asks, the
    /// others get the item at their next `poll`. An error fails the source for all of them.
    /// `latest` is also told whether this reader had the item before that one.
    pub fn poll<I>(
        &mut self,
        poll: impl FnOnce(&mut T) -> Result<bool, String>,
        latest: impl FnOnce(&T, bool) -> Option<I>,
    ) -> Result<Option<I>, String> {
        let mut entry = self.entry.borrow_mut();
        if let Some(why) = &entry.failed {
            return Err(why.clone());
        }
        match poll(&mut entry.source) {
            Ok(true) => entry.number += 1,
            Ok(false) => {}
            Err(why) => {
                entry.failed = Some(why.clone());
                return Err(why);
            }
        }
        if entry.number == self.seen {
            return Ok(None);
        }
        let item = latest(&entry.source, entry.number == self.seen + 1);
        if item.is_some() {
            self.seen = entry.number;
        }
        Ok(item)
    }

    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&self.entry.borrow().source)
    }

    /// The same for all readers of one source: for counting sources, not readers.
    pub fn source_id(&self) -> usize {
        Rc::as_ptr(&self.entry) as *const () as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A source that has a new item when `next` is set, and keeps its newest one.
    #[derive(Default)]
    struct Fake {
        next: Option<u32>,
        newest: Option<u32>,
        polls: u32,
        fail: bool,
    }

    fn read(r: &mut Reader<u8, Fake>) -> Result<Option<u32>, String> {
        r.poll(
            |f| {
                f.polls += 1;
                if f.fail {
                    return Err("lost".into());
                }
                Ok(f.next.take().map(|n| f.newest = Some(n)).is_some())
            },
            |f, _| f.newest,
        )
    }

    fn give(r: &Reader<u8, Fake>, n: u32) {
        r.entry.borrow_mut().source.next = Some(n);
    }

    #[test]
    fn each_reader_gets_each_new_item_once() {
        let mut pool = Pool::new();
        let mut a = pool.open(1, Fake::default());
        let mut b = pool.join(&1).unwrap();
        assert_eq!(read(&mut a), Ok(None));
        give(&a, 7);
        // `a` asks and gets it; `b` gets it at its next poll although the source has nothing new.
        assert_eq!(read(&mut a), Ok(Some(7)));
        assert_eq!(read(&mut a), Ok(None));
        assert_eq!(read(&mut b), Ok(Some(7)));
        assert_eq!(read(&mut b), Ok(None));
        // `b` asks this time.
        give(&a, 8);
        assert_eq!(read(&mut b), Ok(Some(8)));
        assert_eq!(read(&mut a), Ok(Some(8)));
        assert_eq!(a.with(|f| f.polls), 7);
    }

    #[test]
    fn a_reader_that_misses_polls_gets_only_the_newest() {
        let mut pool = Pool::new();
        let mut a = pool.open(1, Fake::default());
        let mut b = pool.join(&1).unwrap();
        for n in 1..=3 {
            give(&a, n);
            assert_eq!(read(&mut a), Ok(Some(n)));
        }
        assert_eq!(read(&mut b), Ok(Some(3)));
        assert_eq!(read(&mut b), Ok(None));
    }

    #[test]
    fn a_reader_is_told_whether_it_missed_one() {
        let mut pool = Pool::new();
        let mut a = pool.open(1, Fake::default());
        let mut b = pool.join(&1).unwrap();
        let next = |r: &mut Reader<u8, Fake>| r.poll(|f| Ok(f.next.take().map(|n| f.newest = Some(n)).is_some()), |_, next| Some(next));
        for (n, both) in [(1, true), (2, false), (3, true), (4, true)] {
            give(&a, n);
            assert_eq!(next(&mut a), Ok(Some(true)), "{n}");
            if both {
                assert_eq!(next(&mut b), Ok(Some(n != 3)), "{n}");
            }
        }
    }

    #[test]
    fn a_new_reader_gets_the_newest_item_at_once() {
        let mut pool = Pool::new();
        let mut a = pool.open(1, Fake::default());
        give(&a, 5);
        assert_eq!(read(&mut a), Ok(Some(5)));
        let mut b = pool.join(&1).unwrap();
        assert_eq!(read(&mut b), Ok(Some(5)));
        // Nothing came yet: nothing to give.
        let mut c = pool.open(2, Fake::default());
        let mut d = pool.join(&2).unwrap();
        assert_eq!((read(&mut c), read(&mut d)), (Ok(None), Ok(None)));
    }

    #[test]
    fn a_source_closes_with_its_last_reader() {
        let mut pool = Pool::new();
        let a = pool.open(1, Fake::default());
        let b = pool.join(&1).unwrap();
        assert_eq!(a.source_id(), b.source_id());
        drop(a);
        // Still open for `b`.
        let c = pool.join(&1).unwrap();
        assert_eq!(c.source_id(), b.source_id());
        let weak = Rc::downgrade(&b.entry);
        drop((b, c));
        assert!(weak.upgrade().is_none());
        assert!(pool.join(&1).is_none());
        assert!(pool.open.is_empty());
        // Other keys are other sources.
        let (x, y) = (pool.open(1, Fake::default()), pool.open(2, Fake::default()));
        assert_ne!(x.source_id(), y.source_id());
    }

    #[test]
    fn a_failure_reaches_every_reader_and_no_one_joins() {
        let mut pool = Pool::new();
        let mut a = pool.open(1, Fake::default());
        let mut b = pool.join(&1).unwrap();
        a.entry.borrow_mut().source.fail = true;
        assert_eq!(read(&mut a), Err("lost".into()));
        // `b` is told without polling the lost source again.
        assert_eq!(read(&mut b), Err("lost".into()));
        assert_eq!(a.with(|f| f.polls), 1);
        assert!(pool.join(&1).is_none());
        // A new source for the key, while `b` still holds the failed one.
        let mut c = pool.open(1, Fake::default());
        assert_ne!(c.source_id(), b.source_id());
        assert_eq!(read(&mut c), Ok(None));
        assert_eq!(pool.join(&1).unwrap().source_id(), c.source_id());
        assert_eq!(read(&mut b), Err("lost".into()));
    }
}
