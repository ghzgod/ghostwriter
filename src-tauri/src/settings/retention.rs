//! How long dictations and their recordings are kept.

use serde::{Deserialize, Serialize};
use specta::Type;

const SECS_PER_DAY: i64 = 86_400;

/// One choice covering four ideas: keep the latest N, keep for a span of
/// time, keep everything, or save nothing. Starred entries and transcribed
/// files are exempt from every automatic removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub enum HistoryRetention {
    /// Nothing is saved: no entry and no recording.
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "last_5")]
    Last5,
    #[serde(rename = "last_25")]
    Last25,
    #[serde(rename = "last_100")]
    Last100,
    #[serde(rename = "last_500")]
    Last500,
    #[serde(rename = "day_1")]
    Day1,
    #[serde(rename = "week_1")]
    Week1,
    #[serde(rename = "weeks_2")]
    Weeks2,
    #[serde(rename = "month_1")]
    Month1,
    #[serde(rename = "months_3")]
    Months3,
    #[serde(rename = "year_1")]
    Year1,
    #[serde(rename = "forever")]
    Forever,
}

impl HistoryRetention {
    /// False only for `Off`.
    pub fn saves_dictations(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// How many unstarred dictations survive, for the count-based choices.
    pub fn keep_count(self) -> Option<usize> {
        match self {
            Self::Last5 => Some(5),
            Self::Last25 => Some(25),
            Self::Last100 => Some(100),
            Self::Last500 => Some(500),
            _ => None,
        }
    }

    /// Age in seconds after which an unstarred dictation is removed, for the
    /// time-based choices.
    pub fn max_age_secs(self) -> Option<i64> {
        let days = match self {
            Self::Day1 => 1,
            Self::Week1 => 7,
            Self::Weeks2 => 14,
            Self::Month1 => 30,
            Self::Months3 => 90,
            Self::Year1 => 365,
            _ => return None,
        };
        Some(days * SECS_PER_DAY)
    }

    /// Maps the two older settings (`recording_retention_period` and
    /// `history_limit`) onto one choice without ever keeping less. A count
    /// rounds up to the next step, past 500 it becomes `Forever`, and
    /// `days_3` rounds up to a week. A count of 0 used to delete each entry
    /// at once, which is `Off`. A missing period means "preserve_limit" and a
    /// missing count means 5.
    pub fn from_legacy(period: Option<&str>, limit: Option<u64>) -> Self {
        let by_period = match period.unwrap_or("preserve_limit") {
            "never" => Some(Self::Forever),
            "days3" | "days_3" => Some(Self::Week1),
            "weeks2" | "weeks_2" => Some(Self::Weeks2),
            "months3" | "months_3" => Some(Self::Months3),
            _ => None,
        };
        if let Some(choice) = by_period {
            return choice;
        }
        const STEPS: [(u64, HistoryRetention); 4] = [
            (5, HistoryRetention::Last5),
            (25, HistoryRetention::Last25),
            (100, HistoryRetention::Last100),
            (500, HistoryRetention::Last500),
        ];
        match limit.unwrap_or(5) {
            0 => Self::Off,
            n => STEPS
                .iter()
                .find(|(cap, _)| n <= *cap)
                .map_or(Self::Forever, |(_, choice)| *choice),
        }
    }
}
