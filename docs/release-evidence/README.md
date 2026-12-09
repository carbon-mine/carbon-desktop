# Release evidence records

This directory holds one release-evidence record per candidate version: `docs/release-evidence/<version>.md`. The rules that require the record are in [Release promotion gates](../release-gates.md).

- Start from [`_template.md`](_template.md). The template is not a candidate record and fails the checker by design.
- Name the record after the candidate version, for example `0.1.0.md`. The `Version` field must match the file name.
- Run `python scripts/check-release-evidence.py docs/release-evidence/<version>.md` while preparing the record, and again before asking for approval.
- A passing record is complete evidence, not approval. The release hold in [Release promotion gates](../release-gates.md#current-release-hold) stays in force until the named release owner records a separate approval in the same file.

The checker validates field presence and shape, target coverage, digest format, named owners, gate vocabulary, and hold/approval consistency. It does not resolve links, verify signatures, or compare a digest with an artifact; those checks remain the owners' responsibility.

Do not put credentials, tokens, private saves, personal library paths, account identifiers, or unredacted machine names in a record. Records are reviewed as repository content.
