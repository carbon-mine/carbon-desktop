use crate::version::{MAX_FILE_BYTES, MAX_VERSION_FILES};
use crate::ExactVersionError::*;
use crate::{
    match_exact_version, parse_exact_version, ExactVersionError, ExactVersionMatch,
    ExactVersionRequest, MAX_VERSION_RESPONSE_BYTES,
};
use carbon_compat::{
    assess_compatibility, CarbonQualification, CompatibilityAssessment, GameVersion, LoaderFamily,
    LoaderSpec, ProviderClaim, RuntimeTarget,
};
use serde_json::{json, Value};

const PROJECT_ID: &str = "P8xYz123";
const VERSION_ID: &str = "V8xYz123";
const SHA1: &str = "1405f71d09f4bb2ddec7ac1b1b86e4dc414a9fcb";
const SHA512: &str = "54e9cbff620dd44b88d61ae04859d808f6d21b5127b061343eb6928604d123d14432d051dd1783f263299e4f2b25a8ea9628967c837e6e10334eb251860bd524";

fn version_value() -> Value {
    json!({
        "id": VERSION_ID,
        "project_id": PROJECT_ID,
        "name": "Synthetic forest",
        "version_number": "1.2.0",
        "version_type": "release",
        "status": "listed",
        "game_versions": ["1.20.1", "1.21.1"],
        "loaders": ["fabric"],
        "files": [{
            "hashes": {
                "sha1": SHA1,
                "sha512": SHA512
            },
            "url": "https://cdn.example.invalid/forest-1.2.0.jar",
            "filename": "forest-1.2.0.jar",
            "primary": true,
            "size": 14,
            "file_type": null
        }],
        "dependencies": []
    })
}

fn encoded(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

fn request() -> ExactVersionRequest {
    ExactVersionRequest::parse(PROJECT_ID, VERSION_ID).unwrap()
}

fn target(game: &str, loader: Option<(&str, &str)>) -> RuntimeTarget {
    RuntimeTarget::new(
        GameVersion::parse(game).unwrap(),
        loader.map(|(family, version)| LoaderSpec::from_provider(family, version).unwrap()),
    )
}

fn assert_parse_error(value: &Value, error: ExactVersionError) {
    assert_eq!(
        parse_exact_version(&encoded(value), &request()).unwrap_err(),
        error
    );
}

#[test]
fn dependency_declarations_preserve_reference_shapes_order_and_conflicts() {
    use crate::DependencyType::*;
    let mut value = version_value();
    value["dependencies"] = json!([
        {"dependency_type":"required","project_id":"Dep00001","version_id":"Pin00001","file_name":"addon.jar","future":123},
        {"dependency_type":"optional","project_id":"Dep00002","version_id":null},
        {"dependency_type":"incompatible","project_id":"Dep00001","version_id":"Pin00001"},
        {"dependency_type":"embedded","version_id":"Pin00003"},
        {"dependency_type":"required","file_name":"雪原 + pack.jar"},
        {"dependency_type":"required","project_id":null,"version_id":null,"file_name":null}
    ]);
    let record = parse_exact_version(&encoded(&value), &request()).unwrap();
    let rows: Vec<_> = record
        .dependencies()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row.relation(),
                row.project_id().map(|id| id.as_str()),
                row.version_id().map(|id| id.as_str()),
                row.display_filename(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                Required,
                Some("Dep00001"),
                Some("Pin00001"),
                Some("addon.jar")
            ),
            (Optional, Some("Dep00002"), None, None),
            (Incompatible, Some("Dep00001"), Some("Pin00001"), None),
            (Embedded, None, Some("Pin00003"), None),
            (Required, None, None, Some("雪原 + pack.jar")),
            (Required, None, None, None),
        ]
    );
}

#[test]
fn absent_and_explicitly_empty_dependencies_stay_distinct_for_callers() {
    let mut value = version_value();
    let record = parse_exact_version(&encoded(&value), &request()).unwrap();
    assert_eq!(record.dependencies(), Some([].as_slice()));

    value.as_object_mut().unwrap().remove("dependencies");
    let bytes = encoded(&value);
    let runtime = target("1.20.1", Some(("fabric", "0.16.10")));
    let result = match_exact_version(&bytes, &request(), &runtime).unwrap();
    assert!(result.is_compatible());
    assert_eq!(result.record().dependencies(), None);
    let extra = crate::match_exact_additional_content(
        &bytes,
        &request(),
        carbon_compat::ContentKind::ResourcePack,
        &runtime,
        carbon_compat::content_target::WorldSelection::Unselected,
        carbon_compat::content_target::ShaderCapability::Missing,
    )
    .unwrap();
    assert!(extra.is_compatible());
    assert_eq!(extra.record().dependencies(), None);
}

