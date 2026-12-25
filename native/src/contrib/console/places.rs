//! Where a page has been, for its Back and Forward: Memory's and Disassembly's.

/// The most places kept behind.
const MOST: usize = 200;

#[derive(Debug)]
pub struct Places<T> {
    behind: Vec<T>,
    ahead: Vec<T>,
}

impl<T> Default for Places<T> {
    fn default() -> Self {
        Self {
            behind: Vec::new(),
            ahead: Vec::new(),
        }
    }
}

impl<T: PartialEq> Places<T> {
    /// Keeps the place that is left for another. What was ahead is not any more, as in a browser.
    pub fn leave(&mut self, from: T) {
        self.ahead.clear();
        if self.behind.last() == Some(&from) {
            return;
        }
        self.behind.push(from);
        if self.behind.len() > MOST {
            self.behind.remove(0);
        }
    }

    pub fn back(&mut self, now: Option<T>) -> Option<T> {
        Self::go(&mut self.behind, &mut self.ahead, now)
    }

    pub fn forward(&mut self, now: Option<T>) -> Option<T> {
        Self::go(&mut self.ahead, &mut self.behind, now)
    }

    /// The next place that is another than `now`, which is kept on the other side.
    fn go(from: &mut Vec<T>, to: &mut Vec<T>, now: Option<T>) -> Option<T> {
        while from.last().is_some_and(|p| Some(p) == now.as_ref()) {
            from.pop();
        }
        let next = from.pop()?;
        to.extend(now);
        Some(next)
    }

    /// Forgets the places that are gone.
    pub fn retain(&mut self, is_there: impl Fn(&T) -> bool) {
        self.behind.retain(&is_there);
        self.ahead.retain(&is_there);
    }

    pub fn has_back(&self) -> bool {
        !self.behind.is_empty()
    }

    pub fn has_forward(&self) -> bool {
        !self.ahead.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_back_and_forward_as_a_browser() {
        let mut p = Places::default();
        assert_eq!(p.back(Some(1)), None);
        // 1, then 2, then 3.
        p.leave(1);
        p.leave(2);
        assert_eq!(p.back(Some(3)), Some(2));
        assert_eq!(p.back(Some(2)), Some(1));
        assert!(!p.has_back() && p.has_forward());
        assert_eq!(p.forward(Some(1)), Some(2));
        assert_eq!(p.forward(Some(2)), Some(3));
        assert_eq!(p.forward(Some(3)), None);
        // Somewhere else from 2: 3 is not ahead any more.
        assert_eq!(p.back(Some(3)), Some(2));
        p.leave(2);
        assert!(!p.has_forward());
        assert_eq!(p.back(Some(9)), Some(2));
    }

    #[test]
    fn keeps_each_place_once_and_not_without_end() {
        let mut p = Places::default();
        p.leave(5);
        p.leave(5);
        assert_eq!(p.back(Some(5)), None);
        for i in 0..MOST + 50 {
            p.leave(i);
        }
        assert_eq!(p.behind.len(), MOST);
        p.retain(|i| *i == 60);
        assert_eq!(p.back(None), Some(60));
        assert!(!p.has_back() && !p.has_forward());
    }
}
