use std::sync::LazyLock;

use regex::bytes::Regex;

use crate::ascii_regex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamingService {
    pub name: &'static str,
    /// Dictionarry's short code, such as `NF`. Several entries can share one.
    pub abbreviation: &'static str,
}

const DATA: &str = include_str!("../data/streaming-services.tsv");

/// One row of `data/streaming-services.tsv`; the file header explains the columns.
struct Row {
    name: &'static str,
    abbreviation: &'static str,
    pattern: &'static str,
    not_after: Option<&'static str>,
}

fn parse_row(line: &'static str) -> Option<Row> {
    let mut cols = line.split('\t');
    let row = Row {
        name: cols.next().filter(|s| !s.is_empty())?,
        abbreviation: cols.next().filter(|s| !s.is_empty())?,
        pattern: cols.next().filter(|s| !s.is_empty())?,
        not_after: cols.next().filter(|s| !s.is_empty()),
    };
    cols.next().is_none().then_some(row)
}

fn data_rows() -> impl Iterator<Item = &'static str> {
    DATA.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
}

struct Compiled {
    service: StreamingService,
    pattern: Regex,
    not_after: Option<Regex>,
}

impl Compiled {
    fn matches(&self, haystack: &[u8]) -> bool {
        let Some(not_after) = &self.not_after else {
            return self.pattern.is_match(haystack);
        };
        // Retry from every candidate start, not from the end of the last match, so a rejected
        // `DTS-HD MA` cannot hide a later `MA` that the greedy match swallowed.
        let mut at = 0;
        while let Some(m) = self.pattern.find_at(haystack, at) {
            if !not_after.is_match(&haystack[..m.start()]) {
                return true;
            }
            at = m.start() + 1;
        }
        false
    }
}

static SERVICES: LazyLock<Vec<Compiled>> = LazyLock::new(|| {
    data_rows()
        .filter_map(parse_row)
        .map(|r| Compiled {
            service: StreamingService {
                name: r.name,
                abbreviation: r.abbreviation,
            },
            pattern: ascii_regex(r.pattern),
            not_after: r.not_after.map(|p| ascii_regex(&format!(r"(?:{p})\z"))),
        })
        .collect()
});

/// The first streaming service named in a release name.
#[must_use]
pub fn detect_streaming_service(name: &str) -> Option<&'static StreamingService> {
    let haystack = name.as_bytes();
    SERVICES
        .iter()
        .find(|c| c.matches(haystack))
        .map(|c| &c.service)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn abbreviation(name: &str) -> Option<&'static str> {
        detect_streaming_service(name).map(|s| s.abbreviation)
    }

    #[test]
    fn every_data_row_parses_and_compiles() {
        let bad: Vec<_> = data_rows().filter(|l| parse_row(l).is_none()).collect();
        assert!(bad.is_empty(), "unparseable rows: {bad:?}");
        assert_eq!(SERVICES.len(), data_rows().count());
    }

    #[test]
    fn plus_services_end_at_the_plus() {
        assert_eq!(abbreviation("Movie.Apple TV+.WEB-DL"), Some("ATVP"));
        assert_eq!(abbreviation("Movie.Apple.TV+.WEB-DL"), Some("ATVP"));
        assert_eq!(abbreviation("Movie.Apple TV+HEVC"), Some("ATVP"));
        assert_eq!(abbreviation("Movie.Disney+.WEB-DL"), Some("DSNP"));
        assert_eq!(abbreviation("Movie.DSNP.WEB-DL"), Some("DSNP"));
        assert_eq!(abbreviation("Movie.ATVx.WEB-DL"), None);
    }

    #[test]
    fn a_rejected_dts_hd_ma_does_not_hide_a_later_ma() {
        assert_eq!(abbreviation("Movie.DTS-HD.MA.5.1.MA.WEB-DL"), Some("MOVI"));
        assert_eq!(abbreviation("Movie.DTS-HD.MA.WEB-DL"), None);
    }

    #[test]
    fn max_after_hbo_is_not_max() {
        assert_eq!(abbreviation("Show.HBO MAX WEB-DL"), Some("HBOM"));
        assert_eq!(abbreviation("Show.hbo-max.webrip"), Some("HBOM"));
        assert_eq!(abbreviation("Show.MAX.WEBRip"), Some("MAX"));
    }

    #[test]
    fn lookahead_services_need_the_web_tag() {
        assert_eq!(abbreviation("Movie.Amazon.Prime"), None);
        assert_eq!(abbreviation("Movie.AMAZON.WEBRip"), Some("AMAZ"));
    }
}
