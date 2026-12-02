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
    value["loaders"] = json!(["iris"]);
    assert_parse_error(&value, UnknownLoader);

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
