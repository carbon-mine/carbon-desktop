# Release evidence records

This directory holds one release-evidence record per candidate version: `docs/release-evidence/<version>.md`. The rules that require the record are in [Release promotion gates](../release-gates.md).

- Start from [`_template.md`](_template.md). The template is not a candidate record and fails the checker by design.
- Name the record after the candidate version, for example `0.1.0.md`. The `Version` field must match the file name.
- Run `python scripts/check-release-evidence.py docs/release-evidence/<version>.md` while preparing the record, and again before asking for approval.
- A passing record is complete evidence, not approval. The release hold in [Release promotion gates](../release-gates.md#current-release-hold) stays in force until the named release owner records a separate approval in the same file.

The checker validates field presence and shape, target coverage, digest format, named owners, gate vocabulary, and hold/approval consistency. The ordinary record check does not resolve links, verify signatures or read artifact files.

Do not put credentials, tokens, private saves, personal library paths, account identifiers, or unredacted machine names in a record. Records are reviewed as repository content.

## Offline package-entry rehearsal

The build-artifact rows identify the native launchers. To compare a proposed package-manager entry with an installer or archive, the packaging reviewer adds an optional `## Distribution packages` section to the candidate record. Use the same four column names as the build-artifact table. Each row identifies one reviewed final file by the exact target triple and filename. Its SHA-256 covers the complete final file after any signing or stapling. The provenance field references the packaging build that binds that file to the executable, tested commit and version in this record. Multiple package formats can be recorded for the same target with distinct filenames.

| Target | Artifact | SHA-256 | Provenance |
| --- | --- | --- | --- |
| `<existing target triple>` | `<final installer or archive filename>` | `<reviewed final package digest>` | <packaging build or verification record> |

Run the following with the local package and the version, target and checksum transcribed independently from the proposed entry. Map its architecture label to the matching release-record target triple. Keep the existing release evidence separate from the proposed entry so a change to the latter cannot silently supply its own expected hash.

```text
python scripts/check-release-evidence.py <version>.md --package-entry <package-file> <entry-version> <entry-target-triple> <entry-sha256>
```

A match identifies consistent metadata and local bytes. This mode can run with a held release. Package architecture, signing, download location, host ownership and the contents of the installer still require independent qualification. The checker does not parse a provider manifest, inspect or run the package, or grant approval to publish. Records without final-package rows retain their ordinary validation behavior.
