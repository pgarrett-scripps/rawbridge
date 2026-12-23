"""`parity` command line. Run `parity/parity --help`."""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

from . import config, oracle, runner
from .compare import compare_dirs, compare_file, format_of
from .compare.common import Normaliser
from .fixtures import Manifest, ensure_local, input_sha256, input_size, load_manifest, verify


def _select(manifest: Manifest, args) -> list:
    cells_pat = getattr(args, "cells", None) or getattr(args, "filter_cells", None)
    cells = manifest.cells(fixtures=getattr(args, "fixtures", None), cells=cells_pat)
    cell_file = getattr(args, "cell_file", None)
    if cell_file:
        wanted = [ln.strip() for ln in Path(cell_file).read_text().splitlines() if ln.strip()]
        by_key = {c.key: c for c in manifest.cells()}
        missing = [k for k in wanted if k not in by_key]
        if missing:
            raise SystemExit(f"unknown cells in {cell_file}: {missing[:5]}")
        cells = [by_key[k] for k in wanted]
    return cells


def _add_selection(p: argparse.ArgumentParser) -> None:
    p.add_argument("--fixtures", help="glob(s) over fixture ids, comma-separated")
    p.add_argument(
        "--cells", "--filter-cells", dest="cells", help="glob(s) over cell ids or fixture::cell keys, comma-separated"
    )
    p.add_argument("--cell-file", help="file with one fixture::cell key per line")
    p.add_argument("--manifest", type=Path, default=config.MANIFEST)


def cmd_fixtures(args) -> int:
    m = load_manifest(args.manifest)
    if args.action == "list":
        for f in m.fixtures:
            if args.fixtures and not m.cells(fixtures=args.fixtures):
                continue
            print(f"{f.id:55s} {f.vendor:9s} {f.input_format:11s} {f.size or 0:>12,d}  {','.join(f.cellsets)}")
        return 0
    if args.action == "hash":
        for p in args.paths:
            path = Path(p)
            print(json.dumps({"path": str(path), "sha256": input_sha256(path), "size": input_size(path)}))
        return 0
    bad = 0
    for f in m.fixtures:
        if args.fixtures and f not in [c.fixture for c in m.cells(fixtures=args.fixtures)]:
            continue
        if args.action == "fetch":
            try:
                print(f"{f.id}: {ensure_local(f)}")
            except Exception as exc:  # noqa: BLE001
                bad += 1
                print(f"{f.id}: ERROR {exc}")
        else:
            problems = verify(f, rehash=not args.quick)
            bad += bool(problems)
            print(f"{f.id}: {'ok' if not problems else '; '.join(problems)}")
    return 1 if bad else 0


def cmd_cells(args) -> int:
    m = load_manifest(args.manifest)
    for c in _select(m, args):
        cached = oracle.cached(c)
        state = f"cached exit={cached.exit_code} {','.join(cached.outputs)}" if cached else "not cached"
        print(f"{c.key:80s} {' '.join(c.args):50s} {state}")
    return 0


def cmd_oracle(args) -> int:
    m = load_manifest(args.manifest)
    cells = _select(m, args)
    code = runner.maybe_reexec_under_ajs(
        lambda cell_file, _out: (
            [runner.ENTRY, "oracle", "--cell-file", cell_file, "--jobs", str(args.jobs), "--no-ajs"]
            + (["--force"] if args.force else [])
        ),
        cells,
        "parity oracle",
        "msconvert-rs oracle conversions",
        args.no_ajs,
        jobs=args.jobs,
    )

    if code is not None:
        return code
    results = runner.run_oracle_cells(cells, jobs=args.jobs, force=args.force)
    errors = [r for r in results if "error" in r]
    print(
        f"[parity] oracle: {len(results) - len(errors)} ok, {len(errors)} errors; cache "
        f"{oracle.cache_size_bytes() / 1e9:.2f} GB at {config.ORACLE_CACHE}",
        file=sys.stderr,
    )
    return 1 if errors else 0


def cmd_seed(args) -> int:
    m = load_manifest(args.manifest)
    cells = _select(m, args)
    subs = runner.seed(
        m, cells, chunk_minutes=args.chunk_minutes, chain=not args.no_chain, dry_run=args.dry_run, force=args.force
    )
    for s in subs:
        print(json.dumps(s))
    print(
        f"[parity] {sum(s['cells'] for s in subs)} cells in {len(subs)} chunks"
        + (" (dry run)" if args.dry_run else " submitted"),
        file=sys.stderr,
    )
    return 1 if any("error" in s for s in subs) else 0


