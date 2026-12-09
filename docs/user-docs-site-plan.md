# User documentation site implementation plan

Status: decision recorded in [ADR 0004](adr/0004-user-documentation-site.md). Slices S1-S7 are merged: the Starlight shell, contract and build script, authored pages, pinned-build path, checker and social-card generator exist, pull requests run the preview validation, and its required-gate setting is not enabled. S8 (assembly and the single deployer) is implemented in this pull request: the `Documentation site` workflow owns the only Pages deployment and `README screenshots` is capture-only. S9 (steady-state re-pin) is pending: the contract pin still names the S1 slice commit, publication fails closed until it lands, and `/docs/` is not published.

Every acceptance row remains `Pending (Not Run)` until a named command, job or native observation actually produced it on a commit. Local Python self-tests are implementation evidence only; they do not satisfy an acceptance row.

## Outcome

A user-facing help site at `https://carbon-mine.github.io/carbon-desktop/docs/` that teaches the launcher: install, create and import instances, prepare and play, accounts, worlds, and troubleshooting. It ships in the same GitHub Pages artifact as the README screenshots, from the same commit, through one non-cancelling deployment. Internal contracts stay unpublished.

## Fixed inputs

| Input | Value |
| --- | --- |
| Documentation route | `/docs/` under the project Pages base `/carbon-desktop/` |
| Astro base | `/carbon-desktop/docs/` |
| Site origin | `https://carbon-mine.github.io` |
| Repository | `https://github.com/carbon-mine/carbon-desktop` |
| Channel | exactly `Current` |
| Pin | full 40-hex commit in `docs/site-source.json` |
| Banner | `Pinned to <sha7>`, linking `${repository}/commit/<FULL_SHA>` |
| Generator | Astro Starlight, mirroring Carbon Panel at `fd854df88798ade726be54a0a75fb1dee0e59676` |
| Node | 24.22.1, npm with a committed lockfile |
| Pages concurrency group | `carbon-desktop-pages`, `cancel-in-progress: false` |
| Build output | `.site-build/` only, git-ignored |

## Source contract: `docs/site-source.json`

One file, one channel, validated fail-closed by `scripts/build_site.py --check-source`.

```json
{
  "schema_version": 1,
  "repository": "https://github.com/carbon-mine/carbon-desktop",
  "channel": {
    "name": "current",
    "display": "Current",
    "commit": "<40 lowercase hex characters>",
    "route": "/docs/"
  },
  "site": {
    "origin": "https://carbon-mine.github.io",
    "base_path": "/carbon-desktop/",
    "docs_base_path": "/carbon-desktop/docs/"
  },
  "sources": {
    "shell": "docs-site",
    "content": "docs-site/src/content/docs",
    "design_tokens": "design-system/inherited/tokens.css",
    "design_fonts": "design-system/fonts.css",
    "design_verifier": "design-system/verify_seed.py"
  }
}
```

Rejected without building: a short, uppercase or non-hex commit; `name` other than `current`; `display` other than `Current`; a route other than `/docs/`; any second channel; a repository or origin that does not match the Pages site; a source path that does not exist at the pin; a `schema_version` other than 1; extra keys at the channel level. The contract is the only place a pin is written. Nothing is read from an environment variable to override the pin.

Generated, never committed:

- `.site-build/work/docs-site/src/generated/version-index.json` - derived from the contract, published as `/docs/version-index.json`.
- `.site-build/work/docs-site/src/generated/design-tokens.json` - parsed from the seeded token stylesheet.
- `.site-build/site/docs/source.json` - build receipt for the checker.

`version-index.json` carries `schema_version`, `repository`, `generated_from` (contract path and SHA-256), `channels.current` and a `versions` array with one entry: channel, display, full commit, route, `default: true`, and the list of page slugs that exist at the pin. `source.json` carries schema `carbon-desktop-docs-source/v1`, `revision` (the full content pin from the contract), `deployment_revision` (the full captured deployment tip, present only on publication builds), channel, route, full `pinned_url`, `build_mode`, the tokens and fonts SHA-256 with `seed_verified`, and the screenshots commit and manifest name; a preview omits both revisions and sets `build_mode: preview`.

## User content tree and page list

Authored content lives only in `docs-site/src/content/docs`. Nothing under `docs/` is exported into the site.

Every page declares `lifecycle` in frontmatter, extended in `docs-site/src/content.config.ts` over `docsSchema()`:

- `shipped` - the behaviour exists and a player can follow the page today.
- `limited` - the behaviour exists with stated bounds that a player will hit.
- `in-development` - not available to players; the page explains the current state and refuses to give instructions that imply it works.

`StatusNotice.astro` renders a labelled callout for `limited` and `in-development`, and the checker requires that callout in the built HTML. `in-development` pages also set `pagefind: false` in frontmatter and emit `<meta name="robots" content="noindex">` through Starlight's `head` frontmatter, so a search result or crawler cannot present unshipped behaviour as help.

