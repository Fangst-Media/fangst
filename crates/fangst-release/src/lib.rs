//! Release-name parsing.
//!
//! [`parse`] reads a scene or P2P release name such as `Dune.2021.2160p.WEB-DL.DDP5.1.Atmos.DV.HEVC-GROUP`
//! into a title, year, season and episode, resolution, source, codecs, HDR format, release group,
//! streaming service and a 0 to 100 quality score.
//!
//! The rules started as a port of the TypeScript parser this crate replaces and are checked
//! against the fixtures in `fixtures/release-names/`. Matching uses ASCII semantics throughout (word boundaries, digits,
//! case folding), the way the JavaScript patterns behaved, so `Café2021` still yields the year 2021.
//! Release group tiers and streaming-service patterns come from the Dictionarry database.

mod groups;
mod score;
mod streaming;

use std::sync::LazyLock;

use regex::bytes::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

pub use groups::{Tier, TierSource, release_group_tier};
pub use score::quality_score;
pub use streaming::{StreamingService, detect_streaming_service};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Resolution {
    #[serde(rename = "2160p")]
    P2160,
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "720p")]
    P720,
    #[serde(rename = "480p")]
    P480,
}

impl Resolution {
    fn from_token(t: &[u8]) -> Option<Self> {
        match t {
            b"2160p" => Some(Self::P2160),
            b"1080p" => Some(Self::P1080),
            b"720p" => Some(Self::P720),
            b"480p" => Some(Self::P480),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::P2160 => "2160p",
            Self::P1080 => "1080p",
            Self::P720 => "720p",
            Self::P480 => "480p",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Also `BDRip` and `BRRip`.
    Bluray,
    /// Also a bare `WEB` after the title.
    WebDl,
    WebRip,
    Hdtv,
    /// Also a bare `DVD` after the title.
    Dvd,
}

impl Source {
    fn from_token(t: &[u8]) -> Option<Self> {
        match t {
            b"bluray" | b"bdrip" | b"brrip" => Some(Self::Bluray),
            b"webdl" | b"web" => Some(Self::WebDl),
            b"webrip" => Some(Self::WebRip),
            b"hdtv" => Some(Self::Hdtv),
            b"dvdrip" | b"dvd" => Some(Self::Dvd),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bluray => "bluray",
            Self::WebDl => "webdl",
            Self::WebRip => "webrip",
            Self::Hdtv => "hdtv",
            Self::Dvd => "dvd",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoCodec {
    /// Also HEVC and H.265.
    X265,
    /// Also H.264.
    X264,
    Av1,
    Xvid,
}

impl VideoCodec {
    fn from_token(t: &[u8]) -> Option<Self> {
        match t {
            b"x265" | b"hevc" | b"h265" => Some(Self::X265),
            b"x264" | b"h264" => Some(Self::X264),
            b"av1" => Some(Self::Av1),
            b"xvid" => Some(Self::Xvid),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::X265 => "x265",
            Self::X264 => "x264",
            Self::Av1 => "av1",
            Self::Xvid => "xvid",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioCodec {
    /// Wins over whatever codec carries it.
    Atmos,
    TrueHd,
    DtsX,
    /// Also DTS-HD MA.
    DtsHd,
    Dts,
    Ddp,
    Dd,
    Flac,
    Aac,
    Ac3,
    Opus,
}

impl AudioCodec {
    fn from_token(t: &[u8]) -> Option<Self> {
        match t {
            b"truehd" => Some(Self::TrueHd),
            b"dtsx" => Some(Self::DtsX),
            b"dtshd" | b"dtshdma" => Some(Self::DtsHd),
            b"dts" => Some(Self::Dts),
            b"ddp" => Some(Self::Ddp),
            b"dd" => Some(Self::Dd),
            b"flac" => Some(Self::Flac),
            b"aac" => Some(Self::Aac),
            b"ac3" => Some(Self::Ac3),
            b"opus" => Some(Self::Opus),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Atmos => "atmos",
            Self::TrueHd => "truehd",
            Self::DtsX => "dtsx",
            Self::DtsHd => "dtshd",
            Self::Dts => "dts",
            Self::Ddp => "ddp",
            Self::Dd => "dd",
            Self::Flac => "flac",
            Self::Aac => "aac",
            Self::Ac3 => "ac3",
            Self::Opus => "opus",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Hdr {
    #[serde(rename = "dv")]
    DolbyVision,
    #[serde(rename = "hdr10+")]
    Hdr10Plus,
    /// Also a bare `HDR`.
    #[serde(rename = "hdr10")]
    Hdr10,
    #[serde(rename = "hlg")]
    Hlg,
}

impl Hdr {
    fn from_token(t: &[u8]) -> Option<Self> {
        match t {
            b"dv" | b"dovi" | b"dolbyvision" => Some(Self::DolbyVision),
            b"hdr10+" => Some(Self::Hdr10Plus),
            b"hdr10" | b"hdr" => Some(Self::Hdr10),
            b"hlg" => Some(Self::Hlg),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DolbyVision => "dv",
            Self::Hdr10Plus => "hdr10+",
            Self::Hdr10 => "hdr10",
            Self::Hlg => "hlg",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedRelease {
    pub title: String,
    pub year: Option<u16>,
    pub season: Option<u8>,
    pub episode: Option<u8>,
    pub resolution: Option<Resolution>,
    pub source: Option<Source>,
    pub video_codec: Option<VideoCodec>,
    pub audio_codec: Option<AudioCodec>,
    pub hdr: Option<Hdr>,
    pub release_group: Option<String>,
    /// `None` both for an unknown group and for a name without a group.
    pub release_group_tier: Option<Tier>,
    /// Dictionarry abbreviation, such as `NF` or `AMAZ`.
    pub streaming_service: Option<String>,
    pub is_remux: bool,
    pub proper: bool,
    pub repack: bool,
    pub quality_score: u8,
}

/// JavaScript's non-Unicode regexes treat `\b`, `\d`, `\s` and case folding as ASCII. Matching
/// bytes with Unicode off reproduces that, and match offsets always land on ASCII bytes, so they
/// are valid `str` boundaries.
pub(crate) fn ascii_regex(pattern: &str) -> Regex {
    RegexBuilder::new(pattern)
        .unicode(false)
        .case_insensitive(true)
        .build()
        .unwrap_or_else(|e| panic!("built-in pattern {pattern:?} must compile: {e}"))
}

struct Patterns {
    resolution: Regex,
    source: Regex,
    bare_source: Regex,
    remux: Regex,
    video_codec: Regex,
    atmos: Regex,
    audio_codec: Regex,
    hdr: Regex,
    year: Regex,
    season_episode: Regex,
    season_only: Regex,
    release_group: Regex,
    proper: Regex,
    real: Regex,
    repack: Regex,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| Patterns {
    resolution: ascii_regex(r"\b(2160p|1080p|720p|480p)\b"),
    source: ascii_regex(r"\b(blu-?ray|web[-.]?dl|web[-.]?rip|hdtv|dvd-?rip|bdrip|brrip)\b"),
    // Titles use these words too (`Charlottes.Web`), so they only count after the title.
    bare_source: ascii_regex(r"\b(web|dvd)\b"),
    remux: ascii_regex(r"\bremux\b"),
    video_codec: ascii_regex(r"\b(x265|x\.?264|hevc|h\.?265|h\.?264|av1|xvid)\b"),
    atmos: ascii_regex(r"\batmos\b"),
    // Channel counts are often glued on, as in `DDP5.1` or `AAC2.0`.
    audio_codec: ascii_regex(
        r"\b(truehd|dts-?x|dts-?hd(?:\s*ma)?|dts|ddp|dd|flac|aac|ac3|opus)(?:\d\.\d)?\b",
    ),
    // A `+` followed by a separator has no word boundary after it, so `HDR10+` ends at the `+`.
    hdr: ascii_regex(r"\b(hdr10\+|(?:dv|dovi|dolby[-. ]?vision|hdr10|hdr|hlg)\b)"),
    year: ascii_regex(r"\b(19\d{2}|20\d{2})\b"),
    season_episode: ascii_regex(r"\bs(\d{1,3})e(\d{1,2})\b"),
    season_only: ascii_regex(r"\bs(\d{1,3})\b"),
    // `[^\n\r]` stands in for JavaScript's `.`, which stops at both line endings.
    release_group: ascii_regex(r"-([a-z0-9]+)(?:\[[^\n\r]*?\])?$"),
    proper: ascii_regex(r"\bproper\b"),
    // Titles use this word too (`The.Real.World`), so it only counts after the title.
    real: ascii_regex(r"\breal\b"),
    repack: ascii_regex(r"\brepack\b"),
});

/// The first capture group, lowercased with the given separators removed, so `Blu-Ray` and
/// `bluray` map to the same variant.
fn token(re: &Regex, haystack: &[u8], strip: &[u8]) -> Option<Vec<u8>> {
    let group = re.captures(haystack)?.get(1)?;
    Some(normalize_token(group.as_bytes(), strip))
}

fn normalize_token(bytes: &[u8], strip: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .filter(|b| !strip.contains(b))
        .map(u8::to_ascii_lowercase)
        .collect()
}

fn number<T: std::str::FromStr>(bytes: &[u8]) -> Option<T> {
    std::str::from_utf8(bytes).ok()?.parse().ok()
}

/// Season, episode and where the marker starts. `SxxExx` wins over a bare `Sxx`.
fn season_and_episode(p: &Patterns, h: &[u8]) -> (Option<u8>, Option<u8>, Option<usize>) {
    if let Some(c) = p.season_episode.captures(h) {
        return (
            c.get(1).and_then(|m| number(m.as_bytes())),
            c.get(2).and_then(|m| number(m.as_bytes())),
            c.get(0).map(|m| m.start()),
        );
    }
    match p.season_only.captures(h) {
        Some(c) => (
            c.get(1).and_then(|m| number(m.as_bytes())),
            None,
            c.get(0).map(|m| m.start()),
        ),
        None => (None, None, None),
    }
}

#[must_use]
pub fn parse(name: &str) -> ParsedRelease {
    let p = &*PATTERNS;
    let normalized = name.replace('_', ".");
    let h = normalized.as_bytes();

    let resolution_match = p.resolution.captures(h);
    let resolution_range = resolution_match
        .as_ref()
        .and_then(|c| c.get(0))
        .map(|m| m.range());
    let resolution_end = resolution_range.as_ref().map(|r| r.end);
    let resolution = resolution_match
        .as_ref()
        .and_then(|c| Resolution::from_token(&c.get(1)?.as_bytes().to_ascii_lowercase()));
    let source_match = p.source.find(h);
    let video_codec = token(&p.video_codec, h, b".").and_then(|t| VideoCodec::from_token(&t));
    // Atmos rides on top of TrueHD or DD+, so it is checked before the codec it travels with.
    let audio_codec = if p.atmos.is_match(h) {
        Some(AudioCodec::Atmos)
    } else {
        token(&p.audio_codec, h, b".- \t\n\x0b\x0c\r").and_then(|t| AudioCodec::from_token(&t))
    };
    let hdr = token(&p.hdr, h, b"-. ").and_then(|t| Hdr::from_token(&t));

    let (season, episode, season_start) = season_and_episode(p, h);

    // Where the release details begin. A year inside the title (`Blade.Runner.2049.2017`) comes
    // before the release year, so the release year is the last one before this point.
    let details_start = [
        season_start,
        resolution_range.as_ref().map(|r| r.start),
        source_match.map(|m| m.start()),
    ]
    .into_iter()
    .flatten()
    .min()
    .unwrap_or(h.len());
    // A year at the very start is the title, as in `1917.2019` or `2001.A.Space.Odyssey.1968`.
    let years: Vec<_> = p.year.find_iter(h).filter(|m| m.start() > 0).collect();
    let year_match = years
        .iter()
        .rev()
        .find(|m| m.start() < details_start)
        .or_else(|| years.first());
    let year = year_match.and_then(|m| number(m.as_bytes()));

    // An episode marker at the very start leaves an empty title: a show name can't follow it.
    let title_end = year_match.map_or(details_start, |m| m.start().min(details_start));
    let title = normalized
        .get(..title_end)
        .unwrap_or(&normalized)
        .replace('.', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    let source = source_match
        .and_then(|m| Source::from_token(&normalize_token(m.as_bytes(), b".-")))
        .or_else(|| {
            // After the resolution when there is one, so an episode title such as
            // `Caught.in.the.Web` between the episode marker and the resolution is skipped.
            let from = resolution_end.unwrap_or(title_end);
            token(&p.bare_source, h.get(from..)?, b"").and_then(|t| Source::from_token(&t))
        });

    let release_group = p
        .release_group
        .captures(h)
        .and_then(|c| c.get(1))
        .map(|m| String::from_utf8_lossy(m.as_bytes()).into_owned());
    let release_group_tier = release_group.as_deref().and_then(|group| {
        let tier_source = match source {
            Some(Source::WebDl | Source::WebRip) => TierSource::WebDl,
            Some(Source::Bluray) => TierSource::Bluray,
            Some(Source::Dvd) => TierSource::Dvd,
            Some(Source::Hdtv) | None => TierSource::Any,
        };
        release_group_tier(group, resolution.map(Resolution::as_str), tier_source)
    });

    let mut parsed = ParsedRelease {
        title,
        year,
        season,
        episode,
        resolution,
        source,
        video_codec,
        audio_codec,
        hdr,
        release_group,
        release_group_tier,
        streaming_service: detect_streaming_service(&normalized).map(|s| s.abbreviation.to_owned()),
        is_remux: p.remux.is_match(h),
        proper: p.proper.is_match(h) || h.get(title_end..).is_some_and(|t| p.real.is_match(t)),
        repack: p.repack.is_match(h),
        quality_score: 0,
    };
    parsed.quality_score = quality_score(&parsed);
    parsed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_counts_glued_to_dolby_digital_are_audio() {
        assert_eq!(
            parse("Show.S01E01.WEB-DL.DD5.1.x264-GROUP").audio_codec,
            Some(AudioCodec::Dd)
        );
        assert_eq!(
            parse("Movie.2024.WEB-DL.DDP5.1-GROUP").audio_codec,
            Some(AudioCodec::Ddp)
        );
        assert_eq!(
            parse("Movie.2024.WEB-DL.AAC2.0.H.264-GROUP").audio_codec,
            Some(AudioCodec::Aac)
        );
        assert_eq!(
            parse("Movie.2024.WEB-DL.DD.5.1-GROUP").audio_codec,
            Some(AudioCodec::Dd)
        );
        assert_eq!(parse("Odd.Movie.2024.1080p.BluRay-GROUP").audio_codec, None);
    }

    #[test]
    fn hdr10_plus_before_a_dot_is_hdr10_plus() {
        assert_eq!(
            parse("Movie.2023.2160p.WEB-DL.HDR10+.DDP5.1.HEVC-GROUP").hdr,
            Some(Hdr::Hdr10Plus)
        );
        assert_eq!(
            parse("Movie.2023.2160p.WEB-DL.HDR10+").hdr,
            Some(Hdr::Hdr10Plus)
        );
        assert_eq!(
            parse("Movie.2023.2160p.WEB-DL.HDR10.HEVC-GROUP").hdr,
            Some(Hdr::Hdr10)
        );
    }

    #[test]
    fn dotted_dolby_vision_is_dolby_vision() {
        assert_eq!(
            parse("Movie.2023.2160p.WEB-DL.Dolby.Vision.HEVC-GROUP").hdr,
            Some(Hdr::DolbyVision)
        );
        assert_eq!(
            parse("Movie_2023_2160p_Dolby_Vision_HEVC-GROUP").hdr,
            Some(Hdr::DolbyVision)
        );
    }

    #[test]
    fn plus_services_before_a_dot_are_detected() {
        let service = |name| parse(name).streaming_service;
        assert_eq!(
            service("Movie.2022.1080p.Apple TV+.WEB-DL.x264-GROUP").as_deref(),
            Some("ATVP")
        );
        assert_eq!(
            service("Movie.2022.1080p.Disney+.WEB-DL.x264-GROUP").as_deref(),
            Some("DSNP")
        );
    }

    #[test]
    fn real_in_a_title_is_not_proper() {
        assert!(!parse("The.Real.World.S01E01.480p.HDTV.x264-GROUP").proper);
        assert!(parse("Movie.2023.REAL.1080p.WEB-DL.x264-GROUP").proper);
        assert!(parse("Movie.2023.1080p.Proper.WEB-DL.x264-GROUP").proper);
        assert!(!parse("THE.REAL.WORLD.S01E01.480p.HDTV.x264-GROUP").proper);
        assert!(parse("Movie.2023.real.repack.1080p.WEB-DL.x264-GROUP").proper);
    }

    #[test]
    fn a_year_at_the_start_is_part_of_the_title() {
        let odyssey = parse("2001.A.Space.Odyssey.1968.1080p.BluRay.x264-GROUP");
        assert_eq!(
            (odyssey.title.as_str(), odyssey.year),
            ("2001 A Space Odyssey", Some(1968))
        );
        let war = parse("1917.2019.1080p.BluRay.x264-GROUP");
        assert_eq!((war.title.as_str(), war.year), ("1917", Some(2019)));
        let alone = parse("2012.1080p.BluRay.x264-GROUP");
        assert_eq!((alone.title.as_str(), alone.year), ("2012", None));
    }

    #[test]
    fn an_episode_marker_at_the_start_leaves_no_title() {
        let parsed = parse("S01E01.720p.HDTV.x264-GROUP");
        assert_eq!(
            (parsed.title.as_str(), parsed.season, parsed.episode),
            ("", Some(1), Some(1))
        );
    }

    #[test]
    fn a_season_without_an_episode_ends_the_title() {
        let parsed = parse("Show.Name.S02.1080p.BluRay.x264-GROUP");
        assert_eq!(
            (parsed.title.as_str(), parsed.season),
            ("Show Name", Some(2))
        );
    }

    #[test]
    fn the_year_is_the_last_one_before_the_release_details() {
        let parsed = parse("Blade.Runner.2049.2017.2160p.BluRay.x265-GROUP");
        assert_eq!(
            (parsed.title.as_str(), parsed.year),
            ("Blade Runner 2049", Some(2017))
        );
        let show = parse("Show.2010.S01E01.Flashback.To.1999.720p.HDTV.x264-GROUP");
        assert_eq!((show.title.as_str(), show.year), ("Show", Some(2010)));
    }

    #[test]
    fn bare_dvd_and_web_are_sources() {
        assert_eq!(parse("Movie.2003.DVD.x264-GROUP").source, Some(Source::Dvd));
        assert_eq!(
            parse("Movie.2023.1080p.WEB.H264-GROUP").source,
            Some(Source::WebDl)
        );
        assert_eq!(
            parse("Charlottes.Web.2006.1080p.BluRay.x264-GROUP").source,
            Some(Source::Bluray)
        );
        assert_eq!(parse("Charlottes.Web.2006.1080p.x264-GROUP").source, None);
        assert_eq!(
            parse("Show.S01E05.Caught.in.the.Web.1080p.x264-GROUP").source,
            None
        );
        assert_eq!(
            parse("Movie.2023.1080p.WEB.Rip.x264-GROUP").source,
            Some(Source::WebRip)
        );
    }

    #[test]
    fn release_details_end_the_title_without_a_year() {
        let parsed = parse("Movie.1080p.WEB.H264-GROUP");
        assert_eq!(
            (parsed.title.as_str(), parsed.source),
            ("Movie", Some(Source::WebDl))
        );
        assert_eq!(parse("Movie.BluRay.x264-GROUP").title, "Movie");
    }

    #[test]
    fn three_digit_seasons_are_seasons() {
        let parsed = parse("Show.S100E01.720p.HDTV.x264-GROUP");
        assert_eq!(
            (parsed.title.as_str(), parsed.season, parsed.episode),
            ("Show", Some(100), Some(1))
        );
    }

    #[test]
    fn non_ascii_letters_are_not_word_characters() {
        assert_eq!(parse("Caf\u{e9}2021.1080p").year, Some(2021));
    }
}
