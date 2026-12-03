# 0004 · Publish user documentation as a pinned page under the README screenshots site

The owner asked for a documentation site that teaches the launcher to end users, not a second home for internal contracts. Carbon Desktop already owns the `carbon-mine.github.io/carbon-desktop` GitHub Pages site for README screenshots ([README screenshots](../readme-screenshots/README.md), [`.github/workflows/readme-screenshots.yml`](../../.github/workflows/readme-screenshots.yml)). A pages deployment replaces the whole site, so a separate documentation deployment would erase the screenshots and a screenshot deployment would erase the documentation. This decision was taken on `origin/main` at `74be17f12b146f3b1c0dde0a1a0c3b5b20babba2`.

## Decision

Publish one user-facing documentation site at `/docs/` on the existing Pages site, built from an Astro Starlight project that mirrors the Carbon Panel website tooling. Publish it from a single assembled artifact that also carries the README screenshots, deployed by one workflow under the non-cancelling concurrency group `carbon-desktop-pages`.

The public channel vocabulary is exactly **Current**. `docs/site-source.json` is the single machine-readable build contract and records one channel whose commit is a full 40-hex SHA, never a branch, tag, short SHA or build-time revision. Every publication page carries a banner reading `Pinned to <first seven characters>` whose link is `${repository}/commit/<FULL_SHA>`; a working-tree preview is labelled `Unpublished preview` and makes no pin claim. **Stable** and **Nightly** are deferred until Carbon Desktop has a qualified release channel; the schema leaves room for them but the shipped contract must not name them.

The site is authored in this repository under `docs-site/src/content/docs`. Only that tree is exported into the build. Internal documents - handoff, owner review, discovery, contract drafts, ADRs, CI and release notes - remain unpublished. A page may link to them only through an absolute repository URL (`${repository}/blob/<pin>/...` or `/tree/<pin>/...`), never as a site route; the leak check treats site routes and exported files as candidates and does not reject a permitted repository link.

A `Current` build is produced from the exact pinned commit, not from the working tree: `scripts/build_site.py` exports `docs-site/` and `design-system/` with `git archive <commit>`, so an uncommitted edit cannot leak into a published page. The working-tree mode exists only for an unpublished preview and records that provenance; it makes no pin claim.

Design-system tokens may be published only after `design-system/verify_seed.py` passes. The build aborts if the seeded-file provenance check fails, and the published `source.json` records the SHA-256 of the served token stylesheet so the checker can prove the served bytes are the checked-in seed.

The build output lives only in `.site-build/`, which is git-ignored. No generated HTML, npm tree, or assembled Pages artifact is committed.

## Rationale

**One Pages site, one artifact.** `carbon-mine.github.io/carbon-desktop` already serves three PNGs and `manifest.json` at stable URLs that the README embeds. GitHub Pages has no per-path deployment: the last uploaded artifact becomes the site. Independent deployments would therefore be mutually destructive, and a race between the two workflows would intermittently 404 either the README images or the documentation. Assembling both into one artifact, from one commit, removes the class of bug rather than scheduling around it. The existing workflow captures on pull requests, relevant push/path events, and completed `Desktop CI` workflow runs. Deployment is narrower: it requires a successful `Desktop CI` push on `main`, then re-checks that the commit is still the tip before publishing.

**User audience, not a documentation dump.** Handoff, owner-review, discovery and contract-draft documents are written for maintainers, change on every slice, and describe behaviour that does not exist yet. Publishing them would make unshipped behaviour look shipped and would expose internal decision language to players. A separate content tree makes publication a deliberate authoring act, and the checker can fail if an internal path appears as a site route, an `href`/`src` target or an exported file, while an absolute repository link to an internal document is allowed.

**Current, pinned to a full commit.** The launcher has no signed release, no stable channel and no nightly channel; `docs/release-gates.md` keeps publication separately gated. Claiming Stable or Nightly today would be false. A full SHA is required because a short SHA is ambiguous, cannot be linked reliably, and cannot be reconciled with the screenshots manifest, which records the exact captured commit. The receipt keeps the content pin and the captured deployment tip as separate full SHAs so a pin-only merge is not mistaken for a drifted artifact. The banner's commit link gives a reader the precise code that the page describes, which matters while the UI is still moving.

**Starlight because it is already solved.** Carbon Panel's site is a Starlight project with a pinned Node toolchain, an env-driven base path, a commit banner, social metadata, a fail-closed link and social checker, and a sitemap writer. Reusing that shape means one static-site toolchain, a reviewed accessibility story, and checkers that can be ported rather than invented.

## Ports and skips from Carbon Panel

