#!/usr/bin/env python3
"""Exercise a compiled Linux kit test binary under a disposable desktop.

Use the executable emitted by cargo test -p citrate-core-kit --lib --locked --no-run.
The fake HTTPS handlers only check synthetic inputs. No desktop defaults are changed.
"""
from pathlib import Path
import subprocess
import sys
import tempfile


def run(binary):
    with tempfile.TemporaryDirectory(prefix="core-browser-") as folder:
        root = Path(folder)
        for path in ["home", "config", "data/applications", "bin", "runtime", "cache"]:
            (root / path).mkdir(parents=True, mode=0o700)
        apps = root / "data/applications"
        handlers = "x-scheme-handler/https=wp53-default.desktop;wp53-manual.desktop;\n"
        (root / "config/mimeapps.list").write_text(
            "[Default Applications]\nx-scheme-handler/https=wp53-default.desktop\n"
            "[Added Associations]\n" + handlers)
        (apps / "mimeinfo.cache").write_text("[MIME Cache]\n" + handlers)
        for name in ("default", "manual"):
            (apps / f"wp53-{name}.desktop").write_text(
                f"[Desktop Entry]\nType=Application\nName=WP53 {name}\n"
                f"Exec={root}/bin/receiver {name} %u\n"
                "MimeType=x-scheme-handler/https;\nTerminal=false\n")
        receiver = root / "bin/receiver"
        receiver.write_text("""#!/bin/sh
set -e
test "$#" -eq 2
test -z "${APPIMAGE-}${APPDIR-}${LD_LIBRARY_PATH-}"
test "$2" = 'https://example.invalid/auth?state=TEST123&nonce=TEST456&code_challenge=TEST789'
echo "$1" >> "$HOME/trace"
""")
        receiver.chmod(0o700)
        # A helper that starts successfully but cannot open a browser.
        xdg = root / "bin/xdg-open"
        xdg.write_text('#!/bin/sh\necho failed >> "$HOME/trace"\nexit 4\n')
        xdg.chmod(0o700)
        env = dict(PATH=f"{root}/bin:/usr/bin:/bin", HOME=str(root / "home"),
                   XDG_CONFIG_HOME=str(root / "config"), XDG_DATA_HOME=str(root / "data"),
                   XDG_DATA_DIRS="/usr/share", XDG_CONFIG_DIRS=str(root / "config"),
                   XDG_CACHE_HOME=str(root / "cache"), XDG_RUNTIME_DIR=str(root / "runtime"),
                   NO_AT_BRIDGE="1", GSETTINGS_BACKEND="memory", GDK_BACKEND="x11",
                   GSETTINGS_SCHEMA_DIR="/usr/share/glib-2.0/schemas")
        completed = subprocess.run([
            "timeout", "20", "xvfb-run", "-a", "dbus-run-session", "--", "env",
            "WP53_FIXTURE=1", f"APPIMAGE={root}/Core.AppImage", f"APPDIR={root}/AppDir",
            f"LD_LIBRARY_PATH={root}/AppDir/lib", str(binary),
            "wp53_private_desktop", "--ignored", "--nocapture", "--test-threads=1",
        ], env=env, cwd=root, text=True, stdout=subprocess.PIPE, timeout=25)
        print(completed.stdout)
        completed.check_returncode()
        if "1 passed; 0 failed" not in completed.stdout:
            raise SystemExit("Expected the private desktop test to run exactly once")


if __name__ == "__main__":
    if len(sys.argv) != 2 or not sys.platform.startswith("linux"):
        raise SystemExit("Usage on Linux: browser-opener.py /path/to/kit-test-binary")
    run(Path(sys.argv[1]).resolve(strict=True))
