// SPDX-License-Identifier: MPL-2.0
use crate::Library;
use serde::Serialize;
use tauri::{State, WebviewWindow};
use uuid::{Uuid, Version};

#[derive(Serialize)]
struct Row {
    label: String,
    bytes: u64,
}

#[derive(Serialize)]
pub struct Summary {
    rows: Vec<Row>,
    listed: usize,
    incomplete: bool,
}

fn summary(id: Uuid, inventory: carbon_profiles::MediaInventory) -> Summary {
    let matching = inventory
        .entries
        .into_iter()
        .filter(|entry| entry.instance == id);
    let mut rows = Vec::new();
    let mut listed = 0;
    for entry in matching {
        listed += 1;
        if rows.len() < 8 {
            rows.push(Row {
                label: entry.display,
                bytes: entry.bytes,
            });
        }
    }
    Summary {
        rows,
        listed,
        incomplete: inventory.issue.is_some(),
    }
}

#[tauri::command]
pub async fn read_screenshot_summary(
    window: WebviewWindow,
    root: State<'_, Library>,
    profile_id: Uuid,
) -> Result<Summary, String> {
    const ERROR: &str = "Screenshot metadata is unavailable for this instance.";
    if window.label() != "main" || profile_id.get_version() != Some(Version::Random) {
        return Err(ERROR.into());
    }
    let root = root.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        carbon_profiles::screenshot_inventory(&root, profile_id)
            .map(|inventory| summary(profile_id, inventory))
            .map_err(|_| ERROR.to_owned())
    })
    .await
    .map_err(|_| ERROR.to_owned())?
}

#[test]
fn bounded_labels_exclude_other_profiles_and_raw_names() {
    use carbon_profiles::{MediaEntry, MediaInventory, MediaKind};
    let id = Uuid::new_v4();
    let entries = (0..11)
        .map(|n| MediaEntry {
            instance: if n == 0 { Uuid::new_v4() } else { id },
            file: "private.png".into(),
            display: format!("Image {n}"),
            bytes: 123,
            modified_ms: None,
            kind: MediaKind::Screenshot,
        })
        .collect();
    let result = summary(
        id,
        MediaInventory {
            entries,
            issue: Some("private".into()),
        },
    );
    assert_eq!(result.listed, 10);
    assert_eq!(result.rows.len(), 8);
    assert_eq!(result.rows[0].label, "Image 1");
    assert!(result.incomplete);
    assert!(!serde_json::to_string(&result).unwrap().contains("private"));
}
