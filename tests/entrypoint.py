"""Exercise only the guest supervisor with harmless commands and a private PID file."""
from pathlib import Path
import subprocess
import tempfile
import time

script = Path(__file__).resolve().parents[1] / "deploy/demo-vm-entrypoint.sh"
# Exclude all guest kernel setup. The stub app exits immediately on every launch.
supervisor = script.read_text().split("/usr/local/bin/aegis-agent &", 1)[1]
with tempfile.TemporaryDirectory() as tmp:
    supervisor = supervisor.replace("/usr/local/bin/demo-app", "./demo").replace(
        "/run/aegis-demo.pid", "./demo.pid")
    demo = Path(tmp) / "demo"
    demo.write_text("#!/bin/sh\necho started >> launches\nexit 1\n")
    demo.chmod(0o700)
    p = subprocess.Popen(["sh", "-eu", "-c", "sleep 10 &\n" + supervisor], cwd=tmp)
    try:
        for _ in range(100):
            if (Path(tmp) / "launches").exists():
                break
            time.sleep(0.02)
        time.sleep(1.3)
        assert p.poll() is None, "guest must stay alive for evidence"
        assert (Path(tmp) / "launches").read_text().splitlines() == ["started"], "app respawned"
    finally:
        if p.poll() is None:
            p.terminate()
        p.wait(timeout=5)
print("PASS — guest stays up without relaunching the protected app")
