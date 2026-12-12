//! Order RFC 3339 receipts against Git and system clocks. The receipt's
//! original string is kept in the packet, including its offset and precision.

use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow};
use jiff::{Timestamp, civil::date, fmt::temporal::Pieces};
use regex::Regex;

// Temporal also allows abbreviated forms, annotations and offsets above
// 23:59. Keep the narrower receipt syntax and let Jiff check the calendar.
static RECEIPT_FORMAT: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^[0-9]{4}-[0-9]{2}-[0-9]{2}[Tt ]",
        r"[0-9]{2}:[0-9]{2}:(?<seconds>[0-9]{2})",
        r"(?:\.[0-9]{1,9}(?<excess>[0-9]+)?)?",
        r"(?:[Zz]|[+-](?:[01][0-9]|2[0-3]):[0-5][0-9])$",
    ))
});

/// Jiff maps second 60 to 59. Keep leap seconds ordered after every
/// fraction of second 59 and before the following minute.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ReceiptTime {
    second: i128,
    leap: bool,
    nanos: i128,
}

impl ReceiptTime {
    fn new(nanos: i128, leap: bool) -> Self {
        const SECOND: i128 = 1_000_000_000;
        Self {
            second: nanos.div_euclid(SECOND),
            leap,
            nanos: nanos.rem_euclid(SECOND),
        }
    }

    pub(super) fn at(time: Timestamp) -> Self {
        Self::new(time.as_nanosecond(), false)
    }

    pub(super) fn next_day(time: Timestamp) -> Self {
        Self::new(
            time.as_nanosecond() + jiff::SignedDuration::from_hours(24).as_nanos(),
            false,
        )
    }
}

pub(super) fn parse_timestamp(raw: &str) -> Result<ReceiptTime> {
    let stamp = raw.trim();
    let captures = RECEIPT_FORMAT
        .as_ref()
        .map_err(|e| anyhow!("invalid receipt format: {e}"))?
        .captures(stamp)
        .with_context(|| format!("not an RFC3339 timestamp: {raw:?}"))?;
    // RFC 3339 has no fraction length limit. Match the previous validator's
    // truncation to nanoseconds, preserving the complete offset.
    let shortened;
    let input = if let Some(excess) = captures.name("excess") {
        shortened = format!("{}{}", &stamp[..excess.start()], &stamp[excess.end()..]);
        shortened.as_str()
    } else {
        stamp
    };
    let pieces = Pieces::parse(input)?;
    let time = pieces.time().context("missing receipt time")?;
    let offset = pieces
        .to_numeric_offset()
        .context("missing receipt offset")?;
    // Compute from the civil date to include late 9999 with any legal
    // offset, even when the UTC instant lies outside Timestamp's range.
    let epoch = date(1970, 1, 1).at(0, 0, 0, 0);
    let local = pieces.date().to_datetime(time).duration_since(epoch);
    let utc = local - jiff::SignedDuration::from_secs(i64::from(offset.seconds()));
    Ok(ReceiptTime::new(
        utc.as_nanos(),
        &captures["seconds"] == "60",
    ))
}
