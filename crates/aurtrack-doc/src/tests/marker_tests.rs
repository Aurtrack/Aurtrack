use aurtrack_core::{MarkerId, Tick};

use super::BoxError;
use crate::{Marker, Project, validate_project};

#[test]
fn project_markers_sort_roundtrip_and_compat_with_legacy_json() -> Result<(), BoxError> {
    let m1 = Marker::new(MarkerId::new("mrk-chorus")?, "Chorus", Tick(7680)).with_color("teal");
    let m2 = Marker::new(MarkerId::new("mrk-intro")?, "Intro", Tick::ZERO);
    let project = Project::new("Markers").with_marker(m1).with_marker(m2);

    validate_project(&project)?;
    assert_eq!(project.markers.len(), 2);
    assert_eq!(project.markers[0].id.as_str(), "mrk-intro");
    assert_eq!(project.markers[1].id.as_str(), "mrk-chorus");

    let json = serde_json::to_string(&project)?;
    let decoded: Project = serde_json::from_str(&json)?;
    assert_eq!(decoded.markers, project.markers);

    // 旧版无 `markers` 字段的 v1 project.json 必须无缝反序列化为空列表。
    let mut raw: serde_json::Value = serde_json::from_str(&json)?;
    if let Some(obj) = raw.as_object_mut() {
        obj.remove("markers");
    }
    let legacy: Project = serde_json::from_value(raw)?;
    assert_eq!(legacy.markers.len(), 0);
    validate_project(&legacy)?;
    Ok(())
}

#[test]
fn validate_project_rejects_invalid_markers() -> Result<(), BoxError> {
    let dup = Project::new("Dup")
        .with_marker(Marker::new(MarkerId::new("mrk-1")?, "A", Tick::ZERO))
        .with_marker(Marker::new(MarkerId::new("mrk-1")?, "B", Tick(960)));
    assert!(validate_project(&dup).is_err());

    let empty_name =
        Project::new("Empty").with_marker(Marker::new(MarkerId::new("mrk-1")?, "   ", Tick::ZERO));
    assert!(validate_project(&empty_name).is_err());

    let neg_tick =
        Project::new("Neg").with_marker(Marker::new(MarkerId::new("mrk-1")?, "Neg", Tick(-10)));
    assert!(validate_project(&neg_tick).is_err());

    let bad_color = Project::new("Color")
        .with_marker(Marker::new(MarkerId::new("mrk-1")?, "Bad", Tick::ZERO).with_color("#ff0000"));
    assert!(validate_project(&bad_color).is_err());
    Ok(())
}
