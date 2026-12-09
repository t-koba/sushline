#!/usr/bin/env python3
"""Bounded regression test for stalled pinned-Readline probe cleanup."""

import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile


OUTER_TIMEOUT = 5
DRIVERS = (
    "readline-set-prompt.py",
    "readline-pre-input-hook.py",
    "readline-pre-input-set-keymap.py",
    "readline-full-quoting.py",
    "readline-save-restore-prompt.py",
    "readline-num-chars-to-read-change.py",
    "readline-signal-event-hook.py",
)
RUN_MEASURE = r'''
import importlib.util
import os
from pathlib import Path
import sys

driver, probe, pid_file = map(Path, sys.argv[1:])
spec = importlib.util.spec_from_file_location("readline_probe", driver)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
module.STAGE_TIMEOUT = 0.5
try:
    module.measure(str(probe), Path("/unused-library"), os.environ.copy())
except SystemExit as error:
    expected_timeout = getattr(module, "TIMEOUT_MESSAGE", "Timed out during initial prompt")
    if str(error) != expected_timeout:
        raise
else:
    raise SystemExit("the stalled probe did not time out")
pid = int(pid_file.read_text(encoding="ascii"))
try:
    os.kill(pid, 0)
except ProcessLookupError:
    pass
else:
    raise SystemExit("the timed-out probe child survived cleanup")
'''


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def main():
    scripts = Path(__file__).resolve().parent
    with tempfile.TemporaryDirectory(prefix="readline-probe-timeout-") as temporary:
        root = Path(temporary)
        for name in DRIVERS:
            driver = scripts / name
            probe = root / f"sleeping-{name}"
            pid_file = root / f"{name}.pid"
            probe.write_text(
                f"#!{sys.executable}\nimport os, time\n"
                f"with open({str(pid_file)!r}, 'w', encoding='ascii') as output:\n"
                "    output.write(str(os.getpid()))\n"
                "time.sleep(20)\n",
                encoding="utf-8",
            )
            probe.chmod(0o755)
            child = subprocess.Popen(
                [sys.executable, "-c", RUN_MEASURE, str(driver), str(probe), str(pid_file)],
                start_new_session=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            try:
                stdout, stderr = child.communicate(timeout=OUTER_TIMEOUT)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(child.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                child.communicate()
                raise SystemExit(f"{name} exceeded its bounded cleanup test") from None
            require(
                child.returncode == 0,
                f"{name} timeout cleanup failed: stdout={stdout!r} stderr={stderr!r}",
            )
            print(f"{name}: bounded timeout cleanup passed")


if __name__ == "__main__":
    main()