Source references are in `athNdev/carbonpanel` at `fd854df88798ade726be54a0a75fb1dee0e59676`. They are cited as evidence of a working pattern, not as files this repository imports.

| Port | Carbon Panel source | Desktop use |
| --- | --- | --- |
| One assembled artifact, non-cancelling deploy lock | `docs/website-publishing.md`, `.github/workflows/landing.yml` | `carbon-desktop-pages` group; screenshots plus `/docs/` in one Pages artifact |
| Exact-commit build with an env-driven base | `scripts/build_website.py` (`export_snapshot`, `prepare_project`) | `scripts/build_site.py`; export `docs-site/` at the pinned SHA, base `/carbon-desktop/docs/` |
| Machine-readable source contract and derived index | `docs/website-source.json`, `scripts/version_contract.py` | `docs/site-source.json` and a generated `version-index.json`; one channel, no digests |
| Commit banner with a full-SHA pinned link | `docs/carbon-panel/src/components/VersionBanner.astro` | `docs-site/src/components/VersionBanner.astro`; `Pinned to <sha7>` linking `${repository}/commit/<FULL_SHA>` |
| Brand title and home link | `docs/carbon-panel/src/components/SiteTitle.astro` | `docs-site/src/components/SiteTitle.astro`; brand marks from `design-system/inherited/brand/` |
| Social metadata with a real card | `docs/carbon-panel/src/components/SocialHead.astro`, `scripts/generate_social_cards.py` | `docs-site/src/components/SocialHead.astro`, one committed 1200x630 card |
| Fail-closed route, asset, metadata and sitemap checks | `scripts/check_website.py` | `scripts/check_site.py`; stdlib `unittest`, plus anchor and path checks |
| Documentation honesty checker | `internal/docscheck/docscheck.go` | Same intent: the build fails when a cited path or claimed state no longer exists |
| Deterministic sitemap with a fixed `lastmod` | `scripts/build_website.py` (`build_sitemap`) | `lastmod` from the pinned commit date, not the build date |
| Decision vocabulary | `knowledge/decisions/website-docs.md`, `knowledge/decisions/website-docs-rationale.md` | Single artifact, explicit source pin, no self-tracked build SHA |

| Skip | Carbon Panel source | Reason |
| --- | --- | --- |
| Stable/Nightly channels, promotion markers, candidate staging, image digests | `docs/website-source.json`, `scripts/build_website.py` (`apply_promotion`, `candidate_index`), `scripts/check_website.py` (`check_marker`, `check_channels`), `docs/website-publishing.md` | Desktop publishes no OCI images and has no qualified release channel; a promotion transaction would be theatre |
| Duplicate root copy of the version index | `scripts/build_website.py` (`publish_shared_index`) | The site root must stay screenshot-only; the index is published only at `/docs/version-index.json` |
| Generated OpenAPI/schema pages and Buf | `scripts/openapi_version.py`, `docs/carbon-panel/src/content/docs/api.mdx` | Desktop exposes no public API to document |
| Maintained-guide overlays and their integration tests | `docs/maintained-guides.json`, `scripts/maintained_guides.py` | No release-independent operational page exists yet |
| Release-catalog changelog generation | `scripts/changelog_page.py`, `docs/release-history.json` | No release catalog or published releases |
| Homepage Svelte islands, Bun and Playwright demo checks | `web/carbon-panel/demo`, `scripts/manual-review/homepage-demo-check.js` | The marketing homepage is out of scope for a user help site |
| Full design-system guide publication with link rewriting | `scripts/build_website.py` (`publish_design_system`) | Internal design guidance stays internal; only provenance-gated tokens are published |
| Last-successful-artifact rollback gate | `scripts/docs_publication_gate.py` | No promotion transaction; recovery is re-running the workflow from the same commit |
| Em-dash ban in social metadata | `scripts/check_website.py` (`EM_DASH`) | A Carbon Panel copy rule, not a Desktop rule; the Desktop checker enforces secret and personal-data patterns instead |
| Version dropdown | `docs/carbon-panel/src/components/VersionBanner.astro` | One channel means a one-option select is noise; the static `Current` label returns as a select when a second channel exists |

## Consequences

