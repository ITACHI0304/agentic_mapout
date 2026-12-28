//! Independent black-box checks for the ripgrep matcher task.
use grep_matcher::ByteSet;
use std::iter::FusedIterator;

fn iterator<I: ExactSizeIterator<Item = u8> + DoubleEndedIterator + Clone + FusedIterator>(
    mut it: I,
    expected: &[u8],
) {
    let mut lo = 0;
    let mut hi = expected.len();
    while lo < hi {
        assert_eq!(it.len(), hi - lo);
        assert_eq!(it.clone().collect::<Vec<_>>(), expected[lo..hi]);
        if (hi - lo) % 3 == 0 {
            hi -= 1;
            assert_eq!(it.next_back(), Some(expected[hi]));
        } else {
            assert_eq!(it.next(), Some(expected[lo]));
            lo += 1;
        }
    }
    assert_eq!(it.len(), 0);
    assert_eq!((it.next(), it.next_back(), it.next()), (None, None, None));
}

fn main() {
    let mut a = ByteSet::empty();
    assert!(a.is_empty());
    iterator(a.iter(), &[]);
    iterator(ByteSet::full().iter(), &(0..=255).collect::<Vec<_>>());
    let mut b = ByteSet::empty();
    for x in 0..=255 {
        if x % 3 == 0 || x % 64 == 0 {
            a.add(x)
        }
        if x % 5 == 0 || x % 64 == 63 {
            b.add(x)
        }
    }
    let snapshot = a.iter();
    let expected = (&a).into_iter().collect::<Vec<_>>();
    assert_eq!(a.len(), expected.len());
    assert_eq!(
        format!("{a:?}"),
        format!(
            "ByteSet({:?})",
            expected.iter().collect::<std::collections::BTreeSet<_>>()
        )
    );
    for (op, set) in [a.union(&b), a.intersection(&b), a.difference(&b)]
        .iter()
        .enumerate()
    {
        let xs = (0..=255)
            .filter(|&x| match op {
                0 => a.contains(x) || b.contains(x),
                1 => a.contains(x) && b.contains(x),
                _ => a.contains(x) && !b.contains(x),
            })
            .collect::<Vec<_>>();
        iterator(set.iter(), &xs);
        assert_eq!(set.len(), xs.len());
    }
    a.remove_all(0, 255);
    assert!(a.is_empty());
    iterator(snapshot, &expected);
}
