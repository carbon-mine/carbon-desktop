// SPDX-License-Identifier: MPL-2.0
//! Installer-relative Home scenery package.
//!
//! The compiled catalog stays authoritative for identity, order, names and
//! attribution. A package beside the executable adds compressed motion and
//! matching posters for those same views, so higher-quality artwork ships as
//! installer resources instead of a rebuilt launcher. Any invalid package is
//! ignored as a whole and the bundled artwork remains the fallback.
use gpui::RenderImage;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::{Arc, OnceLock},
};

pub(super) struct Movie {
    poster: PathBuf,
    motion: PathBuf,
    pub(super) fps: u8,
    pub(super) frames: u32,
}

impl Movie {
    pub(super) fn motion(&self) -> &Path {
        &self.motion
    }
    /// The packaged poster, decoded with the same JPEG path as bundled art.
    pub(super) fn poster(&self) -> Option<Arc<RenderImage>> {
        super::decode(&fs::read(&self.poster).ok()?)
    }
}

pub(super) struct Package {
    views: BTreeMap<String, Movie>,
}

impl Package {
    pub(super) fn view(&self, id: &str) -> Option<&Movie> {
        self.views.get(id)
    }

    fn load(root: &Path) -> Result<Self, String> {
        let manifest = root.join("manifest.json");
        let bytes = fs::read(&manifest)
            .map_err(|error| format!("Cannot read {}: {error}", manifest.display()))?;
        let manifest: Manifest = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Invalid {}: {error}", manifest.display()))?;
        if manifest.version != 1 {
            return Err(format!(
                "Expected a version 1 scenery package, got {}",
                manifest.version
            ));
        }
        if manifest.views.is_empty() {
            return Err("A scenery package needs at least one view".into());
        }
        let mut views = BTreeMap::new();
        for view in manifest.views {
            if super::Landscape::from_id(&view.id).is_none() {
                return Err(format!("Unknown packaged scene {}", view.id));
            }
            if views.contains_key(&view.id) {
                return Err(format!("Duplicate packaged scene {}", view.id));
            }
            if !(1..=60).contains(&view.fps) {
                return Err(format!(
                    "Packaged scene {} needs 1-60 fps, got {}",
                    view.id, view.fps
                ));
            }
            let poster = local_file(root, &view.poster, &[".jpg", ".jpeg"])?;
            if !(1..=3600).contains(&view.frames) {
                return Err(format!(
                    "Packaged scene {} needs 1-3600 frames, got {}",
                    view.id, view.frames
                ));
            }
            let motion = local_file(root, &view.motion, &[".mp4"])?;
            views.insert(
                view.id,
                Movie {
                    poster,
                    motion,
                    fps: view.fps,
                    frames: view.frames,
                },
            );
        }
        Ok(Self { views })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u16,
    views: Vec<View>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct View {
    id: String,
    poster: String,
    motion: String,
    frames: u32,
    fps: u8,
}

fn local_file(root: &Path, name: &str, extensions: &[&str]) -> Result<PathBuf, String> {
    let path = Path::new(name);
    let mut components = path.components();
    let single =
        matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none();
    if !single || name.starts_with('.') {
        return Err(format!("Expected a local scenery file name, got {name}"));
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    if !extension.is_some_and(|extension| {
        extensions
            .iter()
            .any(|accepted| accepted.trim_start_matches('.') == extension)
    }) {
        return Err(format!(
            "Expected one of {} for {name}",
            extensions.join(", ")
        ));
    }
    let full = root.join(path);
    if !fs::symlink_metadata(&full).is_ok_and(|meta| meta.file_type().is_file()) {
        return Err(format!("Missing packaged scenery file {name}"));
    }
    Ok(full)
}

/// Selects the package once per process: an explicit absolute
/// `--scenery-package` directory, otherwise `scenery/` beside the executable.
pub(super) fn discover() -> Option<&'static Package> {
    static PACKAGE: OnceLock<Option<Package>> = OnceLock::new();
    PACKAGE
        .get_or_init(|| {
            let root = root()?;
            match Package::load(&root) {
                Ok(package) => {
                    eprintln!(
                        "Packaged scenery: {} views from {}",
                        package.views.len(),
                        root.display()
                    );
                    Some(package)
                }
                Err(error) => {
                    eprintln!("Ignoring packaged scenery at {}: {error}", root.display());
                    None
                }
            }
        })
        .as_ref()
}

fn root() -> Option<PathBuf> {
    let args: Vec<_> = std::env::args_os().collect();
    if let Some(index) = args.iter().position(|arg| arg == "--scenery-package") {
        let path = PathBuf::from(args.get(index + 1)?);
        return (path.is_absolute() && path.is_dir()).then_some(path);
    }
    let executable = std::env::current_exe().ok()?;
    let directory = executable.parent()?.join("scenery");
    directory.is_dir().then_some(directory)
}

#[cfg(all(test, windows))]
impl Movie {
    pub(super) fn test(poster: PathBuf, motion: PathBuf, frames: u32) -> Self {
        Self {
            poster,
            motion,
            fps: 30,
            frames,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn package(files: &[(&str, &str, &str)]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let mut views = Vec::new();
        for (id, poster, motion) in files {
            fs::write(root.path().join(poster), b"poster").unwrap();
            fs::write(root.path().join(motion), b"motion").unwrap();
            views.push(format!(
                r#"{{"id":"{id}","poster":"{poster}","motion":"{motion}","frames":240,"fps":30}}"#
            ));
        }
        fs::write(
            root.path().join("manifest.json"),
            format!(r#"{{"version":1,"views":[{}]}}"#, views.join(",")),
        )
        .unwrap();
        root
    }

    #[test]
    fn a_valid_package_exposes_its_views() {
        let id = crate::scenery::Landscape::ALL[0].0.id;
        let poster = format!("{id}.jpg");
        let motion = format!("{id}.mp4");
        let root = package(&[(id, &poster, &motion)]);
        let package = Package::load(root.path()).unwrap();
        let movie = package.view(id).unwrap();
        assert_eq!((movie.fps, movie.frames), (30, 240));
        assert!(movie.motion().exists());
    }

    #[test]
    fn unsafe_or_incomplete_packages_are_rejected() {
        let id = crate::scenery::Landscape::ALL[0].0.id;
        let poster = format!("{id}.jpg");
        let motion = format!("{id}.mp4");
        let root = package(&[(id, &poster, &motion)]);
        let manifest = fs::read_to_string(root.path().join("manifest.json")).unwrap();
        let cases = [
            manifest.replace(&poster, &format!("../{poster}")),
            manifest.replace(&poster, &format!("C:/{poster}")),
            manifest.replace(&motion, &format!("{id}.mkv")),
            manifest.replace("\"frames\":240", "\"frames\":0"),
            manifest.replace("\"fps\":30", "\"fps\":61"),
            manifest.replace(id, "unknown-scene"),
            manifest.replace(&format!("\"motion\":\"{motion}\","), ""),
        ];
        for case in cases {
            fs::write(root.path().join("manifest.json"), case).unwrap();
            assert!(Package::load(root.path()).is_err());
        }
        fs::remove_file(root.path().join(&motion)).unwrap();
        fs::write(root.path().join("manifest.json"), manifest).unwrap();
        assert!(Package::load(root.path()).is_err());
    }

    #[test]
    fn duplicate_scenes_are_rejected() {
        let id = crate::scenery::Landscape::ALL[0].0.id;
        let poster = format!("{id}.jpg");
        let motion = format!("{id}.mp4");
        let poster2 = format!("{id}-2.jpg");
        let motion2 = format!("{id}-2.mp4");
        let root = package(&[(id, &poster, &motion), (id, &poster2, &motion2)]);
        assert!(Package::load(root.path()).is_err());
    }

    fn write_manifest(root: &tempfile::TempDir, manifest: &str) {
        fs::write(root.path().join("manifest.json"), manifest).unwrap();
    }

    fn single_view(id: &str, frames: u32, fps: u8) -> String {
        format!(
            r#"{{"version":1,"views":[{{"id":"{id}","poster":"{id}.jpg","motion":"{id}.mp4","frames":{frames},"fps":{fps}}}]}}"#
        )
    }

    fn frame_pack(count: u32, offsets: &[u32], images: &[u8]) -> Vec<u8> {
        let mut bytes = count.to_le_bytes().to_vec();
        for offset in offsets {
            bytes.extend_from_slice(&offset.to_le_bytes());
        }
        bytes.extend_from_slice(images);
        bytes
    }

    #[test]
    fn manifests_require_version_one_and_supported_fields() {
        let id = crate::scenery::Landscape::ALL[0].0.id;
        let poster = format!("{id}.jpg");
        let motion = format!("{id}.mp4");
        let root = package(&[(id, &poster, &motion)]);
        let cases = [
            ("{}".to_string(), "Invalid"),
            (r#"{"version":1}"#.to_string(), "Invalid"),
            (r#"{"version":0,"views":[]}"#.to_string(), "version 1"),
            (r#"{"version":2,"views":[]}"#.to_string(), "version 1"),
            (
                r#"{"version":1,"views":[]}"#.to_string(),
                "at least one view",
            ),
            (
                r#"{"version":1,"views":[],"extra":true}"#.to_string(),
                "Invalid",
            ),
            (
                format!(
                    r#"{{"version":1,"views":[{{"id":"{id}","poster":"{poster}","motion":"{motion}","frames":240,"fps":30,"extra":1}}]}}"#
                ),
                "Invalid",
            ),
            (
                format!(
                    r#"{{"version":1,"views":[{{"id":"{id}","poster":"{poster}","motion":"{motion}","frames":"240","fps":30}}]}}"#
                ),
                "Invalid",
            ),
        ];
        for (manifest, expected) in cases {
            write_manifest(&root, &manifest);
            let error = Package::load(root.path())
                .err()
                .expect("manifest must be rejected");
            assert!(error.contains(expected), "{manifest}: {error}");
        }
    }

    #[test]
    fn scene_rate_and_frame_bounds_are_inclusive() {
        let id = crate::scenery::Landscape::ALL[0].0.id;
        let poster = format!("{id}.jpg");
        let motion = format!("{id}.mp4");
        let root = package(&[(id, &poster, &motion)]);
        for (frames, fps, expected) in [
            (0u32, 30u8, "1-3600 frames"),
            (3601, 30, "1-3600 frames"),
            (240, 0, "1-60 fps"),
            (240, 61, "1-60 fps"),
        ] {
            write_manifest(&root, &single_view(id, frames, fps));
            let error = Package::load(root.path())
                .err()
                .expect("out-of-range view must be rejected");
            assert!(
                error.contains(expected),
                "frames={frames} fps={fps}: {error}"
            );
        }
        for (frames, fps) in [(1u32, 1u8), (3600, 60)] {
            write_manifest(&root, &single_view(id, frames, fps));
            let package = Package::load(root.path()).expect("inclusive bounds must load");
            let movie = package.view(id).expect("view is present");
            assert_eq!((movie.frames, movie.fps), (frames, fps));
        }
    }

    #[test]
    fn unknown_and_repeated_scene_ids_are_rejected() {
        let id = crate::scenery::Landscape::ALL[0].0.id;
        let poster = format!("{id}.jpg");
        let motion = format!("{id}.mp4");
        let root = package(&[(id, &poster, &motion)]);
        write_manifest(
            &root,
            &format!(
                r#"{{"version":1,"views":[{{"id":"not-a-scene","poster":"{poster}","motion":"{motion}","frames":240,"fps":30}}]}}"#
            ),
        );
        let error = Package::load(root.path())
            .err()
            .expect("unknown scene must be rejected");
        assert!(error.contains("Unknown packaged scene"), "{error}");

        let poster_a = format!("{id}-a.jpg");
        let motion_a = format!("{id}-a.mp4");
        let poster_b = format!("{id}-b.jpg");
        let motion_b = format!("{id}-b.mp4");
        let root = package(&[(id, &poster_a, &motion_a), (id, &poster_b, &motion_b)]);
        let error = Package::load(root.path())
            .err()
            .expect("duplicate scene must be rejected");
        assert!(error.contains("Duplicate packaged scene"), "{error}");
    }

    #[test]
    fn missing_or_malformed_manifests_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        let error = Package::load(root.path())
            .err()
            .expect("missing manifest must be rejected");
        assert!(error.contains("Cannot read"), "{error}");

        for bytes in [&b"{"[..], &b"[]"[..], &[0xffu8, 0xfe, 0xfd][..]] {
            fs::write(root.path().join("manifest.json"), bytes).unwrap();
            let error = Package::load(root.path())
                .err()
                .expect("malformed manifest must be rejected");
            assert!(error.contains("Invalid"), "{bytes:?}: {error}");
        }
    }

    #[test]
    fn packaged_file_names_stay_inside_a_single_local_path() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("scene.jpg"), b"jpeg").unwrap();
        fs::write(root.path().join("SCENE.JPG"), b"jpeg").unwrap();
        fs::write(root.path().join("photo.jpeg"), b"jpeg").unwrap();
        fs::write(root.path().join(".hidden.jpg"), b"jpeg").unwrap();
        fs::write(root.path().join("scene.png"), b"png").unwrap();
        fs::create_dir(root.path().join("folder.jpg")).unwrap();

        assert_eq!(
            local_file(root.path(), "scene.jpg", &[".jpg"]).unwrap(),
            root.path().join("scene.jpg")
        );
        assert_eq!(
            local_file(root.path(), "SCENE.JPG", &[".jpg"]).unwrap(),
            root.path().join("SCENE.JPG")
        );
        assert_eq!(
            local_file(root.path(), "photo.jpeg", &[".jpg", ".jpeg"]).unwrap(),
            root.path().join("photo.jpeg")
        );

        for name in [
            "../outside-scenery.jpg",
            "folder.jpg",
            "folder.jpg/scene.jpg",
            ".hidden.jpg",
            "scene.png",
            "missing.jpg",
            "",
            ".",
            "..",
        ] {
            assert!(
                local_file(root.path(), name, &[".jpg"]).is_err(),
                "{name:?} must be rejected"
            );
        }

        let absolute = root.path().join("scene.jpg");
        let error = local_file(root.path(), absolute.to_str().unwrap(), &[".jpg"])
            .expect_err("absolute path must be rejected");
        assert!(error.contains("local scenery file name"), "{error}");

        let outside = tempfile::tempdir().unwrap();
        let outside_file = outside.path().join("scene.jpg");
        fs::write(&outside_file, b"jpeg").unwrap();
        let escape = format!(
            "../{}/scene.jpg",
            outside.path().file_name().unwrap().to_string_lossy()
        );
        assert!(local_file(root.path(), &escape, &[".jpg"]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_packaged_files_are_rejected() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("real.jpg");
        fs::write(&target, b"jpeg").unwrap();
        symlink(&target, root.path().join("link.jpg")).unwrap();
        assert!(local_file(root.path(), "link.jpg", &[".jpg"]).is_err());
    }

    #[test]
    fn manifest_file_extensions_are_case_insensitive() {
        let id = crate::scenery::Landscape::ALL[0].0.id;
        let poster = format!("{id}.JPG");
        let motion = format!("{id}.MP4");
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join(&poster), b"poster").unwrap();
        fs::write(root.path().join(&motion), b"motion").unwrap();
        write_manifest(
            &root,
            &format!(
                r#"{{"version":1,"views":[{{"id":"{id}","poster":"{poster}","motion":"{motion}","frames":240,"fps":30}}]}}"#
            ),
        );
        assert!(Package::load(root.path()).unwrap().view(id).is_some());
    }

    #[test]
    fn frame_packs_reject_truncated_and_inconsistent_headers() {
        use crate::scenery::Frames;

        assert!(Frames::open(&[]).is_none());
        assert!(Frames::open(&[2, 0]).is_none());
        assert!(Frames::open(&frame_pack(0, &[0], b"x")).is_none());
        assert!(Frames::open(&frame_pack(1, &[0, 1], b"x")).is_none());
        let dense = [0u32; 1026];
        assert!(Frames::open(&frame_pack(1025, &dense, b"")).is_none());
        // A count of two needs a four-word header; this pack stops one word short.
        assert!(Frames::open(&frame_pack(2, &[0, 1], b"ab")).is_none());
        // The first offset must be zero and the last must end the image area.
        assert!(Frames::open(&frame_pack(2, &[1, 1, 2], b"ab")).is_none());
        assert!(Frames::open(&frame_pack(2, &[0, 1, 3], b"ab")).is_none());
    }

    #[test]
    fn frame_packs_accept_the_documented_count_bounds() {
        use crate::scenery::Frames;

        let mut table = vec![0u32; 1025];
        table[1024] = 1;
        let pack = frame_pack(1024, &table, b"x");
        let frames = Frames::open(&pack).expect("1024 frames are accepted");
        assert!(frames.at(0).is_none());
        assert!(frames.at(1024).is_none());

        let pack = frame_pack(2, &[0, 1, 3], b"abc");
        let frames = Frames::open(&pack).expect("a minimal pack is accepted");
        assert_eq!(frames.at(0), Some(&b"a"[..]));
        assert_eq!(frames.at(1), Some(&b"bc"[..]));
        assert!(frames.at(2).is_none());
    }

    #[test]
    fn frame_lookup_rejects_zero_length_reversed_and_out_of_range_offsets() {
        use crate::scenery::Frames;

        let zero_length = frame_pack(2, &[0, 1, 1], b"x");
        let frames = Frames::open(&zero_length).unwrap();
        assert_eq!(frames.at(0), Some(&b"x"[..]));
        assert!(frames.at(1).is_none());
        assert!(frames.at(2).is_none());

        let reversed = frame_pack(2, &[0, 2, 1], b"x");
        let frames = Frames::open(&reversed).expect("the header endpoints are consistent");
        assert!(frames.at(0).is_none());
        assert!(frames.at(1).is_none());

        let out_of_range = frame_pack(2, &[0, 5, 3], b"abc");
        let frames = Frames::open(&out_of_range).expect("the header endpoints are consistent");
        assert!(frames.at(0).is_none());
        assert!(frames.at(1).is_none());
    }
}