#[test]
fn dependency_lists_and_untrusted_values_are_bounded() {
    let mut value = version_value();
    let n = crate::version::MAX_DEPENDENCIES;
    let entry = json!({"dependency_type":"optional","project_id":"Dep00002"});
    value["dependencies"] = vec![entry.clone(); n].into();
    assert_eq!(
        parse_exact_version(&encoded(&value), &request())
            .unwrap()
            .dependencies()
            .unwrap()
            .len(),
        n
    );
    value["dependencies"].as_array_mut().unwrap().push(entry);
    assert_parse_error(&value, TooManyDependencies);
    for bad in [
        Value::Null,
        json!({}),
        json!([{}]),
        json!([{"dependency_type":false}]),
    ] {
        value["dependencies"] = bad;
        assert_parse_error(&value, MalformedResponse);
    }
    for (field, invalid, reason) in [
        ("dependency_type", "suggested", InvalidDependencyType),
        ("project_id", "display-slug", InvalidProjectId),
        ("version_id", "latest", InvalidVersionId),
        ("file_name", "../other.jar", InvalidDependencyFileName),
        ("file_name", "C:other.jar", InvalidDependencyFileName),
        ("file_name", "name\u{202e}.jar", InvalidDependencyFileName),
    ] {
        value["dependencies"] = json!([{"dependency_type":"optional"}]);
        value["dependencies"][0][field] = json!(invalid);
        assert_parse_error(&value, reason);
    }
    value["dependencies"] = json!([{"dependency_type":"required","file_name":"a".repeat(256)}]);
    assert_parse_error(&value, InvalidDependencyFileName);
}

#[test]
fn compatible_older_selection_is_metadata_only() {
    let target = target("1.20.1", Some(("fabric", "0.16.10")));
    let result = match_exact_version(&encoded(&version_value()), &request(), &target).unwrap();
    assert!(result.is_compatible());

    let record = result.record();
    assert_eq!(record.project_id().as_str(), PROJECT_ID);
    assert_eq!(record.version_id().as_str(), VERSION_ID);
    assert_eq!(
        record
            .game_versions()
            .iter()
            .map(GameVersion::as_str)
            .collect::<Vec<_>>(),
        vec!["1.20.1", "1.21.1"]
    );
    assert_eq!(record.loader_families().len(), 1);
    assert_eq!(record.loader_families()[0], LoaderFamily::Fabric);
    assert_eq!(record.primary_file().filename(), "forest-1.2.0.jar");
    assert_eq!(record.primary_file().identity().size(), 14);
    assert_eq!(
        record.primary_file().identity().origin().as_str(),
        "https://cdn.example.invalid/forest-1.2.0.jar"
    );
    assert_eq!(record.primary_file().identity().sha1().as_str(), SHA1);
    assert_eq!(record.primary_file().identity().sha512().as_str(), SHA512);
    assert_eq!(
        record.assessment(&target),
        CompatibilityAssessment::ClaimedOnly
    );
    assert_eq!(
        assess_compatibility(
            &target,
            &ProviderClaim::Declared(record.claim().clone()),
            &CarbonQualification::Unqualified
        ),
        CompatibilityAssessment::ClaimedOnly
    );
}

#[test]
fn wrong_project_or_version_is_rejected() {
    let data = encoded(&version_value());
    let wrong_version = ExactVersionRequest::parse(PROJECT_ID, "A1b2C3d4").unwrap();
    assert_eq!(
        parse_exact_version(&data, &wrong_version).unwrap_err(),
        VersionMismatch
    );
    let wrong_project = ExactVersionRequest::parse("A1b2C3d4", VERSION_ID).unwrap();
    assert_eq!(
        parse_exact_version(&data, &wrong_project).unwrap_err(),
        ProjectMismatch
    );

    let mut value = version_value();
    value["id"] = json!("forest");
    assert_parse_error(&value, InvalidVersionId);

    let mut value = version_value();
    value["project_id"] = json!("sodium");
    assert_parse_error(&value, InvalidProjectId);
}

#[test]
fn request_requires_stable_provider_ids() {
    assert_eq!(
        ExactVersionRequest::parse("sodium", VERSION_ID).unwrap_err(),
        InvalidProjectId
    );
    assert_eq!(
        ExactVersionRequest::parse(PROJECT_ID, "forest").unwrap_err(),
        InvalidVersionId
    );
    assert_eq!(
        ExactVersionRequest::parse("P8xYz12", VERSION_ID).unwrap_err(),
        InvalidProjectId
    );
    assert_eq!(
        ExactVersionRequest::parse(PROJECT_ID, "V8xYz12").unwrap_err(),
        InvalidVersionId
    );
}