| Page file | Route | Lifecycle | Purpose | Evidence anchor on `origin/main` |
| --- | --- | --- | --- | --- |
| `docs-site/src/content/docs/index.mdx` | `/docs/` | shipped | What Carbon Desktop is, current limits, where to start | `README.md` |
| `docs-site/src/content/docs/getting-started/install.mdx` | `/docs/getting-started/install/` | shipped | Supported way to run the launcher; no signed installer is published | `README.md`, `docs/release-gates.md` |
| `docs-site/src/content/docs/getting-started/first-launch.mdx` | `/docs/getting-started/first-launch/` | shipped | First window, normal versus disposable library, appearance | `docs/gpui.md` |
| `docs-site/src/content/docs/instances/create-and-edit.mdx` | `/docs/instances/create-and-edit/` | shipped | Create, edit and clone a vanilla instance; memory and window size | `README.md`, `docs/profiles.md` |
| `docs-site/src/content/docs/instances/library.mdx` | `/docs/instances/library/` | shipped | Search, select, folders and the library layouts | `README.md`, `docs/library-folders.md` |
| `docs-site/src/content/docs/instances/import-modpack.mdx` | `/docs/instances/import-modpack/` | limited | Review an `.mrpack` before creating an instance; archive bounds; unresolved loaders and dependencies | `README.md`, `docs/gpui-parity.md`, `docs/implementation.md` |
| `docs-site/src/content/docs/instances/appearance.mdx` | `/docs/instances/appearance/` | shipped | System, Light and Dark; keyboard navigation; narrow windows | `README.md`, `docs/gpui-accessibility.md` |
| `docs-site/src/content/docs/play/prepare.mdx` | `/docs/play/prepare/` | limited | Review download size, prepare game files and the managed JDK, cancel, verify offline | `README.md`, `docs/gpui-parity.md`, `docs/runtime.md` |
| `docs-site/src/content/docs/play/launch-status.mdx` | `/docs/play/launch-status/` | in-development | Why Play and Join are unavailable at this checkpoint | `docs/play-authorization.md`, `docs/account.md` |
| `docs-site/src/content/docs/accounts/microsoft-sign-in.mdx` | `/docs/accounts/microsoft-sign-in/` | limited | Device-code sign-in, entitlement check, what a build without an approved client ID shows | `docs/account.md` |
| `docs-site/src/content/docs/accounts/manage-accounts.mdx` | `/docs/accounts/manage-accounts/` | limited | Up to 16 profiles, switch, refresh and sign out in the one account dialog | `docs/account.md` |
| `docs-site/src/content/docs/worlds/browse.mdx` | `/docs/worlds/browse/` | shipped | Read-only world inventory, local save targets, labels and conflicts | `docs/instance-launch-targets.md`, `docs/worlds.md` |
| `docs-site/src/content/docs/worlds/transfer.mdx` | `/docs/worlds/transfer/` | in-development | Copy, import and export are contracted but not available | `docs/worlds.md` |
| `docs-site/src/content/docs/multiplayer/join.mdx` | `/docs/multiplayer/join/` | in-development | Saved destinations, bound instances, why Join is unavailable | `docs/multiplayer-join.md`, `docs/instance-launch-targets.md` |
| `docs-site/src/content/docs/troubleshooting/install-and-startup.mdx` | `/docs/troubleshooting/install-and-startup/` | shipped | Prerequisites, graphics and startup failures | `docs/ci.md`, `docs/linux-build.md`, `docs/gpui.md` |
| `docs-site/src/content/docs/troubleshooting/setup-and-downloads.mdx` | `/docs/troubleshooting/setup-and-downloads/` | limited | Retry, offline verification, missing Java, cache misses | `docs/implementation.md`, `docs/runtime.md` |
| `docs-site/src/content/docs/troubleshooting/accounts-and-play.mdx` | `/docs/troubleshooting/accounts-and-play/` | in-development | Play requirements, unconfigured builds, credential store failures | `docs/account.md`, `docs/play-authorization.md` |
| `docs-site/src/content/docs/troubleshooting/report-a-problem.mdx` | `/docs/troubleshooting/report-a-problem/` | shipped | What to collect, what never to paste | `docs/ci.md` |
| `docs-site/src/content/docs/reference/design-tokens.mdx` | `/docs/reference/design-tokens/` | shipped | Published colour, font and control roles, generated from the seeded stylesheet | `design-system/README.md`, `design-system/inherited/tokens.css` |

Claims that must appear, because they are the current truth:

- Play, offline single-player, and online multiplayer are unavailable (`docs/play-authorization.md`). No page may tell a player to launch a world or join a server.
- Sign-in requires a build configured with an approved Microsoft public client ID; a build without one shows the account feature as one neutral unavailable state with no sign-in action (`docs/account.md`).
- `.mrpack` import resolves no remote dependencies and no loaders; it records what is still required (`docs/gpui-parity.md`).
- World browsing is read-only; copy, import and export are not implemented (`docs/worlds.md`).
- No signed installer is published; install means building from source (`README.md`, `docs/release-gates.md`).
- Tauri/Svelte instructions are historical and must not appear as current user guidance (`docs/implementation.md`, `docs/gpui-parity.md`).

