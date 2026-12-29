# Contributing

Open an issue before a larger change. Pull requests go against `main`, or against the branch a
maintainer names.

## Rules

1. **One place per fact.** Vendor bytes are parsed only in that vendor's crate.
2. **Never invent a value.** Unknown is `None`. Wrong or lost spectra data is an error or a warning.
3. **New code needs a user.** No function, option or format without a consumer or a test file.
4. **Imported code is trimmed before it is merged,** with its source, version and licence in `NOTICE`.
5. **Comments say why,** in a few lines at most. No dates and no history: evidence about a dataset
   goes into the test or into `docs/differences/`.
6. **Write a helper on the second copy.** Aim for functions under 100 lines.
7. **Every bug fix has a test that failed before.**
8. **Public API:** removals, renames and changed defaults need the owner's agreement. Published
   versions follow semantic versioning.
9. **msconvert behaviour and library behaviour are separate.** `rawbridge convert` keeps
   ProteoWizard's behaviour. The library is not changed to match one of its quirks.
10. **No work notes in the repository.** Plans and reports live elsewhere.

## Sources

Do not use vendor DLLs, decompiled code, SDK headers or private specifications. Name the public
origin and licence of ported code and of every fixture, and keep existing notices. Never commit
private acquisitions, personal data or access tokens.

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

CI runs these on Linux, macOS and Windows, together with the documentation, licence and packaging
checks. Tests that need public vendor files are skipped when the files are absent. A change to
converted output also needs the comparison with ProteoWizard in [parity/](parity/README.md), and
every remaining difference is listed in [docs/DIFFERENCES.md](docs/DIFFERENCES.md).

User-visible changes go under `[Unreleased]` in `CHANGELOG.md`. Security problems: see `SECURITY.md`
of the crate concerned. Releases: [docs/rawbridge/PUBLISH.md](docs/rawbridge/PUBLISH.md).

By contributing you confirm that you may submit the work under the licence of the crate you change.