- Publication is coupled to the Windows capture. The assembled artifact needs the screenshot files for the same commit, so a failed or skipped capture blocks a documentation publish. Failing closed is intentional: publishing docs alone would 404 the README images, and publishing last week's images under this week's docs would misstate the build.
- The screenshot workflow must stop deploying before the documentation deploy lands. The change that introduces the single deployer and the change that removes the screenshot deploy job belong in the same pull request. A screenshot run queued before that merge can still deploy under its own `readme-screenshots-pages` group, which does not serialize with `carbon-desktop-pages`, so the first combined deployment waits for or cancels those in-flight runs before publishing; otherwise a late screenshot deployment can erase `/docs/`.
- The site root stays a 404 page with no `index.html`. `README.md` links directly to the PNGs, and `docs/readme-screenshots/README.md` requires the root to hold only images and `manifest.json`. Documentation links therefore start at `/docs/`.
- Node 24.22.1 and npm join CI. The documentation job does not build Rust and does not join the `Desktop CI Gate` matrix. An always-present `gate` check is required on the default branch; it runs after the path-conditional verification, fails when that verification fails, and succeeds with verification skipped only when the path condition says the change is unrelated. A docs-only change never rebuilds six launcher targets, and a Rust-only change never leaves a required check pending.
- The pin goes stale by design. A page is only true for the commit in its banner. Advancing the pin is a reviewed commit that changes `docs/site-source.json`, not a build-time guess, and the pages must be re-read against that commit; a re-pin follows every published-input change and precedes the first deployment. The pin may name the latest reviewed `main` commit, even when that commit changed no published inputs; because a commit cannot contain its own hash, a re-pin commit cannot name itself. The deploy gate refuses any pin whose `docs-site/` or `design-system/` tree differs from the tested commit and inspects the whole intervening commit range so that only pin-only commits follow that pin through the deployment tip. The generated receipt records both revisions: `revision` is the content pin named by the banner, and `deployment_revision` is the captured tip named by the manifest; a pin-only lag makes them differ by design.
- A token seed change forces both `design-system/source-lock.json` and the published token receipt to move together. A stale lock fails the build rather than publishing unverified colours and fonts.
- The contract schema is versioned. Adding Stable or Nightly later changes `schema_version` and the generated index, not the page routes or the banner contract. No immutable version routes are created retroactively.
- Search, sitemap and canonical URLs are scoped to the documentation base, so a Starlight upgrade cannot silently scope them to the site root.
- The site is public forever. Accidental publication of a client ID, a device code, an instance path or a personal screenshot is not retractable by deleting a page; the checker and review checklist are the guard.

## Verification

Local publication-side checks, from a clean checkout with the pinned commit present:

```sh
python design-system/verify_seed.py
python scripts/check_site.py
python scripts/build_site.py --require-on-main
git diff --quiet <pin> origin/main -- docs-site design-system
python scripts/check_site.py --dist .site-build/site/docs
mkdir -p .site-build/serve
ln -s ../site .site-build/serve/carbon-desktop
python -m http.server 18765 --directory .site-build/serve
```

A preview-only pull-request clone may contain only the branch and its base, so
the pinned object can be absent. That clone can still validate the contract
shape and build an unpublished preview:

```sh
python scripts/check_site.py --check-preview-source
python scripts/build_site.py --preview
python scripts/check_site.py --dist .site-build/site/docs --preview
```

The preview receipt records `inputs: working-tree` and `publishable: false` and
makes no revision claim. Strict `--check-source`, `--require-on-main` and the
published-tree diff remain fail-closed on the publication path; preview success
is not evidence for any of them. The preview workflow's path condition does not
publish and grants no Pages permission.

The symlink maps the assembled root to the Pages project path; on Windows use `mklink /J .site-build\serve\carbon-desktop "%CD%\.site-build\site"` instead of `ln -s`. Open `http://localhost:18765/carbon-desktop/docs/`, `http://localhost:18765/carbon-desktop/docs/version-index.json` and `http://localhost:18765/carbon-desktop/library-wide.png`. The `/carbon-desktop/` prefix is required: Astro bases asset URLs and internal links at `/carbon-desktop/docs/`, so serving `.site-build/site/` from the server root makes those URLs 404. A passing local build is not a publication.

Publication is verified only on the deployed site: the workflow run for the merged commit, then `https://carbon-mine.github.io/carbon-desktop/docs/`, `/docs/source.json`, `/docs/version-index.json`, the three screenshot URLs and `manifest.json`. The banner's link must resolve to the full content pin named by `source.json.revision`, and the manifest `commit` must equal `source.json.deployment_revision`, the captured deployment tip; a pin-only lag is accepted only when every intervening commit is pin-only and the two trees match for every published input. After such a merge the banner and `source.json.revision` name the reviewed content commit, while the manifest and `deployment_revision` name the pin-only merge tip; the two revisions are checked separately. Native checks remain pending until the site exists: keyboard traversal, focus visibility, light and dark appearance, forced colours, reduced motion, 320 px through 3440 px widths, and search on the built preview. Every unrun cell stays `Pending (Not Run)` in the plan's acceptance matrix.

The ordered implementation, exact file paths, safety rules and acceptance matrix are in the [user documentation site plan](../user-docs-site-plan.md).