## Ordered slices

Each slice is one pull request, merges only on green checks, and updates its Jira item. No slice edits `crates/**`, `Cargo.toml`, `Cargo.lock`, `home.rs`, or any Rust behaviour.

### S0 - Decision (this slice)

Files: `docs/adr/0004-user-documentation-site.md`, `docs/user-docs-site-plan.md`.

Exit: anchors re-verified against `origin/main`; no workflow, source tree or generator added; no publication claimed.

### S1 - Starlight shell and initial source tree

Files:

- `docs-site/package.json`, `docs-site/package-lock.json`, `docs-site/tsconfig.json`
- `docs-site/astro.config.mjs`
- `docs-site/src/content.config.ts`
- `docs-site/src/content/docs/index.mdx` (stub home page with `title`, `description` and `lifecycle: shipped`, replaced by the authored page in S3)
- `docs-site/src/styles/custom.css`
- `docs-site/src/components/SiteTitle.astro`
- `docs-site/src/components/VersionBanner.astro`
- `docs-site/src/components/SocialHead.astro`
- `docs-site/src/components/StatusNotice.astro`
- `docs-site/public/brand-mark-light.svg`
- `docs-site/public/brand-mark-dark.svg`
- `docs-site/public/favicon.png`

Exit: `npm ci` and `npm run build` succeed with `DOCS_BASE_PATH=/carbon-desktop/docs/`, `WEBSITE_BASE_PATH=/carbon-desktop/` and `WEBSITE_ORIGIN=https://carbon-mine.github.io`. The banner renders one `Current` label, one `data-site-commit` element and one pinned link from a synthetic SHA supplied for the smoke build; the contract and the real pin arrive in S2. Asset URLs, canonical URLs and the search base stay inside the docs base. Brand marks are copies of the seeded SVGs, not new artwork. This slice creates the initial `docs-site/` tree, including a tracked file under `docs-site/src/content/docs/`, so every source path named by the contract already exists at its merge commit.

### S2 - Contract and pin validation

Files:

- `docs/site-source.json`
- `scripts/build_site.py` (contract loading, schema validation, `--check-source`, `--print-tip` only)
- `.gitignore` (add `/.site-build/` and `docs-site/src/generated/`)

Exit: `python scripts/build_site.py --check-source` passes for the checked-in contract, which pins the merge commit of S1 - the first commit whose tree contains `docs-site/` - and fails with distinct messages for synthetic short-SHA, wrong-route, wrong-display, second-channel, unknown-key and missing-source-path contracts. The unit tests for those rejections are delivered with the checker in S5; S2 exercises them through `--check-source` so it does not depend on a file it has not created. Because S2 changes no published input, the pin still names the last commit that changed `docs-site/`; see the fixed-point rule in the ADR's Consequences. The S1 pin lives on the slice branch, not on `main`, so a clean pull-request clone may not contain it. That is why preview validation uses `--check-preview-source`; strict `--check-source` remains the publication-side assertion.

### S3 - User content

Files: every page in the table above, under `docs-site/src/content/docs/`, with `index.mdx` replacing the S1 stub.

Exit: every page has `title`, `description` and `lifecycle`; every `limited` and `in-development` page renders `StatusNotice`; `in-development` pages are `noindex` and excluded from Pagefind; no page links to an unpublished internal route; no page describes Tauri as current; every mechanism claim cites a shipped path verified on `origin/main`; every page was read end to end by a reviewer other than the author. S3 changes `docs-site/`, so it invalidates the S2 pin: a pin-only re-pin commit must land after S3 and before the S4 pinned-build check (see the S4 precondition and the S9 runbook). Any later slice that changes published inputs needs the same re-pin before its pinned-build or built-site check; S4 adds the initial social card, so a pin-only re-pin must land after S4 and before the S5 built-site check.

### S4 - Pinned build

Precondition (re-pin): before the pinned-build check, land a pin-only commit that advances the contract `commit` to the S3 merge, the last commit that changed published inputs. `origin/main` then differs from the pin only in `docs/site-source.json`, so step 3 passes. The S2 pin cannot be used as-is because S3 changed `docs-site/`. S4 adds `docs-site/public/social/og-docs.png`, a published input, after that pin; land another pin-only re-pin after the S4 merge and before the S5 built-site check so the exported tree contains the card that S5 requires. The same re-pin is required after any later slice that changes `docs-site/` or `design-system/`, and again before the first deployment (S8, S9).

Files:

- `scripts/build_site.py` (export, generate, build, sitemap, receipt, preview mode)
- `docs-site/src/content/docs/reference/design-tokens.mdx` (imports the generated token JSON)
- `docs-site/social/social-card.html`
- `docs-site/public/social/og-docs.png` (1200x630, initial committed card so S5 metadata and IHDR checks can pass before S6 refinement)