def cmd_run(args) -> int:
    m = load_manifest(args.manifest)
    cells = _select(m, args)
    if not cells:
        print("no cells selected", file=sys.stderr)
        return 2

    def build(cell_file: str, out: str) -> list[str]:
        cmd = [
            runner.ENTRY,
            "run",
            "--candidate",
            args.candidate if args.candidate == "docker-oracle" else os.path.abspath(args.candidate),
            "--cell-file",
            cell_file,
            "--out",
            out,
            "--jobs",
            str(args.jobs),
            "--limit",
            str(args.limit),
            "--no-ajs",
        ]
        return cmd + (["--msdiff"] if args.msdiff else []) + (["--keep"] if args.keep else [])

    code = runner.maybe_reexec_under_ajs(
        build, cells, "parity run", "msconvert-rs parity matrix run", args.no_ajs, jobs=args.jobs, merge_out=args.out
    )
    if code is not None:
        return code
    matrix = runner.run_matrix(
        cells, args.candidate, jobs=args.jobs, keep=args.keep, use_msdiff=args.msdiff, limit=args.limit
    )
    md = runner.write_results(matrix, args.out)
    print(f"[parity] {matrix['summary']} -> {runner.resolve_out(args.out)} and {md}", file=sys.stderr)
    return 0 if all(runner.passed(e) for e in matrix["cells"].values()) else 1


def cmd_compare(args) -> int:
    a, b = Path(args.oracle), Path(args.candidate)
    norm = Normaliser(args.mask_prefix or [])
    if a.is_dir():
        res = compare_dirs(a, 0, b, 0, args.precision, norm, limit=args.limit)
    else:
        res = compare_file(args.format or format_of(a.name) or "unknown", a, b, args.precision, norm, limit=args.limit)
    print(json.dumps(res, indent=1, default=str))
    return 0 if res["tier"] in ("A", "B", "C") else 1


def cmd_msdiff(args) -> int:
    res = runner.msdiff_pair(Path(args.a), Path(args.b), args.precision, Normaliser(args.mask_prefix or []))
    print(json.dumps(res, indent=1))
    return 0 if res["equal"] else 1


def cmd_selftest(args) -> int:
    from .selftest import run_selftest

    m = load_manifest(args.manifest)
    cells = _select(m, args)
    res = run_selftest(cells, use_msdiff=args.msdiff, perturb=args.perturb_cells)
    out = args.out or config.RESULTS_DIR / "selftest.json"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(res, indent=1, default=str) + "\n")
    print(json.dumps(res["summary"], indent=1))
    bad_ovo = [k for k, t in res["oracle_vs_oracle"].items() if t != "C"]
    return 1 if bad_ovo or res["summary"]["perturbation_unexpected"] else 0


def cmd_report_differences(args) -> int:
    from .report import report_differences

    return report_differences(args.matrix, args.out, args.label)


