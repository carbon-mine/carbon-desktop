<!-- SPDX-License-Identifier: MPL-2.0 -->

# README screenshots

The README images come from the real native GPUI launcher, captured on the hosted
Windows runner and published to the same GitHub Pages site as the user
documentation.

## Pipeline

1. `.github/workflows/readme-screenshots.yml` runs on `pull_request` and `push`
   events that touch the workflow, the capture script, or this directory, and on
   a completed `Desktop CI` run for a `main` push. It captures and uploads the
   `readme-screenshots-<sha>` artifact only; it does not write to Pages.
2. The job builds the locked `carbon-desktop-gpui` package for
   `x86_64-pc-windows-msvc` and runs `scripts/capture-readme-screenshots.ps1`.
   The script seeds the deterministic `default` fixture library into a disposable
   root, forces dark appearance, waits for the real `CARBON_LIBRARY_READY`
   marker, drives the window through UI Automation, and hard-fails on blank,
   uniform, duplicate or unstable captures.
3. Published screens:

   | ID | File | View |
   | --- | --- | --- |
   | `library-wide` | `library-wide.png` | wide window, library and selected instance |
   | `library-compact` | `library-compact.png` | compact window, library list |
   | `instance-compact` | `instance-compact.png` | compact window, selected instance |

4. `.github/workflows/docs-site.yml` publishes. It runs after a successful
   `README screenshots` run on `main`, or by manual dispatch with the
   `screenshot_run_id` of an existing capture. It requires the capture to have
   been triggered by a completed `Desktop CI` **push** run for the same commit,
   requires that commit to still be the tip of `main`, downloads the named
   artifact, and verifies its manifest and PNG hashes. It then builds `/docs/`
   from the reviewed contract pin and assembles one Pages artifact containing
   the three PNGs, `manifest.json` and `docs/`. The deploy job re-checks the
   `main` tip immediately before the single non-cancelling Pages deployment.
   A capture failure therefore blocks publication and writes nothing, and a
   moved `main` refuses the deploy. The root layout is unchanged.

## Published layout

The site serves stable URLs directly under
`https://carbon-mine.github.io/carbon-desktop/`:

- `library-wide.png`
- `library-compact.png`
- `instance-compact.png`
- `manifest.json` — schema `carbon-readme-screenshots-public/v1`, naming the
  `commit`, `generatedAt`, `appearance` and each screenshot's `id`, `file`,
  `alt`, `width`, `height`, `bytes` and `sha256`.

At the root, the Pages artifact intentionally contains only those PNG files and
the manifest. The same artifact also carries the built documentation under
`docs/`. There is no root `index.html`, so
`https://carbon-mine.github.io/carbon-desktop/` returns the Pages 404 page: the
root is a stable asset host for the README, not a browsable gallery. The images
and manifest are public and directly addressable, and there is no root HTML
landing page or directory listing. Do not add one.

## Verifying a publish

```sh
gh run list --repo carbon-mine/carbon-desktop --workflow "Documentation site" --limit 3
curl -sS https://carbon-mine.github.io/carbon-desktop/manifest.json
```

The documentation deploy runs `scripts/verify_published_site.py --pin <pin>
--capture <sha>` and fails unless the advertised manifest matches the assembled
artifact. Confirm the manifest `commit` is the captured `origin/main` tip and
that each `sha256` matches the downloaded image:

```sh
curl -sS https://carbon-mine.github.io/carbon-desktop/library-wide.png | sha256sum
```

Rendered README images are served through GitHub's image proxy, which caches per
URL. If a screenshot ever lags behind the manifest, revert that image reference to
its previously bundled screenshot until the next deploy: `library-wide` to
`docs/images/gpui-library.png`, `library-compact` to
`docs/images/gpui-narrow-library.png`, and `instance-compact` to
`docs/images/gpui-narrow-instance.png`. Those older files differ from the
published captures (they predate the Home card change), so they are a
readability fallback rather than a like-for-like replacement. No cache-purge step
is part of the pipeline.

## Adding a screen

Add a `Capture-State` call in `scripts/capture-readme-screenshots.ps1` with a
stable `-Id`, honest `-Alt`, a readiness assertion for the state, and then list
the ID in the workflow's required-ID check and in the table above. Only add
screens that render reliably on the hosted runner.
