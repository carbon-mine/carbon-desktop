<!-- SPDX-License-Identifier: MPL-2.0 -->

# Documentation site operation

> **Status: publication wired; re-pin required before the first deploy.** This
> branch adds the single Pages deployer and moves Pages write permission out of
> the screenshot workflow. Until this branch merges and the pin-only S9 pull
> request names a reviewed `main` commit, the live
> `https://carbon-mine.github.io/carbon-desktop/` root still serves the previous
> screenshot artifact and `/docs/` is not published. The current
> `docs/site-source.json` pin is not reachable from `main`, so a publication
> build fails closed until that re-pin lands.

This runbook covers the published user documentation at
`https://carbon-mine.github.io/carbon-desktop/docs/` and the README screenshots
served from the same Pages site. The design is fixed by
[ADR 0004](adr/0004-user-documentation-site.md) and the
[implementation plan](user-docs-site-plan.md).

## Overview and fixed vocabulary

- **Page** — one authored MDX file under `docs-site/src/content/docs`.
- **Site** — the Astro/Starlight build of those pages, served under
  `/carbon-desktop/docs/`.
- **Root** — `https://carbon-mine.github.io/carbon-desktop/`. It serves exactly
  the three README PNGs and `manifest.json`; it has no `index.html` and returns
  the Pages 404 page.
- **Artifact** — one assembled directory: the three PNGs, `manifest.json` and
  `docs/`. Exactly one workflow (`.github/workflows/docs-site.yml`) uploads it,
  and its `deploy` job performs the only Pages deployment.
- **Channel** — `Current`, and only `Current`. There is no `Stable`, no
  `Nightly`, no version dropdown and no immutable version route.
- **Content pin** — the full 40-hex commit in `docs/site-source.json`
  `channel.commit`. It is the only pin source; no environment variable or
  command-line flag may override it.
- **Captured tip** — the 40-hex commit a README screenshot run captured. The
  publisher passes it as `deployment_revision`.
- **Receipt** — the built `docs/source.json`. A publication receipt names both
  revisions, the channel, the route, the seeded token and font hashes, and the
  capture artifact. A preview receipt makes no revision claim.
- **Preview** — a working-tree build labelled `Unpublished preview`. It carries
  no `revision`, no `deployment_revision` and no `pinned_url`, and it records
  `inputs: working-tree` and `publishable: false`.

## Required checks

- **Documentation site gate** is the intended aggregate branch-protection check.
  It runs after path detection and verification, succeeds for an unrelated pull
  request whose verification was correctly skipped, and fails when a
  documentation pull request's verification fails. Enabling it as a required
  check is a repository-settings change, deliberately outside this pull request.
- Do **not** require **Verify documentation site**: it is skipped for unrelated
  pull requests, and a required skipped check would block them.
- **Desktop CI Gate** remains required and unchanged. Documentation work runs no
  Cargo or Rust job.
- The pull-request `verify` job validates the contract with
  `--check-preview-source`, which checks the shape and working-tree provenance
  without requiring the pinned object. A clean clone of a pull request contains
  only the branch and its base, so the reviewed pin may not be fetched yet.
  `--check-source` and `--require-on-main` remain the strict publication-side
  assertions.

## Sources of truth

| Fact | Source |
| --- | --- |
| Repository, origin, base paths, channel, pin | `docs/site-source.json` |
| Published page set | `docs-site/src/content/docs/**` at the pin |
| Design tokens and fonts | `design-system/inherited/**`, `design-system/fonts.css`, gated by `design-system/verify_seed.py` |
| Social card | `docs-site/public/social/og-docs.png`, template `docs-site/social/social-card.html` |
| Screenshot capture | `readme-screenshots-<sha>` artifact from `README screenshots` |
| Public screenshot manifest | Path-free projection written by `scripts/assemble_pages.py`, public schema `carbon-readme-screenshots-public/v1` |

The pin is written only in `docs/site-source.json`. Publication builds come from
`git archive <pin>`; the working tree is never the source of a published page.
A commit cannot contain its own hash, so the pin names a reviewed commit, not
the commit that contains the pin change.

Pull requests still assert only the contract shape and working-tree provenance,
because a clean pull-request clone may not contain the reviewed pin. The
publication path is strict: `publish` runs `check_site.py --check-source
--require-on-main`, builds from `git archive <pin>` with `--deployment-sha`, and
fails closed unless the pin is reachable from `origin/main`, the published trees
match the captured tip, and the range meets the publication rules below.

## Where the banner pin comes from

Every page renders one channel label (`Current`), one
`data-site-commit="<full pin>"` marker and one
`Pinned to <first 7 of the pin>` link to
`https://github.com/carbon-mine/carbon-desktop/commit/<full pin>`. The value is
the validated contract pin. A preview renders `Unpublished preview`, no commit
marker and no pin link.

## Re-pin procedure

Re-pin when the captured tip differs from the pin in `docs-site/` or
`design-system/`, or after a change to the publication toolchain.

1. Review the site against a green `main` commit. The pin may name the latest
   reviewed `main` commit even when that commit changed no published inputs.
2. Open a pull request that changes only `channel.commit` in
   `docs/site-source.json`. A re-pin commit cannot name itself; the value must be
   an earlier reviewed commit.
3. Confirm `python scripts/check_site.py --check-source` is green on the pull
   request.
4. Merge. The next successful `README screenshots` capture on `main` triggers
   the `Documentation site` publish and deploy.
5. Verify the two revisions separately:
   - the banner and `docs/source.json` `revision` name the reviewed content pin;
   - `manifest.json` `commit` and `docs/source.json` `deployment_revision` name
     the captured main tip.