def cmd_cache(args) -> int:
    print(f"{config.ORACLE_CACHE}: {oracle.cache_size_bytes() / 1e9:.3f} GB")
    if args.orphans or args.prune:
        m = load_manifest(args.manifest)
        wanted = set()
        for c in m.cells():
            if c.fixture.sha256:
                wanted.update(oracle.cache_dirs(c, c.fixture.sha256))
        for top in sorted(config.ORACLE_CACHE.glob("*/*")):
            if "." in top.name:  # <hash>.<random>: a conversion in progress (or killed); never pruned here
                print(f"in progress or interrupted: {top}")
                continue
            if top not in wanted:
                print(f"orphan: {top}")
                if args.prune:
                    oracle.rmtree_any(top)
    return 0


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="parity", description=__doc__)
    sub = p.add_subparsers(dest="cmd", required=True)

    f = sub.add_parser("fixtures", help="list / check / fetch fixtures, or hash a path")
    f.add_argument("action", choices=["list", "check", "fetch", "hash"])
    f.add_argument("paths", nargs="*")
    f.add_argument("--fixtures")
    f.add_argument("--quick", action="store_true", help="check: size only, no re-hash")
    f.add_argument("--manifest", type=Path, default=config.MANIFEST)
    f.set_defaults(fn=cmd_fixtures)

    c = sub.add_parser("cells", help="list cells and their oracle cache state")
    _add_selection(c)
    c.set_defaults(fn=cmd_cells)

    o = sub.add_parser("oracle", help="run (or fetch cached) oracle conversions for the selected cells")
    _add_selection(o)
    o.add_argument("--jobs", type=int, default=1)
    o.add_argument("--force", action="store_true")
    o.add_argument("--no-ajs", action="store_true", help="never re-submit through ajs")
    o.set_defaults(fn=cmd_oracle)

    s = sub.add_parser("seed", help="submit ajs jobs (chunks < 30 min) that fill the oracle cache")
    _add_selection(s)
    s.add_argument("--chunk-minutes", type=float, default=25)
    s.add_argument("--no-chain", action="store_true", help="do not chain heavy chunks with --after-ok")
    s.add_argument("--dry-run", action="store_true")
    s.add_argument("--force", action="store_true")
    s.set_defaults(fn=cmd_seed)

    r = sub.add_parser("run", help="run a candidate msconvert over the selected cells and write the matrix")
    _add_selection(r)
    r.add_argument(
        "--candidate",
        required=True,
        help="path to the candidate msconvert binary, or 'docker-oracle' for the self-test",
    )
    r.add_argument("--jobs", type=int, default=1)
    r.add_argument("--msdiff", action="store_true", help="also cross-check mzML outputs with the image's msdiff")
    r.add_argument("--keep", action="store_true", help="keep candidate outputs of passing cells")
    r.add_argument("--limit", type=int, default=25, help="max differences reported per file")
    r.add_argument(
        "--out",
        type=Path,
        default=config.RESULTS_DIR,
        help="matrix file, or a directory to hold matrix.json + summary.md (default: outside the source tree)",
    )
    r.add_argument("--no-ajs", action="store_true")
    r.set_defaults(fn=cmd_run)

    cp = sub.add_parser("compare", help="compare two files or output directories (oracle first)")
    cp.add_argument("oracle")
    cp.add_argument("candidate")
    cp.add_argument("--precision", type=float, default=config.DEFAULT_PRECISION)
    cp.add_argument("--format")
    cp.add_argument("--limit", type=int, default=25)
    cp.add_argument("--mask-prefix", action="append", help="input directory prefix to mask in locations")
    cp.set_defaults(fn=cmd_compare)

    md = sub.add_parser("msdiff", help="run the image's msdiff on two files (locations masked, index removed)")
    md.add_argument("a")
    md.add_argument("b")
    md.add_argument("--precision", type=float, default=config.DEFAULT_PRECISION)
    md.add_argument("--mask-prefix", action="append")
    md.set_defaults(fn=cmd_msdiff)

    st = sub.add_parser("selftest", help="oracle vs oracle (tier C) and perturbation detection on cached outputs")
    _add_selection(st)
    st.add_argument("--msdiff", action="store_true", help="also check msdiff on each mzML perturbation")
    st.add_argument("--out", type=Path, help="result JSON (default: <results dir>/selftest.json)")
    st.add_argument("--perturb-cells", help="only perturb outputs of cells whose id matches these globs")
    st.set_defaults(fn=cmd_selftest)

    ca = sub.add_parser("cache", help="report oracle cache size")
    ca.add_argument("--orphans", action="store_true", help="list entries no manifest cell refers to")
    ca.add_argument("--prune", action="store_true", help="delete those entries")
    ca.add_argument("--manifest", type=Path, default=config.MANIFEST)
    ca.set_defaults(fn=cmd_cache)

    rd = sub.add_parser(
        "report-differences", help="write the appendix of cells below tier C, grouped by cause, from a matrix.json"
    )
    rd.add_argument("matrix", type=Path)
    rd.add_argument("--out", type=Path, help="output file (default: stdout)")
    rd.add_argument("--label", help="matrix path shown in the regeneration command (default: as given)")
    rd.set_defaults(fn=cmd_report_differences)
    return p


def main(argv=None) -> int:
    oracle.install_signal_handlers()  # containers outlive the docker client: kill ours on SIGTERM/SIGINT
    args = build_parser().parse_args(argv)
    return args.fn(args)


if __name__ == "__main__":
    sys.exit(main())