#[test]
fn incompatible_targets_are_explicit_and_unqualified() {
    let data = encoded(&version_value());

    let forge = target("1.20.1", Some(("forge", "47.2.0")));
    let result = match_exact_version(&data, &request(), &forge).unwrap();
    assert!(!result.is_compatible());
    assert!(matches!(&result, ExactVersionMatch::Incompatible(_)));
    assert_eq!(
        result.record().assessment(&forge),
        CompatibilityAssessment::Incompatible
    );

    let newer_game = target("1.22.0", Some(("fabric", "0.16.10")));
    assert!(matches!(
        match_exact_version(&data, &request(), &newer_game).unwrap(),
        ExactVersionMatch::Incompatible(_)
    ));

    let vanilla = target("1.20.1", None);
    assert!(matches!(
        match_exact_version(&data, &request(), &vanilla).unwrap(),
        ExactVersionMatch::Incompatible(_)
    ));
}

#[test]
fn unknown_loader_tags_are_preserved_without_qualification() {
    let fabric = target("1.20.1", Some(("fabric", "0.16.10")));
    let vanilla = target("1.20.1", None);

    let mut hybrid = version_value();
    hybrid["loaders"] = json!(["fabric", "iris"]);
    let result = match_exact_version(&encoded(&hybrid), &request(), &fabric).unwrap();
    assert!(result.is_compatible());
    assert_eq!(result.record().loader_families().len(), 1);
    assert_eq!(result.record().loader_families()[0], LoaderFamily::Fabric);
    assert_eq!(
        result
            .record()
            .unknown_loader_tags()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["iris"]
    );
    assert_eq!(
        result.record().assessment(&fabric),
        CompatibilityAssessment::ClaimedOnly
    );
    assert_eq!(
        result.record().assessment(&vanilla),
        CompatibilityAssessment::Incompatible
    );

    let mut unknown_only = version_value();
    unknown_only["loaders"] = json!(["iris", "optifine"]);
    let result = match_exact_version(&encoded(&unknown_only), &request(), &fabric).unwrap();
    assert!(!result.is_compatible());
    assert!(matches!(&result, ExactVersionMatch::Incompatible(_)));
    assert!(result.record().loader_families().is_empty());
    assert_eq!(
        result
            .record()
            .unknown_loader_tags()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["iris", "optifine"]
    );
    // A claim that names only unknown tags is not a vanilla claim.
    assert_eq!(
        result.record().assessment(&vanilla),
        CompatibilityAssessment::Incompatible
    );
    assert!(!result.record().assessment(&vanilla).is_qualified());
    assert_eq!(
        result.record().assessment(&fabric),
        CompatibilityAssessment::Incompatible
    );
    assert!(!result.record().assessment(&fabric).is_qualified());
}

#[test]
fn catalog_file_names_use_the_shared_safe_ascii_leaf_policy() {
    for name in ["forest 1.2.0 (1).jar", "mod[client]+linux.txt", "a_b-c.d"] {
        let mut value = version_value();
        value["files"][0]["filename"] = json!(name);
        let record = parse_exact_version(&encoded(&value), &request()).unwrap();
        assert_eq!(record.primary_file().filename(), name);
    }

    for name in [
        "forêt.jar",
        "forest.",
        "forest ",
        "CON.jar",
        "com1",
        "mod/child.jar",
        "mod\\child.jar",
        "forest\u{202e}.jar",
    ] {
        let mut value = version_value();
        value["files"][0]["filename"] = json!(name);
        assert_parse_error(&value, InvalidFileName);
    }

    let mut value = version_value();
    value["files"][0]["filename"] = json!("a".repeat(241));
    assert_parse_error(&value, InvalidFileName);
}

#[test]
fn release_channel_and_moderation_stay_descriptor_data() {
    let target = target("1.20.1", Some(("fabric", "0.16.10")));
    let mut value = version_value();
    value["version_type"] = json!("alpha");
    value["status"] = json!("archived");
    value["featured"] = json!(true);

    let result = match_exact_version(&encoded(&value), &request(), &target).unwrap();
    assert!(result.is_compatible());
    assert_eq!(
        result.record().assessment(&target),
        CompatibilityAssessment::ClaimedOnly
    );
    assert!(!result.record().assessment(&target).is_qualified());
}

#[test]
fn parsed_origins_are_exact_descriptor_data() {
    let record = parse_exact_version(&encoded(&version_value()), &request()).unwrap();
    let origin = record.primary_file().identity().origin();
    assert_eq!(
        origin.as_str(),
        "https://cdn.example.invalid/forest-1.2.0.jar"
    );
    assert_eq!(record.primary_file().identity().origins().len(), 1);
    let target = target("1.20.1", Some(("fabric", "0.16.10")));
    assert_eq!(
        record.assessment(&target),
        CompatibilityAssessment::ClaimedOnly
    );
    assert!(!record.assessment(&target).is_qualified());
}

