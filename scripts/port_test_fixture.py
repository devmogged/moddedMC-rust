"""Compile synthetic Java classes for the offline importer tests."""

import atexit
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest
from contextlib import suppress
from functools import cache
from pathlib import Path


def executable_stub(script):
    """Make a temporary Python transcript server or bot launchable on the test host."""
    if os.name != "nt":
        script.chmod(0o755)
        return script
    wrapper = script.with_name(script.name + ".cmd")
    interpreter = sys.executable.replace("%", "%%")
    wrapper.write_text(f'@echo off\n@"{interpreter}" -B "%~dpn0" %*\n', encoding="mbcs")
    return wrapper


@cache
def _jdk_skip_reason():
    if not shutil.which("javac") or not shutil.which("java"):
        return "JDK 25 not installed"
    output = subprocess.check_output(["javac", "-version"], text=True, stderr=subprocess.STDOUT)
    versions = [line.strip() for line in output.splitlines()
                if re.match(r"javac(?:\s|$)", line.strip())]
    # Ignore JVM diagnostics around the actual version line, not malformed or
    # conflicting version receipts. Accept modern and legacy numeric forms.
    version = (re.fullmatch(r"javac ([1-9][0-9]*)(?:\.[0-9]+)*(?:_[0-9]+)?"
                            r"(?:-[0-9A-Za-z]+)?(?:\+[0-9]+(?:-[0-9A-Za-z.-]+)?)?", versions[0])
               if len(versions) == 1 else None)
    if version is None:
        raise ValueError("expected exactly one valid javac version line")
    if int(version.group(1)) < 25:
        return "requires JDK 25"
    return None


def require_jdk():
    reason = _jdk_skip_reason()
    if reason is not None:
        raise unittest.SkipTest(reason)


require_jdk.cache_clear = _jdk_skip_reason.cache_clear


_WARM_JAVAC_SOURCE = r"""
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import javax.tools.*;

public final class WarmJavacDaemon {
    public static void main(String[] args) throws Exception {
        JavaCompiler compiler = ToolProvider.getSystemJavaCompiler();
        if (compiler == null) {
            System.exit(2);
        }
        BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        PrintStream out = System.out;
        String line;
        while ((line = in.readLine()) != null) {
            if (line.isEmpty()) continue;
            int count = Integer.parseInt(line);
            String outDir = in.readLine();
            List<String> opts = new ArrayList<>(count + 4);
            opts.add("--release");
            opts.add("25");
            opts.add("-proc:none");
            opts.add("-d");
            opts.add(outDir);
            for (int i = 0; i < count; i++) {
                opts.add(in.readLine());
            }
            ByteArrayOutputStream errBuf = new ByteArrayOutputStream();
            int rc = compiler.run(null, errBuf, errBuf, opts.toArray(new String[0]));
            String errText = errBuf.toString(StandardCharsets.UTF_8).replace('\r', ' ').replace('\n', ' ');
            out.println(rc + "\t" + errText);
            out.flush();
        }
    }
}
"""


