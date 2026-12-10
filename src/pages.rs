//! A selection of pages like "1-3,7,10-": numbers from 1, ranges with an open end; empty
//! means all pages.

/// At most this many characters in a selection.
const MAX_LEN: usize = 1000;

/// Parsed selection; no ranges means all pages.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pages(Vec<(usize, Option<usize>)>);

impl Pages {
    /// Parses a selection; the error names the part that is wrong.
    pub fn parse(s: &str) -> Result<Pages, String> {
        if s.len() > MAX_LEN {
            return Err(format!("pages is longer than {MAX_LEN} characters"));
        }
        let mut ranges = Vec::new();
        if s.trim().is_empty() {
            return Ok(Pages(ranges));
        }
        for part in s.split(',') {
            let part = part.trim();
            let number = |t: &str| -> Result<usize, String> {
                match t.trim().parse::<usize>() {
                    Ok(0) => Err(format!("pages: {part:?}: pages count from 1")),
                    Ok(n) => Ok(n),
                    Err(_) => Err(format!("pages: {part:?} is not a page or range like 1-3, 7 or 10-")),
                }
            };
            let range = match part.split_once('-') {
                None => {
                    let n = number(part)?;
                    (n, Some(n))
                }
                Some((a, b)) if b.trim().is_empty() => (number(a)?, None),
                Some((a, b)) => {
                    let (a, b) = (number(a)?, number(b)?);
                    if b < a {
                        return Err(format!("pages: {part:?} goes backwards"));
                    }
                    (a, Some(b))
                }
            };
            ranges.push(range);
        }
        Ok(Pages(ranges))
    }

    /// Whether page n (from 1) is selected.
    pub fn contains(&self, n: usize) -> bool {
        self.0.is_empty() || self.0.iter().any(|&(a, b)| n >= a && b.is_none_or(|b| n <= b))
    }
}

/// Whether a value of the configuration is still a variable (checked again in the run).
pub fn is_variable(s: &str) -> bool {
    s.contains("${")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selections() {
        let p = Pages::parse("1-3, 7,10-").unwrap();
        let got: Vec<usize> = (1..=12).filter(|&n| p.contains(n)).collect();
        assert_eq!(got, [1, 2, 3, 7, 10, 11, 12]);
        assert!(Pages::parse("").unwrap().contains(9999));
        assert!(Pages::parse(" ").unwrap().contains(1));
        assert_eq!(Pages::parse("2").unwrap(), Pages(vec![(2, Some(2))]));
    }

    #[test]
    fn mistakes() {
        for (s, want) in [
            ("0", "count from 1"),
            ("3-1", "goes backwards"),
            ("a", "is not a page"),
            ("1,,2", "is not a page"),
            ("-3", "is not a page"),
            ("1-2-3", "is not a page"),
        ] {
            let e = Pages::parse(s).unwrap_err();
            assert!(e.contains(want), "{s}: {e}");
        }
        assert!(Pages::parse(&"1,".repeat(600)).unwrap_err().contains("longer than"));
    }
}