Behaviour:

1. Load and validate the contract.
2. Require the pinned commit to resolve to a commit object (`git rev-parse <commit>^{commit}`) and to be reachable from `origin/main`; `--require-on-main` makes that mandatory.
3. Refuse when `git diff --quiet <pin> origin/main -- docs-site design-system` exits non-zero, with the message that a re-pin is required. A pin may lag only in files that do not affect the published site.
4. Export `docs-site/` and `design-system/` with `git archive <commit>` into `.site-build/work/`; nothing is read from the working tree in pinned mode.
5. Run `python design-system/verify_seed.py` inside the exported tree; abort on any failure.
6. Write the generated version index, token JSON and `source.json` into the export; compute SHA-256 for the token and font stylesheets. The receipt records `revision` from the contract, adds `deployment_revision` only when the publisher supplies the captured deployment SHA, and makes the banner name `revision` rather than the deployment tip.
7. Run `npm ci --no-audit --no-fund` and `npm run build` with the base and origin environment, with telemetry disabled.
8. Copy `dist/` to `.site-build/site/docs/`; write `sitemap.xml` under `docs/` with `lastmod` taken from the pinned commit date, excluding `404.html` and `noindex` pages.
9. `--preview` builds the working tree instead, forces `build_mode: preview`, omits both revisions, labels the banner `Unpublished preview` with no `Pinned to <sha7>` claim, and records `inputs: working-tree` plus `publishable: false` in `source.json`. A preview build can never satisfy the publication check. Preview validation also skips the pin-presence probe: a clean pull-request clone may contain only the branch and its base, so the reviewed pin object can be absent. `--check-preview-source` validates that case explicitly; `--check-source` and the pinned publication build still require the pin.

Exit: two consecutive builds from the same pin produce the same page set, the same `version-index.json` bytes and the same `source.json`. Exported pages contain no working-tree-only edit. Removing the pin, replacing it with `main`, or adding a committed docs change after the pin each fail with a distinct message.

### S5 - Checker

Precondition (re-pin): before the built-site check, land a pin-only commit that advances the contract `commit` to the S4 merge, the last commit that changed published inputs. S4 adds the initial `og-docs.png` after the S4 pinned-build check; without this re-pin the exported site has no social card and the S5 `og:image` checks cannot pass.

File: `scripts/check_site.py`, stdlib only, `unittest.TestCase` classes, runnable as `python scripts/check_site.py`; no pytest and no third-party dependency.

Unit tests build synthetic site trees in temporary directories and must cover at least:

- contract acceptance and every rejection listed in S2;
- index derives from the contract, including the page slug list;
- `source.json` revision, pinned URL and route agree with the contract and the built banner;
- every internal `href` and `src` resolves to a file or directory index under the docs base; a missing file, a path escaping the base, a `//` in a route and a link to a sibling site path all fail;
- every `#fragment` resolves to an `id` on the target page, including a cross-page fragment; a missing anchor fails;
- every page has exactly one `title`, `description`, canonical, `og:type`, `og:site_name`, `og:title`, `og:description`, `og:url`, `og:image` with a cache query, `og:image:type`, `og:image:width`, `og:image:height`, `og:image:alt`, `twitter:card`, `twitter:title`, `twitter:image` and `twitter:image:alt`;
- every content page appears in the built sidebar exactly once and the built page set equals the content file set; an orphan page or a sidebar entry with no page fails;
- the card file named by `og:image` exists, is PNG, and its IHDR is 1200x630, read with `struct` and no imaging library;
- sitemap covers exactly the navigable pages, with valid `lastmod`, no duplicates and no `noindex` page;
- a `404.html` exists and no page outside `/docs/` is produced;
- the banner check branches on `build_mode` in `source.json`: a `preview` build shows `Unpublished preview`, omits `data-site-commit`, and makes no `Pinned to <sha7>` claim; a publication build has exactly one `data-site-commit` with the full 40-hex `revision`, exactly one `Pinned to <sha7>` anchor linking `${repository}/commit/<FULL_SHA>`, and no channel other than `Current`;
- served `tokens.css` and `fonts.css` hashes equal the receipt; a `preview` build is validated against the working-tree inputs that it consumed, with no pinned-blob comparison, and comparison with the blobs at the contract pin is restricted to publication builds;
- leak scan over site routes, internal `href`/`src` targets and exported file paths: reject `docs/handoff`, `docs/owner-review`, `docs/discovery`, `docs/adr`, `docs/critical-review`, `docs/release-gates`, `docs/dev-`, `docs/implementation`, `docs/gpui-parity`, or `.artifacts/`. Scan these three sources separately from absolute repository URLs, so a permitted `${repository}/blob/<pin>/...` or `/tree/<pin>/...` link to an internal document is accepted while the same path as a site route or exported file still fails;
- secret scan: no `ghp_`, `github_pat_`, `Bearer `, `BEGIN PRIVATE KEY`, `client_id=`, `C:\Users\`, `/home/`, `%APPDATA%`, `\AppData\`, device-code shaped strings, UUID-shaped account or instance identifiers paired with a name, or email addresses, outside an allowlist of documentation examples;
- `--assemble-root` mode: the artifact root holds exactly the manifest's PNG files, `manifest.json` and `docs/`; missing, renamed, extra or oversized files fail; `manifest.json.commit` equals `source.json.deployment_revision` (the captured tip), while `source.json.revision` is the content pin named by the banner. The two SHAs may differ only after a pin-only merge whose whole `<revision>..<deployment_revision>` range is verified to contain only pin-only commits, and the build gate must already have proved `git diff --quiet <revision> <deployment_revision> -- docs-site design-system`; identical published trees alone are not sufficient, and the manifest commit is not required to equal the content pin;
- every `in-development` page contains the not-shipped notice and no instructions presented as available.

Exit: `python scripts/check_site.py` passes on the built site, `python scripts/check_site.py --dist .site-build/site/docs` passes on the exported directory, and `python scripts/check_site.py --assemble-root .site-build/pages` passes on a locally assembled artifact. Each negative test fails for its stated reason.

### S6 - Social card

Files:

- `docs-site/social/social-card.html` (present from S4; S6 may refine it)
- `scripts/generate_social_cards.py`
- `docs-site/public/social/og-docs.png` (1200x630, committed, reviewed; present from S4 so S5 can pass, updated deliberately here when the artwork changes)

Exit: every page declares the same absolute PNG with a `?v=` cache token; the committed card passes the IHDR test; the card uses the seeded brand mark and self-hosted fonts and contains no personal data, instance name, path, or unshipped feature claim; `python scripts/generate_social_cards.py --html-only --html-dir .site-build/social-cards` reproduces the template without a browser, and the committed PNG is updated deliberately when its artwork changes.

### S7 - Pull request validation

File: `.github/workflows/docs-site.yml` (a path-detection `paths` job, a path-conditional `verify` job, and an always-present `gate` job that is the required check).

Triggers: `pull_request` on `main` for every pull request, with no workflow-level `paths` filter, plus `workflow_dispatch`. The `paths` job runs on every trigger and exposes the path condition as an output; `verify` depends on `paths` and runs only when the pull request changes `docs-site/**`, `docs/site-source.json`, `scripts/build_site.py`, `scripts/check_site.py`, `design-system/**`, or `.github/workflows/docs-site.yml`. The required `gate` depends on both `paths` and `verify` and runs with `if: always()` so it still reports after a failed or skipped `verify`. It uses the `paths` output to distinguish the cases: with the condition false it succeeds because verification was correctly skipped for an unrelated change; with the condition true it fails unless `verify` succeeded. A path-filtered required workflow never starts for an unrelated pull request, so `gate` - not `verify` - is the required check.

Steps: `paths` evaluates the path condition without building; `verify` uses pinned `actions/checkout`, pinned `actions/setup-node` at 24.22.1, `npm ci --prefix docs-site`, `python scripts/check_site.py --check-preview-source` (contract shape and working-tree provenance; the pin object need not be present in a clean clone), `python scripts/check_site.py --self-test`, `python scripts/build_site.py --preview`, `python scripts/check_site.py --dist .site-build/site/docs --preview`, and artifact upload of the preview for review; `gate` checks `needs.paths.outputs` and `needs.verify.result` and writes a short summary of which case it took. No Pages permission, no deploy, no pin claim.

Exit: the `gate` check is required on the default branch; it succeeds for a Rust-only pull request (verification skipped by the path condition) and for a docs-only pull request whose `verify` succeeded, and it fails when `verify` fails for a docs-only pull request. A docs-only pull request never builds Rust; a preview build is visibly labelled and its `source.json` says `preview`, records `inputs: working-tree`, `publishable: false` and makes no pin claim. The preview workflow exists in this branch, but the repository-settings step that makes `gate` required is not done, so this exit is not yet met.

### S8 - Assembly and the single deployer

Files:

- `.github/workflows/docs-site.yml` (add `publish` and `deploy`)
- `.github/workflows/readme-screenshots.yml` (remove the `deploy` job, its `should_deploy` output and the `pages`/`id-token` permissions; keep capture, PR checks and artifact upload; update the header comment)
- `docs/readme-screenshots/README.md` (state that images are published by the documentation workflow; root layout unchanged)
- `docs/documentation-site.md` (operator runbook: re-pin, recovery, verification)

One deployer, one artifact. In the same pull request: the documentation workflow gains the deploy job and the screenshot workflow stops deploying. Any split leaves a window where a screenshot deployment erases `/docs/`. Removing the job also creates a one-time drain obligation: a `README screenshots` run queued or started before the migration merge can still pass its pre-migration tip check and deploy afterwards under its own `readme-screenshots-pages` concurrency group, which does not serialize with `carbon-desktop-pages`. Before the first combined deployment, list those still-queued or in-progress runs through the API, wait for them to finish or cancel those that have not reached deploy, and only after all of them have finished trigger the first `publish`, so the combined deployment is the last Pages write and overwrites any late screenshot artifact. This one-time quiescence gate does not change the run resolution in step 1 or the run and artifact checks in steps 2-4.

`publish` runs on `workflow_run` completion of a successful protected-main `README screenshots` capture, or on `workflow_dispatch` with an optional `screenshot_run_id` input naming an existing `README screenshots` run (blank runs preview verification). On dispatch, resolve that run through the API first and use it in place of the `workflow_run` trigger for every step below, so manual recovery applies the same checks and downloads the same named artifact.

1. Resolve the triggering run (from the `workflow_run` event, or from `screenshot_run_id` on dispatch) and require conclusion `success`, event `workflow_run`, head branch `main`, and a 40-hex `head_sha`. The deployable main-branch capture is itself triggered by a completed `Desktop CI` run, so the screenshot run's event is `workflow_run`, not `push`; step 3 verifies the originating `Desktop CI` push separately. Reject a missing, failed or wrong-event run.
2. Check out that exact SHA and require it to equal the tip of `origin/main`.
3. Re-verify through the API that the `Desktop CI` run that triggered the screenshot run has event `push`, conclusion `success` and `head_sha` equal to that SHA, matching the screenshot workflow's own gate.
4. Download the artifact named `readme-screenshots-<sha>` from the resolved run with `gh run download`, using `actions: write` (the same job cancels retired queued runs) and a scoped token; reject any manifest whose `commit` is not that SHA, then verify every PNG against the complete public manifest schema (`id`, file, alt, width, height, bytes, sha256). Reject unexpected schema changes unless deliberately versioned.
5. Land the re-pin from S4 and S9 on `main` before the triggering capture run, so the tip check in step 2 still holds and the first deployment is built from a current pin. The contract pin may name the latest reviewed `main` commit even when that commit changed no published inputs. Build the docs from the contract pin, pass the resolved capture SHA as `deployment_revision`, and require `git diff --quiet <pin> <sha> -- docs-site design-system`. If the revisions differ, enumerate every commit in `<pin>..<sha>` and require the range to be pin-only: each intervening commit changes only the `commit` field of `docs/site-source.json` (merge commits judged by their net diff from the first parent). Reject any intervening change to launcher behaviour, `crates/**`, `Cargo.*`, `home.rs`, or any other path even when the two published trees are identical.
6. Assemble `.site-build/pages/`: screenshot PNG files and `manifest.json` at the root, the documentation under `docs/`, nothing else.
7. `python scripts/check_site.py --assemble-root .site-build/pages` and the full docs check.
8. Upload the Pages artifact and deploy with `actions/deploy-pages` in the `github-pages` environment. The job carries `group: carbon-desktop-pages`, `cancel-in-progress: false`.

`deploy` runs only after the one-time migration drain, re-checks the tip of `main` immediately before publishing, then fetches `/docs/`, `/docs/source.json`, `/docs/version-index.json`, the three PNG URLs and `manifest.json`, and fails when the banner commit, `source.json.revision`, `source.json.deployment_revision` and the manifest `commit` disagree with the pin and the captured tip; the manifest may name a pin-only tip ahead of the banner's content pin only when step 5 has verified that the whole intervening range is pin-only and the two published trees match. Every shared artifact, including a future homepage or design-system build, must use the same `carbon-desktop-pages` group; no nested group and no self-dispatch.

Exit: exactly one workflow in the repository declares `pages: write`; the migration drain leaves no in-flight pre-migration screenshot deployment that can overwrite `/docs/`; a screenshot capture failure blocks publication and writes nothing; a moved `main` refuses the deploy; the root still serves the three PNGs and `manifest.json` and still has no `index.html`; `/docs/` is reachable and every README image URL is unchanged.

### S9 - Re-pin and steady state

Files: `docs/site-source.json`, `docs/documentation-site.md`.

Runbook: after reviewing the site against a green `main` commit, open a pull request that changes only the `commit` field to name that reviewed commit, merge it, and let the next successful capture publish. The pin may name the latest reviewed `main` commit, even when that commit changed no published inputs. Re-pin after any later change to `docs-site/` or `design-system/` and before the first deployment, as required in S4 and S8. Verify the two revisions separately: the banner and `source.json.revision` name the reviewed content pin, while the manifest `commit` and `source.json.deployment_revision` name the pin-only merge tip; do not require all four fields to name one SHA. On a publication with no intervening pin-only merge they coincide. Because a commit cannot contain its own hash, a re-pin commit cannot name itself; the pin may still name the latest reviewed `main` commit, and the deploy gate checks both the published-tree diff and the intervening commit range so that only pin-only commits follow that pin through the deployment tip. Add Stable or Nightly only with a new ADR, a contract `schema_version` bump, a channel selector, and a real release channel.

## Safety rules

- Generated output, npm trees and assembled Pages artifacts exist only under `.site-build/`, which is git-ignored. `git status` must stay clean after a build except for the two authored files of the current slice.
- No credentials or personal data: no Microsoft client IDs, tokens, device codes, refresh credentials, account UUIDs, names, instance IDs, personal library paths, screenshots of a personal library, or absolute user paths. Documentation examples use placeholders and synthetic fixtures only.
- Only claim shipped behaviour. Every page carries a lifecycle; `limited` pages state their bounds and `in-development` pages state that the feature is unavailable and are excluded from search and crawlers.
- Internal documents are not published and are not reachable as site routes. Only `docs-site/src/content/docs` is exported; the checker scans site routes, internal `href`/`src` targets and exported files for internal paths, and handles permitted absolute repository links to internal documents as a separate case so they do not fail the build.
- A documentation content change does not alter the screenshot workflow, its manifest schema or the published root layout. The single-deployment change in S8 is the only workflow edit, and it removes a deployment rather than changing what is captured.
- No telemetry, analytics, third-party scripts, remote fonts, or cookies. The site is static HTML, CSS and JS built from this repository.
- Images are synthetic fixtures or deliberately selected, reviewed screenshots; never a personal library, save, account window, or device code.
- Accessibility is part of acceptance: keyboard only, visible focus, reduced motion, forced colours, and 320 px through 3440 px widths.
- A Rust, Cargo or launcher verification claim in the plan or the site must name the check that produced it. This slice runs none.

## Acceptance matrix

Every row is unrun. Replace a cell only with a command, job or native observation that actually ran, on a named commit.

| ID | Gate | Evidence | Result |
| --- | --- | --- | --- |
| A01 | Contract validates; short SHA, wrong route, second channel and unknown keys are rejected | `python scripts/build_site.py --check-source` and `scripts/check_site.py` negative tests | Pending (Not Run) |
| A02 | Pin is reachable from `origin/main` and no published input changed after it | `python scripts/build_site.py --require-on-main`; `git diff --quiet <pin> origin/main -- docs-site design-system` | Pending (Not Run) |
| A03 | Build is reproducible and independent of the working tree | two builds from the same pin compared by page set, `version-index.json` and `source.json` | Pending (Not Run) |
| A04 | Working-tree edits cannot leak into a pinned build | edit a page without committing, rebuild, confirm unchanged output (uncommitted edits do not exercise the diff gate); then in an isolated test repository, or after explicitly advancing the compared remote-tracking ref, commit a published-input change after the pin so the compared ref moves and confirm the `git diff --quiet <pin> <compared-ref> -- docs-site design-system` gate fails | Pending (Not Run) |
| A05 | Preview builds are labelled and never claim a pin | `python scripts/build_site.py --preview` then inspect banner and `source.json` | Pending (Not Run) |
| A06 | Every internal link, asset path and base-prefixed route resolves | `python scripts/check_site.py --dist .site-build/site/docs` | Pending (Not Run) |
| A07 | Every `#fragment`, including cross-page anchors, resolves | checker anchor tests | Pending (Not Run) |
| A08 | No generated page contains an internal documentation path | checker leak scan | Pending (Not Run) |
| A09 | No secret, credential or personal-data pattern is published | checker secret scan and reviewer checklist | Pending (Not Run) |
| A10 | Publication banners show `Current`, one full-SHA marker and `Pinned to <sha7>` linking `/commit/<FULL_SHA>`; previews claim no pin | checker banner tests on every page, branched on `source.json.build_mode` | Pending (Not Run) |
| A11 | Social metadata is complete and the card is an existing 1200x630 PNG with a cache token | checker metadata and IHDR tests | Pending (Not Run) |
| A12 | Sitemap matches navigable pages, excludes `noindex` and 404, and has a pinned-commit `lastmod` | checker sitemap tests | Pending (Not Run) |
| A13 | `limited` and `in-development` pages render their notice; unshipped pages are not indexed or searchable | checker lifecycle tests and built HTML inspection | Pending (Not Run) |
| A14 | Design tokens publish only after `design-system/verify_seed.py` passes; served hashes match the receipt, and publication builds also match the pin while previews match their working-tree inputs | build failure test plus checker hash comparison for both build modes | Pending (Not Run) |
| A15 | PR workflow builds and checks without deploying or claiming a pin; the required `gate` runs after verification, succeeds on a Rust-only PR and fails when `verify` fails | `Documentation site` `paths`, `verify` and `gate` runs on a docs-only, a Rust-only and a deliberately failing docs pull request | Pending (Not Run) |
| A16 | Assembled artifact root holds only the manifest PNGs, `manifest.json` and `docs/` | `python scripts/check_site.py --assemble-root .site-build/pages` | Pending (Not Run) |
| A17 | Manifest commit equals the receipt's `deployment_revision`, and the banner names `revision`; they differ only for an accepted pin-only lag with identical published trees and an all-pin-only commit range | checker assembly comparison plus the pin-to-tip `git diff --quiet` gate and commit-range inspection | Pending (Not Run) |
| A18 | Exactly one workflow holds Pages permission; the shared group is non-cancelling | workflow inspection and a concurrent-run test | Pending (Not Run) |
| A19 | A failed capture blocks publication with zero Pages writes | induce a capture failure on a scratch branch in this repository | Pending (Not Run) |
| A20 | A moved `main` refuses the deploy at the final gate | simulate a newer commit between build and deploy | Pending (Not Run) |
| A21 | README image URLs and `manifest.json` still resolve after the docs deploy | `curl` the three PNGs and the manifest, compare hashes | Pending (Not Run) |
| A22 | Site root still returns 404 and has no `index.html` | `curl -I https://carbon-mine.github.io/carbon-desktop/` | Pending (Not Run) |
| A23 | Keyboard, focus, reduced motion, forced colours, light and dark work in a real browser | native browser walkthrough on the published site | Pending (Not Run) |
| A24 | Layout holds from 320 px to 3440 px, including the banner and sidebar | responsive walkthrough with captures | Pending (Not Run) |
| A25 | Search returns only published, navigable pages under `/docs/` | built preview and published search | Pending (Not Run) |
| A26 | Canonical, `og:url`, sitemap and search URLs stay inside `/carbon-desktop/docs/` | checker plus published metadata inspection | Pending (Not Run) |
| A27 | Re-pin changes only the commit field; banner and `source.json.revision` name the reviewed commit, manifest and `deployment_revision` name the pin-only merge tip | runbook rehearsal on a scratch branch, checking each field separately | Pending (Not Run) |
| A28 | The `gate` check that depends on `verify` is required on the default branch and `Desktop CI Gate` still passes | repository settings review and a full PR run | Pending (Not Run) |
| A29 | No pre-migration screenshot deployment lands after the first combined docs deployment | migration drain rehearsal: queue a `README screenshots` run before the migration merge, confirm it is drained or cancelled before the first `publish`, and verify `/docs/` survives | Pending (Not Run) |

## Verified anchors for this slice

Carbon Desktop, `git show origin/main:<path>` at `74be17f12b146f3b1c0dde0a1a0c3b5b20babba2`:

`AGENTS.md`, `README.md`, `.github/workflows/desktop-ci.yml`, `.github/workflows/readme-screenshots.yml`, `docs/readme-screenshots/README.md`, `docs/adr/0001-desktop-boundaries.md`, `docs/adr/0002-standalone-setup.md`, `docs/adr/0003-vanilla-launch-planning.md`, `docs/implementation.md`, `docs/gpui.md`, `docs/gpui-parity.md`, `docs/gpui-accessibility.md`, `docs/ci.md`, `docs/account.md`, `docs/play-authorization.md`, `docs/dev-account-simulation.md`, `docs/multiplayer-join.md`, `docs/instance-launch-targets.md`, `docs/worlds.md`, `docs/profiles.md`, `docs/runtime.md`, `docs/storage.md`, `docs/release-gates.md`, `docs/vanilla.md`, `docs/library-folders.md`, `docs/linux-build.md`, `docs/windows-private-state.md`, `docs/discovery/README.md`, `docs/handoff.md`, `design-system/README.md`, `design-system/verify_seed.py`, `design-system/source-lock.json`, `design-system/inherited/tokens.css`, `design-system/inherited/brand/mark-dark.svg`, `design-system/inherited/brand/mark-light.svg`, `design-system/landscapes/manifest.json`, `design-system/landscapes/tuscany-villas.jpg`, `scripts/capture-readme-screenshots.ps1`, `docs/images/gpui-home.png`.

Carbon Panel, `git -C <carbonpanel> show origin/main:<path>` at `fd854df88798ade726be54a0a75fb1dee0e59676`:

`docs/website-publishing.md`, `docs/website-source.json`, `docs/maintained-guides.json`, `scripts/build_website.py`, `scripts/check_website.py`, `scripts/version_contract.py`, `scripts/maintained_guides.py`, `scripts/openapi_version.py`, `scripts/generate_social_cards.py`, `docs/carbon-panel/astro.config.mjs`, `docs/carbon-panel/package.json`, `docs/carbon-panel/src/content.config.ts`, `docs/carbon-panel/src/components/VersionBanner.astro`, `docs/carbon-panel/src/components/SiteTitle.astro`, `docs/carbon-panel/src/components/SocialHead.astro`, `docs/carbon-panel/src/styles/custom.css`, `docs/carbon-panel/src/content/docs/api.mdx`, `internal/docscheck/docscheck.go`, `knowledge/decisions/website-docs.md`, `knowledge/decisions/website-docs-rationale.md`, `.github/workflows/landing.yml`, `.github/workflows/docs.yml`, `landing/assets/og.png`, `assets/branding/social-preview.html`.
