"""The oracle gets a writable throwaway copy of a vendor run, and a read-only mount for open formats."""

import json

from msparity import config, oracle
from msparity.fixtures import Cell, Fixture


def _cell(path, fmt):
    fx = Fixture(id="f", vendor="v", input_format=fmt, mode="", licence="", cellsets=(), path=str(path), sha256="ab")
    return Cell(fixture=fx, cell_id="default", args=("--64",))


def test_writable_copy_leaves_the_source_alone(tmp_path):
    src = tmp_path / "src"
    src.mkdir()
    for name in ("x.wiff", "x.wiff.scan", "y.wiff"):
        (src / name).write_text(name)
        (src / name).chmod(0o444)
    got = oracle.stage_writable(src / "x.wiff", tmp_path / "in")
    assert sorted(p.name for p in got.iterdir()) == ["x.wiff", "x.wiff.scan"]
    (got / "x.wiff").write_text("changed")
    assert (src / "x.wiff").read_text() == "x.wiff"


def test_mount_mode_in_argv(tmp_path):
    ro = oracle.docker_argv(tmp_path, tmp_path, "msconvert", [], 1)
    rw = oracle.docker_argv(tmp_path, tmp_path, "msconvert", [], 1, writable=True)
    assert f"{tmp_path}:/in:ro" in ro
    assert f"{tmp_path}:/in" in rw


def test_read_only_results_do_not_count_for_a_recalibrated_run(tmp_path, monkeypatch):
    monkeypatch.setattr(config, "ORACLE_CACHE", tmp_path / "cache")
    run = tmp_path / "run.d"
    run.mkdir()
    old = oracle.cache_dir_for("ab", "run.d", ("--64",))
    old.mkdir(parents=True)
    (old / "meta.json").write_text(json.dumps({"image": config.ORACLE_IMAGE, "exit_code": 0, "outputs": {}}))
    assert oracle.cached(_cell(run, "bruker-tdf")) is not None
    (run / "calibration.sqlite").write_text("")
    assert oracle.cached(_cell(run, "bruker-tdf")) is None
