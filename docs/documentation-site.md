<!-- SPDX-License-Identifier: MPL-2.0 -->

# Documentation site operation

> **Status: staged, not published.** This candidate adds the page sources,
> deterministic build and check scripts, and preview-only pull request
> validation. It grants no Pages write permission, adds no deployment hook,
> changes no workflow settings and performs no cutover. The `publish` and
> `deploy` steps described below are the planned follow-up slice and do not run
> from this tree. Until that slice lands, the live
> `https://carbon-mine.github.io/carbon-desktop/` root still serves only the
> three README PNGs and `manifest.json`; `/docs/` is not published.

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
  `docs/`. In the future publication slice, exactly one workflow uploads it and
  exactly one workflow deploys it; this candidate assembles no such artifact.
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
  check is a repository-settings change and is not part of this candidate.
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

On this preview-only branch the pin names the S1 slice commit from the
integration branch. That commit is not yet reachable from `main`, so it is
absent from a clean pull-request clone. Preview validation therefore asserts
the contract shape and working-tree provenance, not the pin. The pinned build,
`--check-source`, `--require-on-main` and the published-tree diff stay closed
until the site merges and a re-pin names a reviewed `main` commit.

## Where the banner pin comes from

Every page renders one channel label (`Current`), one
`data-site-commit="<full pin>"` marker and one
`Pinned to <first 7 of the pin>` link to
`https://github.com/carbon-mine/carbon-desktop/commit/<full pin>`. The value is
the validated contract pin. A preview renders `Unpublished preview`, no commit
marker and no pin link.

## Re-pin procedure

Re-pin after any change to `docs-site/` or `design-system/`, and before the first
deployment of a new pipeline.

1. Review the site against a green `main` commit. The pin may name the latest
   reviewed `main` commit even when that commit changed no published inputs.
2. Open a pull request that changes only `channel.commit` in
   `docs/site-source.json`. A re-pin commit cannot name itself; the value must be
   an earlier reviewed commit.
3. Confirm `python scripts/check_site.py --check-source` is green on the pull
   request.
4. Merge. The next successful `README screenshots` capture publishes.
5. Verify the two revisions separately:
   - the banner and `docs/source.json` `revision` name the reviewed content pin;
   - `manifest.json` `commit` and `docs/source.json` `deployment_revision` name
     the pin-only merge tip.

Do not require all four to name one SHA. They coincide only when no pin-only
merge follows the reviewed commit. The deploy gate checks both the published
trees (`git diff --quiet <pin> <tip> -- docs-site design-system`) and the whole
`<pin>..<tip>` commit range, so only pin-only commits may follow the pin.

## One-time migration drain

This drain belongs to the future publication slice. This candidate keeps the
current `README screenshots` capture-and-deploy workflow unchanged, so there is
nothing to drain yet and no `publish` job performs it.

Before the first combined deployment, no pre-migration `README screenshots` run
may still be queued or in progress. The retired deploy job used the
`readme-screenshots-pages` group, which does not serialize with
`carbon-desktop-pages`, so such a run could overwrite `/docs/`.

`publish` drains those runs before it builds: it lists README screenshots runs
created before `DOCS_SITE_MIGRATION_CUTOFF` (repository variable, default
`2026-12-03T00:00:00Z`), cancels queued ones, and waits up to five minutes for
in-progress ones. If one is still running, publication fails with zero Pages
writes; re-run the workflow after it finishes. Extend the cutoff variable if the
migration lands later than planned.

## Manual recovery

In this candidate, dispatching `Documentation site` runs the preview
verification only; it accepts no `screenshot_run_id` and publishes nothing.

The recovery procedure below belongs to the future publication slice. Dispatch
`Documentation site` with `screenshot_run_id` set to an existing successful
README screenshots run. The publish job applies the same checks and
downloads the same `readme-screenshots-<sha>` artifact as the automatic
`workflow_run` path:

- the run concluded `success`, was triggered by a completed run
  (`event == workflow_run`), ran on `main`, and has a 40-hex `head_sha`;
- that SHA is the tip of `main`;
- a successful `Desktop CI` push run for the same SHA predates the capture;
- the contract pin is reachable and only pin-only commits follow it.

A dispatch without `screenshot_run_id` runs the preview verification instead.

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
| `REPIN_REQUIRED` / `BUILD_TREE_MISMATCH` | A published input changed after the pin | Re-pin to the reviewed commit and re-run from that commit |
| `ASSEMBLE_*` / `CAPTURE_*` | The capture artifact is incomplete, misnamed or changed schema | Re-run `README screenshots` for the same commit, then dispatch publication with the new run id |
| `README screenshots run ... was triggered by 'push'` | A bare main push captured but is not a Desktop CI `workflow_run` capture | Expected; the next successful Desktop CI capture publishes |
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
