//! One bit per calendar day, one 384-bit row per year (SPEC-0028 §4.4.5).

use jiff::civil::Date;

use super::{add_days, ymd, CalendarError};

/// Words per year row (6 × 64 = 384 ≥ 366 days).
const WORDS: usize = 6;

/// Day-indexed bitset over a contiguous range of years.
#[derive(Debug)]
pub(crate) struct YearTable {
    first_year: i16,
    rows: Box<[[u64; WORDS]]>,
}

impl YearTable {
    /// Sets the bit of every day of `first..=last` for which `on(day)` holds.
    pub(crate) fn build(
        first: i16,
        last: i16,
        mut on: impl FnMut(Date) -> Result<bool, CalendarError>,
    ) -> Result<Self, CalendarError> {
        let mut rows = Vec::with_capacity(usize::try_from(last - first + 1).unwrap_or(0));
        for year in first..=last {
            let mut row = [0u64; WORDS];
            let mut day = ymd(year, 1, 1)?;
            let len = usize::try_from(day.days_in_year()).unwrap_or(0);
            for idx in 0..len {
                if on(day)? {
                    row[idx / 64] |= 1u64 << (idx % 64);
                }
                if idx + 1 < len {
                    day = add_days(day, 1)?;
                }
            }
            rows.push(row);
        }
        Ok(Self {
            first_year: first,
            rows: rows.into_boxed_slice(),
        })
    }

    fn row(&self, year: i16) -> Option<&[u64; WORDS]> {
        let idx = usize::try_from(i32::from(year) - i32::from(self.first_year)).ok()?;
        self.rows.get(idx)
    }

    /// Bit of `d`, or `None` outside the table.
    pub(crate) fn get(&self, d: Date) -> Option<bool> {
        let row = self.row(d.year())?;
        let idx = usize::try_from(d.day_of_year() - 1).ok()?;
        Some(row[idx / 64] >> (idx % 64) & 1 == 1)
    }

    /// Number of set bits in `[start, end)`. Days outside the table count as unset.
    pub(crate) fn count(&self, start: Date, end: Date) -> i64 {
        if end <= start {
            return 0;
        }
        let mut total = 0i64;
        for year in start.year()..=end.year() {
            let Some(row) = self.row(year) else { continue };
            let from = if year == start.year() {
                usize::try_from(start.day_of_year() - 1).unwrap_or(0)
            } else {
                0
            };
            let to = if year == end.year() {
                usize::try_from(end.day_of_year() - 1).unwrap_or(0)
            } else {
                WORDS * 64
            };
            total += i64::from(count_range(row, from, to));
        }
        total
    }

    /// Heap bytes held by the table.
    pub(crate) fn heap_bytes(&self) -> usize {
        std::mem::size_of_val(&*self.rows)
    }
}

/// Set bits of `row` in the bit range `[from, to)`.
fn count_range(row: &[u64; WORDS], from: usize, to: usize) -> u32 {
    let mut n = 0;
    for (w, word) in row.iter().enumerate() {
        let lo = w * 64;
        let hi = lo + 64;
        if to <= lo || from >= hi {
            continue;
        }
        let a = from.saturating_sub(lo);
        let b = (to - lo).min(64);
        let mask = if b - a == 64 {
            u64::MAX
        } else {
            ((1u64 << (b - a)) - 1) << a
        };
        n += (word & mask).count_ones();
    }
    n
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn counts_and_reads_every_day() {
        let t = YearTable::build(2023, 2025, |d| Ok(d.day() % 2 == 1)).unwrap();
        let odd_days_2024 = (1..=12)
            .map(|m| {
                let len = i64::from(ymd(2024, m, 1).unwrap().days_in_month());
                (len + 1) / 2
            })
            .sum::<i64>();
        assert_eq!(
            t.count(ymd(2024, 1, 1).unwrap(), ymd(2025, 1, 1).unwrap()),
            odd_days_2024
        );
        assert_eq!(t.get(ymd(2024, 12, 31).unwrap()), Some(true));
        assert_eq!(t.get(ymd(2024, 2, 29).unwrap()), Some(true));
        assert_eq!(t.get(ymd(2024, 2, 28).unwrap()), Some(false));
        assert_eq!(t.get(ymd(2026, 1, 1).unwrap()), None);
        assert_eq!(
            t.count(ymd(2023, 12, 31).unwrap(), ymd(2024, 1, 2).unwrap()),
            2
        );
    }
}
