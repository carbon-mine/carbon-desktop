// SPDX-License-Identifier: MPL-2.0
//! Hosted evidence only. Never packaged with the launcher.
use carbon_profiles::{
    create_instance, existing_profile, instance_targets, set_library_mode, LibraryMode, NewProfile,
    VanillaVersion,
};
use std::{env, fs, io, path::PathBuf};
use uuid::Uuid;

fn main() -> Result<(), String> {
    // No configurable input directory. The parent verifies the identities of
    // this fresh scratch tree and passes the same LOCALAPPDATA to both apps.
    let work = env::current_dir().map_err(|_| "Missing scratch directory")?;
    let local = work.join("profile").join("local");
    let runner = PathBuf::from(env::var_os("RUNNER_TEMP").ok_or("Missing runner temp")?);
    if !cfg!(windows)
        || env::var("WITNESS_MODE").as_deref() != Ok("reopen-library")
        || env::var("HOST_ENVIRONMENT").as_deref() != Ok("github-hosted")
        || work.parent() != Some(runner.as_path())
        || !work
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("carbon-preflight-"))
        || env::var_os("LOCALAPPDATA").as_deref() != Some(local.as_os_str())
    {
        return Err("Refusing non-witness location".into());
    }
    let parent = local.join("CarbonDesktopGpui");
    let root = parent.join("library-v1");
    let mut args = env::args().skip(1);
    let operation = args.next().ok_or("Missing operation")?;
    let id: Uuid = args
        .next()
        .ok_or("Missing synthetic identity")?
        .parse()
        .map_err(|_| "Invalid synthetic identity")?;
    if args.next().is_some() || id.get_version_num() != 4 {
        return Err("Unexpected arguments".into());
    }
    let label = id.to_string();
    let tag = &label[..8];
    let name = format!("Reopen {tag}");
    let world = format!("Valley {tag}");
    if operation == "seed" {
        // Exclusive creation, with no reset, overwrite or repair route.
        fs::create_dir(&parent).map_err(|_| "Expected a fresh app directory")?;
        fs::create_dir(&root).map_err(|_| "Expected a fresh library")?;
        let record = NewProfile::new(&name, VanillaVersion::Release1_20_4)
            .with_id(id)
            .with_memory(3072)
            .with_window(1440, 900);
        create_instance(&root, record, |stage| {
            let game = stage.join("game");
            let save = game.join("saves").join(&world);
            let write = || -> io::Result<()> {
                fs::create_dir_all(&save)?;
                fs::write(save.join("level.dat"), b"synthetic world inventory only")?;
                fs::write(game.join("options.txt"), b"music:0.25\n")
            };
            write().map_err(|_| "Could not stage synthetic files".to_owned())
        })?;
        set_library_mode(&root, LibraryMode::Instances)?;
        let targets = instance_targets(&root, id)?;
        if targets.world_issue.is_some()
            || targets.worlds.len() != 1
            || targets.worlds[0].name != world
        {
            return Err("Unexpected initial save inventory".into());
        }
    } else if operation != "verify" {
        return Err("Unknown operation".into());
    }
    // Existing-only lookup never seeds an absent index or recovers a journal.
    let profile = existing_profile(&root, id)?.ok_or("Expected stored profile missing")?;
    if profile.id != id
        || profile.name != name
        || profile.version != VanillaVersion::Release1_20_4
        || profile.memory_mib != 3072
        || (profile.window_width, profile.window_height) != (1440, 900)
        || profile.server_address.is_some()
        || profile.imported_pack.is_some()
    {
        return Err("Stored profile mismatch".into());
    }
    println!("PASS {operation} {id}");
    Ok(())
}
