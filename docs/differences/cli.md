# cli

- **A file or folder of exactly the given name comes before any pattern.** `1[Pool1]n.raw` is that file. pwiz's POSIX code takes it as a pattern and finds nothing; its Windows build has no `[...]`.
- **Filemasks and output names on non-Windows.** The clone follows pwiz's POSIX code path (case-sensitive glob with `[...]`, `/` separators, `:` is not a drive), so `--outfile a:b*c?.mzXML` gives `a_b_c_.mzML` where the Windows oracle gives `b_c_.mzML`. Cause: the oracle is the Windows build. Asserted in `crates/cli-contract/tests/oracle_contract.rs` (`output_names_match_oracle`).
- **Exit code with 256 or more failed files.** pwiz returns the failed-file count and the OS keeps its low 8 bits, so 256 failures exit 0. The clone clamps the count to 255. Cause: fail-closed policy (a failed batch must not look successful).
