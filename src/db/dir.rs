use std::borrow::Cow;
use std::fmt::{self, Display, Formatter};

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct Dir<'a> {
    #[serde(borrow)]
    pub path: Cow<'a, str>,
    pub rank: Rank,
    pub last_accessed: Epoch,
}

impl Dir<'_> {
    pub fn display(&self) -> DirDisplay<'_> {
        DirDisplay::new(self)
    }

    pub fn score(&self, now: Epoch, halflife: Rank) -> Rank {
        let age = now.saturating_sub(self.last_accessed) as Rank;
        self.rank * 0.5_f64.powf(age / halflife)
    }
}

pub struct DirDisplay<'a> {
    dir: &'a Dir<'a>,
    now: Option<Epoch>,
    halflife: Rank,
    separator: char,
}

impl<'a> DirDisplay<'a> {
    fn new(dir: &'a Dir) -> Self {
        Self { dir, now: None, halflife: 0.0, separator: ' ' }
    }

    pub fn with_score(mut self, now: Epoch, halflife: Rank) -> Self {
        self.now = Some(now);
        self.halflife = halflife;
        self
    }

    pub fn with_separator(mut self, separator: char) -> Self {
        self.separator = separator;
        self
    }
}

impl Display for DirDisplay<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if let Some(now) = self.now {
            let score = self.dir.score(now, self.halflife).clamp(0.0, 9999.0);
            write!(f, "{score:>6.1}{}", self.separator)?;
        }
        write!(f, "{}", self.dir.path)
    }
}

pub type Rank = f64;
pub type Epoch = u64;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::DAY;

    #[test]
    fn score_decays_exponentially() {
        let dir = Dir { path: Cow::Borrowed("/tmp/example"), rank: 8.0, last_accessed: 0 };
        let halflife = 7.0 * DAY as Rank;
        assert_eq!(dir.score(0, halflife), 8.0);
        assert!((dir.score(7 * DAY, halflife) - 4.0).abs() < 1e-9);
        assert!((dir.score(14 * DAY, halflife) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn score_treats_clock_skew_as_fresh() {
        let dir = Dir { path: Cow::Borrowed("/tmp/example"), rank: 3.0, last_accessed: 100 };
        assert_eq!(dir.score(50, 7.0 * DAY as Rank), 3.0);
    }
}
