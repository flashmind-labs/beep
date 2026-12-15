import os
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts/build-desktop-linux.sh"


class LinuxBuildTests(unittest.TestCase):
    def run_build(self, responses):
        target = ROOT / "target"
        target.mkdir(exist_ok=True)

        with tempfile.TemporaryDirectory(dir=target) as directory:
            root = Path(directory)
            bins = root / "bin"
            cargo_target = root / "cargo-target"
            bins.mkdir()
            cargo_target.mkdir()

            attempts = root / "attempts"
            attempts.write_text("0")

            (bins / "cargo").write_text("""#!/bin/bash
set -eu
printf '%s\\n' "$@" > "$CARGO_ARG_FILE"
if [ "$RESPONSES" = "compile" ]; then
  echo 'error: could not compile beep-gpui' >&2
  exit 1
fi
mkdir -p "$CARGO_TARGET_DIR/release"
printf '#!/bin/sh\\nexit 0\\n' > "$CARGO_TARGET_DIR/release/beep-gpui"
chmod 755 "$CARGO_TARGET_DIR/release/beep-gpui"
""")
            (bins / "dpkg-deb").write_text("""#!/bin/bash
set -eu
out="${@: -1}"
mkdir -p "$(dirname "$out")"
printf 'deb' > "$out"
""")
            (bins / "curl").write_text("""#!/bin/bash
set -eu
count=$(cat "$ATTEMPT_FILE")
count=$((count + 1))
echo "$count" > "$ATTEMPT_FILE"
out=""
while [ $# -gt 0 ]; do
  if [ "$1" = "-o" ]; then out="$2"; shift 2; else shift; fi
done
case "$RESPONSES:$count" in
  retry:1|always:*)
    echo 'curl: (22) The requested URL returned error: 504' >&2
    exit 22
    ;;
  missing:*)
    echo 'curl: (22) The requested URL returned error: 404' >&2
    exit 22
    ;;
esac
cat > "$out" <<'TOOL'
#!/bin/sh
mkdir -p "$(dirname "$2")"
printf 'appimage' > "$2"
TOOL
chmod 755 "$out"
""")
            (bins / "sleep").write_text("#!/bin/sh\nexit 0\n")

            for tool in bins.iterdir():
                tool.chmod(0o755)

            clean_path = os.pathsep.join(
                entry for entry in os.environ.get("PATH", "").split(os.pathsep)
                if not (Path(entry) / "appimagetool").exists()
            )
            env = dict(
                os.environ,
                PATH=f"{bins}{os.pathsep}{clean_path}",
                CARGO_TARGET_DIR=str(cargo_target),
                CARGO_ARG_FILE=str(root / "cargo-args"),
                ATTEMPT_FILE=str(attempts),
                RESPONSES=responses,
            )
            result = subprocess.run(["bash", str(SCRIPT)], env=env, text=True, capture_output=True)
            cargo_args = (root / "cargo-args").read_text().splitlines() if (root / "cargo-args").exists() else []
            debs = list((cargo_target / "release/bundle/deb").glob("*.deb"))
            appimages = list((cargo_target / "release/bundle/appimage").glob("*.AppImage"))
            return result, int(attempts.read_text()), cargo_args, len(debs), len(appimages)

    def test_retries_server_error_and_builds_native_bundles(self):
        result, count, cargo_args, debs, appimages = self.run_build("retry")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(count, 2)
        self.assertEqual(cargo_args, ["build", "-p", "beep-gpui", "--release", "--locked"])
        self.assertEqual(debs, 1)
        self.assertEqual(appimages, 1)

    def test_does_not_retry_compilation_errors(self):
        result, count, _, debs, appimages = self.run_build("compile")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(count, 0)
        self.assertEqual(debs, 0)
        self.assertEqual(appimages, 0)

    def test_stops_after_three_server_errors(self):
        result, count, _, _, appimages = self.run_build("always")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(count, 3)
        self.assertEqual(appimages, 0)

    def test_does_not_retry_client_errors(self):
        result, count, _, _, appimages = self.run_build("missing")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(count, 1)
        self.assertEqual(appimages, 0)


if __name__ == "__main__":
    unittest.main()
