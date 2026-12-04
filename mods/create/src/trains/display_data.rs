//! Data consumed by Create's train Display Link sources.
//! GlobalTrainDisplayData refreshes every 100 ticks in Create 6.0.10.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Prediction {
    pub train_id: i32,
    pub train_name: String,
    /// -1 means the arrival time is not known; 0 is a present train.
    pub ticks: i32,
    pub schedule_title: String,
    pub destination: String,
}

#[derive(Serialize)]
pub(crate) struct PresentTrain {
    pub id: i32,
    pub name: String,
    pub waiting_status: Option<String>,
}

static PREDICTIONS: LazyLock<Mutex<HashMap<String, Vec<Prediction>>>> =
    LazyLock::new(Mutex::default);

pub(super) fn publish(dimension: &str, predictions: Vec<Prediction>) {
    PREDICTIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(dimension.to_owned(), predictions);
}

fn comparison_time(ticks: i32) -> i32 {
    if ticks < 0 {
        i32::MAX
    } else if ticks < 200 {
        0
    } else {
        ticks
    }
}

fn select<'a>(
    predictions: impl Iterator<Item = &'a Prediction>,
    filter: &str,
    max_lines: usize,
) -> Vec<Prediction> {
    let mut rows: Vec<_> = predictions
        .filter(|row| crate::logistics_address::wildcard(filter, &row.destination))
        .collect();
    rows.sort_by(|a, b| {
        comparison_time(a.ticks)
            .cmp(&comparison_time(b.ticks))
            .then_with(|| a.train_name.encode_utf16().cmp(b.train_name.encode_utf16()))
    });
    rows.into_iter().take(max_lines).cloned().collect()
}

pub(crate) fn prepare(filter: &str, max_lines: usize) -> Vec<Prediction> {
    let predictions = PREDICTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    select(predictions.values().flatten(), filter, max_lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(train_name: &str, ticks: i32, destination: &str) -> Prediction {
        Prediction {
            train_id: 1,
            train_name: train_name.into(),
            ticks,
            schedule_title: "Central".into(),
            destination: destination.into(),
        }
    }

    #[test]
    fn imminent_arrivals_sort_by_name_and_unknowns_sort_last() {
        let rows = [
            row("Unknown", -1, "Depot 2"),
            row("Later", 400, "Depot 1"),
            row("Zulu", 0, "Depot 1"),
            row("Alpha", 199, "Depot 2"),
            row("Other", 0, "Central"),
        ];
        let chosen = select(rows.iter(), "Depot *", 3);
        assert_eq!(
            chosen
                .iter()
                .map(|row| row.train_name.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Zulu", "Later"]
        );
        assert_eq!(select(rows.iter(), "Depot *", 4)[3].ticks, -1);
        assert!(select(rows.iter(), "Missing", 4).is_empty());
        assert!(select(rows.iter(), "*", 0).is_empty());
    }
}
