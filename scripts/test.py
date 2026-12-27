#!/usr/bin/env python3
"""Runs the tests that match a filter, or all of them with none.

A filter is part of a test's name or of its file's path. Only the crates
and test binaries that hold a match are built.
"""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WEB = ROOT / "apps/desktop"
# Built apart: with the other crates in one build, Cargo turns on beep-node's
# `cli` feature for the app too, and its terminals then need a real beep-node.
APP = {"beep-app": ROOT / "crates/app", "beep-desktop": WEB / "src-tauri"}
CORE = {f"beep-{d.name}": d for d in sorted((ROOT / "crates").iterdir()) if d.name != "app" and (d / "Cargo.toml").exists()}

RUST_TEST = re.compile(r"#\[(?:tokio::)?test\b[^\]]*\]\s*(?:#\[[^\]]*\]\s*)*(?:async\s+)?fn\s+(\w+)")
WEB_TEST = re.compile(r"""\b(?:test|it)\(\s*(["'`])(.*?)\1""")
SCRIPT_TEST = re.compile(r"def (test_\w+)")


def run(label: str, args: list[str], cwd: Path = ROOT, env: dict[str, str] | None = None) -> bool:
    print(f"\n== {label}", flush=True)
    started = time.monotonic()
    ok = subprocess.run(args, cwd=cwd, env=env or build_env()).returncode == 0
    print(f"== {label}: {'passed' if ok else 'FAILED'} in {time.monotonic() - started:.1f}s", flush=True)
    return ok


def build_env() -> dict[str, str]:
    # A shell may point every worktree at one target folder, which mixes their builds.
    # kache else drops a crate's incremental state after 8 builds or 15 idle minutes,
    # and the next edit compiles the whole crate.
    return {**os.environ, "CARGO_TARGET_DIR": str(ROOT / "target"), "KACHE_PRESERVE_INCREMENTAL": "1"}


def web_env() -> dict[str, str]:
    home = subprocess.run([ROOT / "scripts/test-home.sh"], check=True, capture_output=True, text=True).stdout
    browsers = os.environ.get("PLAYWRIGHT_BROWSERS_PATH")
    if not browsers and sys.platform.startswith("linux"):
        browsers = str(Path.home() / ".cache/ms-playwright")
    elif not browsers:
        browsers = str(Path.home() / "Library/Caches/ms-playwright")
    return {**os.environ, **dict(line.split("=", 1) for line in home.splitlines()), "PLAYWRIGHT_BROWSERS_PATH": browsers}


def rust_target(crate: Path, file: Path) -> list[str]:
    parts = file.relative_to(crate).parts
    if parts[0] == "tests":
        return ["--test", Path(parts[1]).stem]
    if parts[:2] == ("src", "bin"):
        return ["--bin", Path(parts[2]).stem]
    return ["--lib"]


def rust_matches(wanted: str) -> dict[str, dict[tuple[str, ...], set[str]]]:
    """The matching tests, by package and then by test binary."""
    found: dict[str, dict[tuple[str, ...], set[str]]] = {}
    for package, crate in {**CORE, **APP}.items():
        for file in sorted([*crate.glob("src/**/*.rs"), *crate.glob("tests/**/*.rs")]):
            names = RUST_TEST.findall(file.read_text(encoding="utf-8"))
            if wanted not in str(file.relative_to(ROOT)):
                names = [name for name in names if wanted in name]
            if names:
                found.setdefault(package, {}).setdefault(tuple(rust_target(crate, file)), set()).update(names)
    return found


def web_matches(pattern: str, wanted: str) -> tuple[list[str], list[str]]:
    """The files whose path matches, and the others with a test whose name does."""
    paths, names = [], []
    for file in sorted(WEB.glob(pattern)):
        if wanted in str(file.relative_to(ROOT)):
            paths.append(str(file.relative_to(WEB)))
        elif any(wanted in title for _, title in WEB_TEST.findall(file.read_text(encoding="utf-8"))):
            names.append(str(file.relative_to(WEB)))
    return paths, names


def web_modules() -> bool:
    return (WEB / "node_modules").exists() or run("npm ci", ["npm", "ci", "--silent"], WEB)


def web_units(files: list[str], only: str | None = None) -> bool:
    pick = ["--test-name-pattern", re.escape(only)] if only else []
    return web_modules() and run("web", ["node", "--import", "./tests/ts.mjs", "--test", "--test-force-exit", "--test-reporter=dot", *pick, *files], WEB, web_env())


def browser(files: list[str], only: str | None = None) -> bool:
    pick = ["--grep", re.escape(only)] if only else []
    return (
        web_modules()
        and run("web build", ["node", "build.mjs"], WEB)
        and run("browser", ["npx", "playwright", "test", "--reporter=line", *pick, *files], WEB, web_env())
    )


def nextest(label: str, packages: list[str], *more: str) -> bool:
    if not shutil.which("cargo-nextest"):
        sys.exit("The Rust tests need cargo-nextest: cargo install cargo-nextest --locked")
    return run(label, ["cargo", "nextest", "run", *(arg for p in packages for arg in ("-p", p)), *more])


def everything() -> list[bool]:
    return [
        run("scripts", [sys.executable, "-m", "unittest", "discover", "-s", "scripts/tests"]),
        web_units([str(f.relative_to(WEB)) for f in sorted(WEB.glob("tests/*.test.ts"))]),
        nextest("core crates", list(CORE)),
        nextest("app crates", list(APP)),
        browser([]),
    ]


def matching(wanted: str) -> list[bool]:
    wanted = wanted.removeprefix("./")
    results = []

    paths, names = web_matches("tests/*.test.ts", wanted)
    if paths:
        results.append(web_units(paths))
    if names:
        results.append(web_units(names, wanted))

    for package, targets in rust_matches(wanted).items():
        names = "|".join(sorted(set().union(*targets.values())))
        picked = [arg for target in targets for arg in target]
        results.append(nextest(package, [package], *picked, "-E", f"test(/(^|::)({names})$/)"))

    paths, names = web_matches("tests/browser/*.spec.ts", wanted)
    if paths:
        results.append(browser(paths))
    if names:
        results.append(browser(names, wanted))

    scripts = [f for f in sorted(ROOT.glob("scripts/tests/test_*.py")) if wanted in str(f.relative_to(ROOT)) or any(wanted in name for name in SCRIPT_TEST.findall(f.read_text(encoding="utf-8")))]
    if scripts:
        results.append(run("scripts", [sys.executable, "-m", "unittest", *map(str, scripts)]))

    if not results:
        sys.exit(f"no test matches {wanted!r}")
    return results


if __name__ == "__main__":
    started = time.monotonic()
    results = [ok for wanted in sys.argv[1:] for ok in matching(wanted)] if sys.argv[1:] else everything()
    print(f"\n{'All passed' if all(results) else 'FAILED'} in {time.monotonic() - started:.1f}s")
    sys.exit(not all(results))
