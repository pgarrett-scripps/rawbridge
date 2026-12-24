# Rules for every agent working on the msconvert clone

Read this, `docs/CLONE-PLAN.md` and your work-unit brief before writing code.

## Target

- **Reference:** ProteoWizard msconvert 3.0.26121, C++ source at commit `ed8dc8ae3592fc6e5372a8eeb8acb2332c5ed35d`.
- **Local source:** a sparse checkout is at `~/.cache/msconvert-rs/pwiz/` (read-only; never modify it).
- **Do not use pwiz master.** It moved to C# in October 2026.
- **Acceptance bar: parity tier A.**
  - Every spectrum and chromatogram must match the oracle semantically: same count, order and native ID; same cvParams and userParams with the same values and units; same arrays within pwiz's own tolerances (relative 1e-6 by default, 1e-2 for Thermo, 1e-5 for Waters).
  - The image's `msdiff` must agree.
  - Byte-exact output is not required, but follow pwiz's structure wherever it costs nothing.
- **Oracle:** Docker image `proteowizard/pwiz-skyline-i-agree-to-the-vendor-licenses:3.0.26121-ed8dc8a`, run as `wine msconvert ...`. Use the parity harness (`parity/`), which caches outputs. Do not run ad-hoc Docker conversions on large files.

## Porting and provenance

- **pwiz code is Apache-2.0.** Port it directly. Every Rust file that ports pwiz logic starts with:
  `// Ported from ProteoWizard <path> at ed8dc8a (Apache-2.0). See NOTICE.`
- **Check each pwiz file's licence header before porting.** Anything not Apache-2.0 must not be ported: for example `ScanFilter.cpp` (LGPL) and `vendor_api/ABI/WiffFile.cpp` (CC BY-NC-ND 3.0: non-commercial, no derivative works), which must not be opened either. Reimplement it from observed behaviour and say so in the header.
- **Never decompile, disassemble or reflect on vendor DLLs or SDKs.** Never open `vendor-archives/*.7z`. Vendor formats come only from the open readers listed in the plan, from black-box study of data files and oracle output, and from the pwiz-authored vendor_api files below.
- **`pwiz_aux/msrc/utility/vendor_api`: pwiz-authored Apache-2.0 files may be ported** (decided by Ty, 2026-12-21).
  - Allowed: files whose licence header names the ProteoWizard authors (or their institutions) and Apache-2.0. Check the header first, as for any pwiz file. Files ported so far: `thermo/RawFileTypes.h` (on main), `Bruker/TimsData.cpp` and `Bruker/TimsData.hpp`. Files without a licence header are not covered.
  - Forbidden: vendor-authored files (vendor copyright, vendor SDK headers or wrappers shipped by the vendor), any file without an Apache-2.0 pwiz header, and all vendor SDKs, DLLs and `.7z` archives. When unsure, do not open it; ask the coordinator.
  - Port at the pinned pwiz commit (ed8dc8a) where the file exists there. Each Rust file that ports one starts with `// Ported from ProteoWizard pwiz_aux/msrc/utility/vendor_api/<path> at <commit> (Apache-2.0). See NOTICE.` and gets a NOTICE entry naming the vendor_api file, the commit and the rawbridge file.
  - pwiz's vendor_api code calls vendor SDKs; port only its logic over data rawbridge decodes itself (tables, heuristics, ids, units). Behaviour that lives inside the SDK stays black-box.
- **Code from other open projects:** record its repository, commit and SPDX licence in `NOTICE` and in the file header. Only MIT, Apache-2.0, BSD-2/3 or equivalent permissive licences are allowed. Ask the coordinator before using anything else.

## Ownership

- **One owner per crate.** The owner is listed in `docs/clone/WORKBOARD.md`. Edit only the crate(s) your unit owns.
- **Shared registries are append-only, one line per entry:** reader registry, filter registry, option table. Add your line; never reorder or rewrite others'.
- **Model, CV and numcodec are frozen** after S0. If you need a change, stop and tell the coordinator exactly what and why. Do not edit them yourself.
- **Never edit another repository.** That includes sage-plus-raw, sage-plus-tdf and pwiz.
  - Reader defects in sage-plus: report to the coordinator with the fixture path and both values.
  - Third-party readers: the coordinator files the upstream issue.

## Machine rules (shared machine)

- **Heavy work goes through the `ajs` scheduler:** `cargo build`, `cargo test`, `cargo clippy` across crates, conversions of real data, Docker oracle runs. Example:

  ```
  ajs submit --cpu 6 --mem 6G -t 30m -T "msc-model tests" -d "unit tests for model crate, gates S0" --meta est=5m -- bash -lc 'cargo test -p rawbridge-msc-model'

  ajs wait <id>; ajs logs <id>
  ```

  The ajs CLI does not put `cargo` on the job's PATH; wrap commands in `bash -lc '...'`. Or use the ajs MCP tools (`run_job`, `submit_job`) with title, description and `meta.est`. Declare honest cpu and mem. Never size thread pools from `nproc`; use `$AJS_CPU`.
- **Scratch:** conversion outputs and other scratch go under `~/.cache/msconvert-rs/` (on /home). Never write under `~/Data`; that disk is 97% full. Delete your scratch when done.
- **Target directories:** each worktree has its own `target/`. Run `cargo clean` in your worktree when your unit is merged or abandoned.

## Code and tests

- **Toolchain:** Rust 1.97, edition 2024, `cargo fmt`, and `cargo clippy -- -D warnings` must pass.
- **Ported unit tests:** port the pwiz `*Test.cpp` cases for what you implement.
- **Parity cells:** add your fixture × flags × format cells to the parity manifest and reach tier A. A cell that cannot reach tier A gets an entry in your area's file `docs/differences/<crate-or-unit>.md` (create it; never edit another area's file) with the measured difference and its cause. The coordinator maintains the index in `docs/DIFFERENCES.md`.
- **Fail closed:** an unsupported mode or input fails with a precise error naming the mode. Never emit output that looks plausible but is unverified.
- **Terminology:** use the field's standard term (PSI-MS CV names), one term per thing.
- **Commits:** small and descriptive; end the message with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- **Branches:** start from `origin/clone/integration` (the integration line until main is updated), work on `clone/<stage>-<unit>`, push the branch, never push to main. The coordinator reviews and merges into `clone/integration`. When told a dependency changed, `git merge origin/clone/integration`.

## Definition of done for a unit

1. Code is in the owned crate(s) only, plus your registry line(s).
2. Ported pwiz tests and your own tests pass (run through ajs).
3. Your parity cells are at tier A, or are documented in DIFFERENCES.md.
4. fmt and clippy are clean, and NOTICE and file headers are updated.
5. A short report to the coordinator: what was done, test and parity results, known gaps.