#[test]
fn only_the_single_primary_file_is_selected() {
    let mut value = version_value();
    let mut secondary = value["files"][0].clone();
    secondary["filename"] = json!("forest-sources.jar");
    secondary["url"] = json!("https://cdn.example.invalid/forest-sources.jar");
    secondary["primary"] = json!(false);
    value["files"].as_array_mut().unwrap().push(secondary);

    let record = parse_exact_version(&encoded(&value), &request()).unwrap();
    assert_eq!(record.files().len(), 2);
    assert_eq!(record.primary_file().filename(), "forest-1.2.0.jar");
}

#[test]
fn malformed_and_excessive_descriptors_fail_closed() {
    assert_eq!(
        parse_exact_version(b"not json", &request()).unwrap_err(),
        MalformedResponse
    );
    assert_eq!(
        parse_exact_version(&vec![b' '; MAX_VERSION_RESPONSE_BYTES + 1], &request()).unwrap_err(),
        ResponseTooLarge
    );

    let mut value = version_value();
    value["files"] = json!([]);
    assert_parse_error(&value, MissingFiles);

    let mut value = version_value();
    let template = value["files"][0].clone();
    let files = (0..=MAX_VERSION_FILES)
        .map(|index| {
            let mut file = template.clone();
            file["filename"] = json!(format!("forest-{index}.jar"));
            file["primary"] = Value::Bool(index == 0);
            file
        })
        .collect::<Vec<_>>();
    value["files"] = files.into();
    assert_parse_error(&value, TooManyFiles);

    let mut value = version_value();
    value["files"][0]["url"] = json!("http://cdn.example.invalid/forest.jar");
    assert_parse_error(&value, InvalidFileUrl);

    let mut value = version_value();
    value["files"][0]["filename"] = json!("../forest.jar");
    assert_parse_error(&value, InvalidFileName);

    let mut value = version_value();
    value["files"][0]["size"] = Value::from(0u64);
    assert_parse_error(&value, InvalidFileSize);

    let mut value = version_value();
    value["files"][0]["size"] = Value::from(MAX_FILE_BYTES + 1);
    assert_parse_error(&value, InvalidFileSize);

    let mut value = version_value();
    value["files"][0]["hashes"]["sha512"] = json!("abcd");
    assert_parse_error(&value, InvalidFileDigest);

    let mut value = version_value();
    value["files"][0]["primary"] = json!(false);
    assert_parse_error(&value, MissingPrimaryFile);

    let mut value = version_value();
    let mut second = value["files"][0].clone();
    second["filename"] = json!("forest-sources.jar");
    value["files"].as_array_mut().unwrap().push(second);
    assert_parse_error(&value, MultiplePrimaryFile);

    let mut value = version_value();
    let mut second = value["files"][0].clone();
    second["filename"] = json!("FOREST-1.2.0.JAR");
    second["primary"] = json!(false);
    value["files"].as_array_mut().unwrap().push(second);
    assert_parse_error(&value, DuplicateFileName);

    let mut value = version_value();
    value["loaders"] = json!([""]);
    assert_parse_error(&value, InvalidLoaderTag);

    let mut value = version_value();
    value["loaders"] = json!([format!("loader-{}", "a".repeat(128))]);
    assert_parse_error(&value, InvalidLoaderTag);

    let mut value = version_value();
    value["loaders"] = json!(["fabric\n"]);
    assert_parse_error(&value, InvalidLoaderTag);

    let mut value = version_value();
    let tags = (0..33)
        .map(|index| format!("unknown-{index}"))
        .collect::<Vec<_>>();
    value["loaders"] = json!(tags);
    assert_parse_error(&value, TooManyLoaders);

    let mut value = version_value();
    value["game_versions"] = json!([]);
    assert_parse_error(&value, MissingGameVersions);

    let mut value = version_value();
    value["game_versions"] = json!([" 1.20.1"]);
    assert_parse_error(&value, InvalidGameVersion);

    let mut value = version_value();
    value["files"][0]["size"] = Value::from(-1i64);
    assert_parse_error(&value, MalformedResponse);

    let mut value = version_value();
    value["files"][0]["size"] = Value::from(MAX_FILE_BYTES);
    let mut second = value["files"][0].clone();
    second["filename"] = json!("forest-sources.jar");
    second["primary"] = json!(false);
    value["files"].as_array_mut().unwrap().push(second);
    assert_parse_error(&value, TotalFileSizeTooLarge);
}