Product changes and ordinary documentation edits can publish with the existing
content pin. The builder and assembly checker compare the final published
trees (`git diff --quiet <pin> <tip> -- docs-site design-system`), so a fully
reverted content edit can publish too. They inspect each intervening commit
for changes to the tools run from the captured checkout. Changes to
`.github/workflows/docs-site.yml` or to `build_site.py`, `check_site.py`,
`assemble_pages.py`, `generate_social_cards.py` or `verify_published_site.py`
under `scripts/` require a re-pin. An intervening contract change must update
only `channel.commit` to an earlier reachable commit in a pin-only change.

## One-time migration drain

The `publish` job drains retired screenshot deployments before it builds. A
`README screenshots` run created before this migration can still use the old
workflow version, which had a `deploy` job under the
`readme-screenshots-pages` group. That group does not serialize with
`carbon-desktop-pages`, so a late pre-migration deployment could overwrite
`/docs/`.

Before building, `publish` lists `README screenshots` runs created before
`DOCS_SITE_MIGRATION_CUTOFF` (repository variable, default
`2026-12-10T00:00:00Z`). It cancels queued runs and waits up to five minutes for
in-progress runs. If one is still active, publication fails with zero Pages
writes; re-run it after the run finishes. Set the repository variable to the
migration merge time if that is later than the default. Once no pre-cutoff run
can still be active, the drain is a no-op.

## Manual recovery

Dispatch `Documentation site` with `screenshot_run_id` set to an existing
successful `README screenshots` run. The `publish` and `deploy` jobs apply the
same checks and download the same `readme-screenshots-<sha>` artifact as the
automatic `workflow_run` path:

- the run concluded `success`, was triggered by a completed run
  (`event == workflow_run`), ran on `main`, and has a 40-hex `head_sha`;
- the run is the named `README screenshots` workflow run in this repository;
- the downloaded artifact is named `readme-screenshots-<head_sha>`, and its
  manifest `commit` equals that SHA;
- that SHA is the tip of `main`;
- a successful `Desktop CI` push run for the same SHA predates the capture;
- the contract pin is reachable and the captured range passes the publication rules above.

A dispatch without `screenshot_run_id` runs the preview verification instead.
Automatic recovery is not self-dispatch: the workflow does not dispatch itself.

## Verification checklist

After a deploy, confirm all of the following:

```sh
curl -sS https://carbon-mine.github.io/carbon-desktop/docs/source.json
curl -sS https://carbon-mine.github.io/carbon-desktop/docs/version-index.json
curl -sS https://carbon-mine.github.io/carbon-desktop/manifest.json
curl -sS https://carbon-mine.github.io/carbon-desktop/library-wide.png | sha256sum
curl -sS https://carbon-mine.github.io/carbon-desktop/library-compact.png | sha256sum
curl -sS https://carbon-mine.github.io/carbon-desktop/instance-compact.png | sha256sum
curl -sSI https://carbon-mine.github.io/carbon-desktop/
```

- `docs/source.json` `revision` and the banner commit equal the contract pin.
- `docs/source.json` `deployment_revision` and `manifest.json` `commit` equal the
  captured tip.
- Each PNG hash equals its manifest `sha256`; the manifest has no `executable`
  or `seed` field.
- The root returns 404 and has no `index.html`; `/docs/` is reachable.
- Every README image URL is unchanged.

Native browser checks (keyboard, focus, reduced motion, forced colours, layout
from 320 px to 3440 px, search) remain `Pending (Not Run)` until they are
performed on the published site. Do not mark them green from a local build.

## Failure modes and recovery

| Symptom | Meaning | Recovery |
| --- | --- | --- |
| `SEED_VERIFY_FAILED` | `design-system/inherited/**` drifted from `source-lock.json` | Restore the seeded files or update the lock in a reviewed design-system change, then rebuild |
| `REPIN_REQUIRED` | The published source trees have changed since the pin | Re-pin to the reviewed main commit |
| `BUILD_TREE_MISMATCH` / `ASSEMBLE_TREE_MISMATCH` | The source trees differ, the range contains a toolchain or invalid contract change, or Git could not verify the range | Inspect the named change or Git error and re-pin once reviewed |
| `PIN_NOT_ON_MAIN` | The contract pin is not reachable from `origin/main` (the pre-re-pin state) | Land the pin-only re-pin pull request, then re-run publication |
| `ASSEMBLE_*` / `CAPTURE_*` | The capture artifact is incomplete, misnamed or changed schema | Re-run `README screenshots` for the same commit, then dispatch publication with the new run id |
| `README screenshots run is 'push'/'success'` | A bare main push captured but is not a Desktop CI `workflow_run` capture | Expected and skipped; the next successful Desktop CI capture publishes |
| `main moved` at deploy | A newer commit landed between build and deploy | Re-run from the new tip; the old capture is not deployable |
| Failed capture | No artifact, no publication, no Pages write | Fix the capture on `main`; the next successful capture publishes both surfaces |
| Preview banner in a publish | A preview receipt reached the publisher | Reject and rebuild from the pin; previews never publish |
| Root shows an index page | A stray `index.html` reached the artifact | Remove it; the root is asset-only |

Recovery always rebuilds from the same reviewed commit. Never edit a built
artifact by hand and never deploy from a developer workstation.

## Channel policy

Adding `Stable`, `Nightly` or any second channel requires a new ADR, a
`docs/site-source.json` `schema_version` bump, a channel selector and a real
release channel. Until then the site has one channel and one deployment.
