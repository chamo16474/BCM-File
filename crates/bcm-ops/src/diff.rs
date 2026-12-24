// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Compares two texts line by line, with the method of Myers (1986).

/// The work grows with the square of this, so larger differences are shown as one block.
const MOST_CHANGES: usize = 2000;

/// One line of the two texts beside each other, by line number from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    pub left: Option<usize>,
    pub right: Option<usize>,
    pub same: bool,
}

/// Pairs the lines of two texts. Changed lines stand beside each other.
pub fn lines(left: &[&str], right: &[&str]) -> Vec<Pair> {
    let start = left.iter().zip(right).take_while(|(a, b)| a == b).count();
    let (rest_left, rest_right) = (&left[start..], &right[start..]);
    let end = rest_left
        .iter()
        .rev()
        .zip(rest_right.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let middle_left = &rest_left[..rest_left.len() - end];
    let middle_right = &rest_right[..rest_right.len() - end];

    let mut pairs = Vec::with_capacity(left.len().max(right.len()));
    let same = |left, right| Pair {
        left: Some(left),
        right: Some(right),
        same: true,
    };
    pairs.extend((0..start).map(|at| same(at, at)));
    let (mut a, mut b) = (0, 0);
    let change = |a: std::ops::Range<usize>, b: std::ops::Range<usize>, pairs: &mut Vec<Pair>| {
        for at in 0..a.len().max(b.len()) {
            pairs.push(Pair {
                left: (at < a.len()).then(|| start + a.start + at),
                right: (at < b.len()).then(|| start + b.start + at),
                same: false,
            });
        }
    };
    for (x, y) in common(middle_left, middle_right) {
        change(a..x, b..y, &mut pairs);
        pairs.push(same(start + x, start + y));
        (a, b) = (x + 1, y + 1);
    }
    change(a..middle_left.len(), b..middle_right.len(), &mut pairs);
    let (tail_left, tail_right) = (left.len() - end, right.len() - end);
    pairs.extend((0..end).map(|at| same(tail_left + at, tail_right + at)));
    pairs
}

/// The positions of lines that both have, in order. Empty if there are too many changes.
fn common(left: &[&str], right: &[&str]) -> Vec<(usize, usize)> {
    let (n, m) = (left.len() as isize, right.len() as isize);
    let most = (left.len() + right.len()).min(MOST_CHANGES) as isize;
    let offset = most + 1;
    let mut furthest = vec![0_isize; 2 * offset as usize + 1];
    let mut steps: Vec<Vec<isize>> = Vec::new();
    let at = |diagonal: isize| (diagonal + offset) as usize;
    let down = |furthest: &[isize], d: isize, k: isize| {
        k == -d || (k != d && furthest[at(k - 1)] < furthest[at(k + 1)])
    };
    let mut found = None;
    'search: for d in 0..=most {
        // Only the part that this step can reach.
        steps.push(furthest[at(-d - 1)..=at(d + 1)].to_vec());
        for k in (-d..=d).step_by(2) {
            let mut x = match down(&furthest, d, k) {
                true => furthest[at(k + 1)],
                false => furthest[at(k - 1)] + 1,
            };
            while x < n
                && x - k < m
                && x >= 0
                && x - k >= 0
                && left[x as usize] == right[(x - k) as usize]
            {
                x += 1;
            }
            furthest[at(k)] = x;
            if x >= n && x - k >= m {
                found = Some(d);
                break 'search;
            }
        }
    }
    let Some(last) = found else {
        return Vec::new();
    };
    let mut pairs = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (0..=last).rev() {
        let step = &steps[d as usize];
        let read = |k: isize| step[(k + d + 1) as usize];
        let k = x - y;
        let goes_down = k == -d || (k != d && read(k - 1) < read(k + 1));
        let before = if goes_down { k + 1 } else { k - 1 };
        let (start_x, start_y) = match d {
            0 => (0, 0),
            _ => (read(before), read(before) - before),
        };
        while x > start_x && y > start_y {
            // The steps without a change, walked backwards.
            if d > 0 && ((goes_down && x == start_x) || (!goes_down && y == start_y)) {
                break;
            }
            x -= 1;
            y -= 1;
            pairs.push((x as usize, y as usize));
        }
        (x, y) = (start_x, start_y);
    }
    pairs.reverse();
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks that the pairs give back both texts and returns the number of changed rows.
    fn check(left: &str, right: &str) -> usize {
        let (a, b): (Vec<&str>, Vec<&str>) =
            (left.split(' ').collect(), right.split(' ').collect());
        let pairs = lines(&a, &b);
        let lefts: Vec<usize> = pairs.iter().filter_map(|pair| pair.left).collect();
        let rights: Vec<usize> = pairs.iter().filter_map(|pair| pair.right).collect();
        assert_eq!(
            lefts,
            (0..a.len()).collect::<Vec<_>>(),
            "{left} / {right}: {pairs:?}"
        );
        assert_eq!(
            rights,
            (0..b.len()).collect::<Vec<_>>(),
            "{left} / {right}: {pairs:?}"
        );
        for pair in pairs.iter().filter(|pair| pair.same) {
            assert_eq!(a[pair.left.unwrap()], b[pair.right.unwrap()]);
        }
        pairs.iter().filter(|pair| !pair.same).count()
    }

    #[test]
    fn texts_are_paired_with_few_changes() {
        assert_eq!(check("a b c", "a b c"), 0);
        assert_eq!(check("a b c d", "a x c d"), 1);
        assert_eq!(check("a b c d", "a c d"), 1);
        assert_eq!(check("a c d", "a b c d e"), 2);
        assert_eq!(check("a b c a b b a", "c b a b a c"), 5);
        assert_eq!(check("x", "y"), 1);
    }

    #[test]
    fn random_texts_never_lose_a_line() {
        let mut x = 1_u32;
        let mut next = |most: u32| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (x >> 16) % most
        };
        for _ in 0..500 {
            let mut text = || {
                let words: Vec<String> = (0..=next(30)).map(|_| next(5).to_string()).collect();
                words.join(" ")
            };
            let (left, right) = (text(), text());
            check(&left, &right);
        }
    }
}