class _WarmJavacPool:
    """Keep one persistent JDK 25 JavaCompiler JVM per test process to eliminate cold javac startup."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._proc: subprocess.Popen[str] | None = None
        self._helper_dir: tempfile.TemporaryDirectory[str] | None = None
        self._class_cache: dict[str, list[tuple[str, bytes]]] = {}

    def close(self) -> None:
        with self._lock:
            proc, self._proc = self._proc, None
            if proc is not None:
                with suppress(OSError):
                    if proc.stdin:
                        proc.stdin.close()
                try:
                    proc.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=2)
            helper_dir, self._helper_dir = self._helper_dir, None
            if helper_dir is not None:
                with suppress(OSError):
                    helper_dir.cleanup()

    def _compiled_daemon_dir(self) -> Path:
        javac = shutil.which("javac") or "javac"
        try:
            st = Path(javac).resolve().stat()
            fp = f"{Path(javac).resolve()}:{st.st_size}:{st.st_mtime_ns}"
        except OSError:
            fp = str(javac)
        digest = hashlib.sha256(f"v1\0{fp}\0{_WARM_JAVAC_SOURCE}".encode("utf-8")).hexdigest()[:24]
        cache_root = Path(tempfile.gettempdir()) / f"mmc-warm-javac-cache-{os.getuid() if hasattr(os, 'getuid') else 'user'}"
        entry = cache_root / f"daemon-{digest}"
        ready = entry / ".ready"
        cls_file = entry / "WarmJavacDaemon.class"
        if ready.is_file() and cls_file.is_file():
            return entry
        stage = None
        try:
            cache_root.mkdir(mode=0o700, parents=True, exist_ok=True)
            stage = Path(tempfile.mkdtemp(prefix=".tmp-daemon-", dir=cache_root))
            src = stage / "WarmJavacDaemon.java"
            src.write_text(_WARM_JAVAC_SOURCE, encoding="utf-8")
            subprocess.run(["javac", "--release", "25", "-proc:none", "-d", str(stage), str(src)], check=True)
            (stage / ".ready").write_text("ok\n", encoding="utf-8")
            try:
                os.replace(stage, entry)
                stage = None
                return entry
            except OSError:
                if ready.is_file() and cls_file.is_file():
                    return entry
                raise
        except OSError:
            pass
        finally:
            if stage is not None:
                shutil.rmtree(stage, ignore_errors=True)
        if self._helper_dir is None:
            self._helper_dir = tempfile.TemporaryDirectory(prefix="mmc-warm-javac-")
            root = Path(self._helper_dir.name)
            src = root / "WarmJavacDaemon.java"
            src.write_text(_WARM_JAVAC_SOURCE, encoding="utf-8")
            subprocess.run(["javac", "--release", "25", "-proc:none", "-d", str(root), str(src)], check=True)
        return Path(self._helper_dir.name)

    def _ensure_started(self) -> subprocess.Popen[str]:
        if self._proc is not None and self._proc.poll() is None:
            return self._proc
        daemon_dir = self._compiled_daemon_dir()
        cmd = [
            "java", "-Xmx512m", "-XX:TieredStopAtLevel=1",
            "-Xlog:all=off:stdout", "-Xlog:all=warning:stderr",
            "--class-path", str(daemon_dir), "WarmJavacDaemon",
        ]
        self._proc = subprocess.Popen(
            cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            text=True, encoding="utf-8", errors="replace", bufsize=1,
        )
        return self._proc

    def compile(self, root: Path, classes: dict[str, str], sources: list[Path]) -> None:
        key_hash = hashlib.sha256()
        for path, body in sorted(classes.items()):
            key_hash.update(path.encode("utf-8"))
            key_hash.update(b"\0")
            key_hash.update(body.encode("utf-8"))
            key_hash.update(b"\0")
        cache_key = key_hash.hexdigest()

        with self._lock:
            cached = self._class_cache.get(cache_key)
        if cached is not None:
            for rel, raw in cached:
                dst = root / rel
                dst.parent.mkdir(parents=True, exist_ok=True)
                dst.write_bytes(raw)
            return

        with self._lock:
            try:
                proc = self._ensure_started()
                assert proc.stdin is not None and proc.stdout is not None
                proc.stdin.write(f"{len(sources)}\n{root}\n")
                for src in sources:
                    proc.stdin.write(f"{src}\n")
                proc.stdin.flush()
                reply = proc.stdout.readline()
                if not reply:
                    raise RuntimeError("warm javac daemon closed")
                rc_str, _, err_msg = reply.rstrip("\r\n").partition("\t")
                rc = int(rc_str)
            except Exception:
                # Reset daemon and fall back cleanly to ordinary javac subprocess.
                if self._proc is not None:
                    with suppress(OSError):
                        self._proc.kill()
                    self._proc = None
                subprocess.run(["javac", "--release", "25", "-proc:none", "-d", root, *sources], check=True)
                rc = 0
                err_msg = ""

        if rc != 0:
            raise subprocess.CalledProcessError(rc, ["javac", "--release", "25", "-proc:none", "-d", str(root)], output=err_msg)

        # Snapshot compiled .class outputs for instant reuse across sibling tests.
        produced = [
            (p.relative_to(root).as_posix(), p.read_bytes())
            for p in sorted(root.rglob("*.class"))
        ]
        if produced and len(self._class_cache) < 256:
            with self._lock:
                self._class_cache[cache_key] = produced


_WARM_JAVAC = _WarmJavacPool()
atexit.register(_WARM_JAVAC.close)


class JavaFixture(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()

    def compile_fixture(self, classes):
        require_jdk()
        sources = []
        for path, body in classes.items():
            source = self.root / (path + ".java")
            source.parent.mkdir(parents=True, exist_ok=True)
            package = path.rsplit("/", 1)[0].replace("/", ".")
            source.write_text(f"package {package};\n{body}", encoding="utf-8")
            sources.append(source)
        if os.environ.get("MMC_TEST_COLD_JAVAC") == "1":
            subprocess.run(["javac", "--release", "25", "-proc:none", "-d", self.root, *sources], check=True)
            return
        _WARM_JAVAC.compile(self.root, classes, sources)
