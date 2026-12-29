"""Compile synthetic Java classes for the offline importer tests."""

import atexit
import hashlib
import os
import re
import shutil
import stat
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


def _trusted_temp_directory(path: Path, uid: int) -> Path | None:
    """Resolve the temp parent once, then trust only actual protected ancestry."""
    try:
        directory = path.resolve(strict=True)
        for part in (directory, *directory.parents):
            info = part.lstat()
            if not stat.S_ISDIR(info.st_mode) or info.st_uid not in (0, uid):
                return None
            if info.st_mode & 0o022 and not info.st_mode & stat.S_ISVTX:
                return None
        return directory
    except (OSError, RuntimeError, ValueError):
        return None


def _private_cache_directory(info: os.stat_result, uid: int) -> bool:
    return stat.S_ISDIR(info.st_mode) and info.st_uid == uid and not info.st_mode & 0o077


def _private_cache_file(info: os.stat_result, uid: int) -> bool:
    return (
        stat.S_ISREG(info.st_mode) and info.st_uid == uid and info.st_nlink == 1
        and not info.st_mode & 0o022
    )


def _shared_daemon_cache_root(temp_dir: Path, uid: int | None) -> Path | None:
    # Windows and other unverified ownership models keep the private fallback.
    if uid is None:
        return None
    parent = _trusted_temp_directory(temp_dir, uid)
    if parent is None:
        return None
    root = parent / f"mmc-warm-javac-cache-{uid}"
    try:
        try:
            info = root.lstat()
        except FileNotFoundError:
            try:
                root.mkdir(mode=0o700)
            except FileExistsError:
                pass
            info = root.lstat()
        return root if _private_cache_directory(info, uid) else None
    except OSError:
        return None


def _daemon_cache_entry_state(entry: Path, uid: int) -> str:
    """Do not inspect payloads beneath an untrusted existing directory."""
    try:
        info = entry.lstat()
    except FileNotFoundError:
        return "missing"
    except OSError:
        return "unsafe"
    if not _private_cache_directory(info, uid):
        return "unsafe"
    try:
        if {child.name for child in entry.iterdir()} != {".ready", "WarmJavacDaemon.class"}:
            return "unsafe"
        ready, class_file = entry / ".ready", entry / "WarmJavacDaemon.class"
        marker_info, class_info = ready.lstat(), class_file.lstat()
        if (
            not _private_cache_file(marker_info, uid)
            or not _private_cache_file(class_info, uid)
            or marker_info.st_size != 65
            or not 0 < class_info.st_size <= 1024 * 1024
        ):
            return "unsafe"
        # This detects damaged/truncated artifacts; it is not an authenticity
        # claim against another process already trusted as this effective user.
        expected = hashlib.sha256(class_file.read_bytes()).hexdigest().encode("ascii") + b"\n"
        return "ready" if ready.read_bytes() == expected else "unsafe"
    except OSError:
        return "unsafe"


def _effective_cache_uid() -> int | None:
    return os.geteuid() if os.name == "posix" and hasattr(os, "geteuid") else None


_MAX_FIXTURE_SCAN_ENTRIES = 65_536
_MAX_FIXTURE_SCAN_DEPTH = 64


def _fixture_class_outputs(root: Path) -> list[Path] | None:
    """Inventory visible class outputs without glob's suppressed scan errors."""
    def is_alias(info: os.stat_result) -> bool:
        return bool(
            stat.S_ISLNK(info.st_mode)
            or getattr(info, "st_file_attributes", 0) & getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0)
        )

    try:
        info = root.lstat()
        if not stat.S_ISDIR(info.st_mode) or is_alias(info) or not info.st_ino:
            return None
        device = info.st_dev
        seen = {(device, info.st_ino)}
        pending = [(root, 0)]
        outputs = []
        examined = 0
        while pending:
            directory, depth = pending.pop()
            with os.scandir(directory) as children:
                for child in children:
                    examined += 1
                    if examined > _MAX_FIXTURE_SCAN_ENTRIES:
                        return None
                    path = directory / child.name
                    metadata = path.lstat()
                    if is_alias(metadata) or metadata.st_dev != device or not metadata.st_ino:
                        return None
                    if stat.S_ISDIR(metadata.st_mode):
                        key = (metadata.st_dev, metadata.st_ino)
                        if key in seen or depth >= _MAX_FIXTURE_SCAN_DEPTH:
                            return None
                        seen.add(key)
                        pending.append((path, depth + 1))
                    elif stat.S_ISREG(metadata.st_mode):
                        if metadata.st_nlink != 1:
                            return None
                        if path.name.lower().endswith(".class"):
                            outputs.append(path)
                    else:
                        return None
        return sorted(outputs)
    except OSError:
        return None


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

    def _private_daemon_dir(self) -> Path:
        if self._helper_dir is None:
            parent = None
            uid = _effective_cache_uid()
            if os.name == "posix":
                if uid is None:
                    raise OSError("no trusted owner for warm javac helper")
                parent = _trusted_temp_directory(Path(tempfile.gettempdir()), uid)
                if parent is None:
                    parent = _trusted_temp_directory(Path("/tmp"), uid)
                if parent is None:
                    # Let compile() fall back to ordinary javac rather than
                    # launching a helper below a mutable, untrusted ancestor.
                    raise OSError("no trusted temp parent for warm javac helper")
            helper = tempfile.TemporaryDirectory(prefix="mmc-warm-javac-", dir=parent)
            try:
                root = Path(helper.name)
                src = root / "WarmJavacDaemon.java"
                src.write_text(_WARM_JAVAC_SOURCE, encoding="utf-8")
                subprocess.run(["javac", "--release", "25", "-proc:none", "-d", str(root), str(src)], check=True)
                info = (root / "WarmJavacDaemon.class").lstat()
                if (
                    not stat.S_ISREG(info.st_mode) or info.st_size <= 0
                    or (uid is not None and not _private_cache_file(info, uid))
                ):
                    raise OSError("invalid private warm javac helper")
            except BaseException:
                with suppress(OSError):
                    helper.cleanup()
                raise
            self._helper_dir = helper
        return Path(self._helper_dir.name)

    def _compiled_daemon_dir(self) -> Path:
        uid = _effective_cache_uid()
        cache_root = _shared_daemon_cache_root(Path(tempfile.gettempdir()), uid)
        if cache_root is None or uid is None:
            return self._private_daemon_dir()
        stage = None
        try:
            javac = shutil.which("javac")
            if javac is None:
                raise OSError("javac path unavailable for shared cache")
            compiler = Path(javac).resolve(strict=True)
            st = compiler.stat()
            if not stat.S_ISREG(st.st_mode):
                raise OSError("javac fingerprint unavailable for shared cache")
            fp = f"{compiler}:{st.st_size}:{st.st_mtime_ns}"
            # Do not accept entries produced using the older unchecked marker.
            digest = hashlib.sha256(f"v2\0{fp}\0{_WARM_JAVAC_SOURCE}".encode("utf-8")).hexdigest()[:24]
            entry = cache_root / f"daemon-{digest}"
            state = _daemon_cache_entry_state(entry, uid)
            if state == "ready":
                return entry
            if state == "unsafe":
                raise OSError("untrusted existing daemon cache entry")
            stage = Path(tempfile.mkdtemp(prefix=".tmp-daemon-", dir=cache_root))
            src = stage / "WarmJavacDaemon.java"
            src.write_text(_WARM_JAVAC_SOURCE, encoding="utf-8")
            subprocess.run(["javac", "--release", "25", "-proc:none", "-d", str(stage), str(src)], check=True)
            cls_file = stage / "WarmJavacDaemon.class"
            if not _private_cache_file(cls_file.lstat(), uid):
                raise OSError("untrusted daemon stage")
            src.unlink()
            (stage / ".ready").write_text(
                hashlib.sha256(cls_file.read_bytes()).hexdigest() + "\n", encoding="ascii"
            )
            if _daemon_cache_entry_state(stage, uid) != "ready":
                raise OSError("invalid daemon stage")
            # A competing trusted process may have finished during compilation.
            state = _daemon_cache_entry_state(entry, uid)
            if state == "ready":
                return entry
            if state == "unsafe":
                raise OSError("untrusted existing daemon cache entry")
            try:
                os.replace(stage, entry)
                stage = None
            except OSError:
                if _daemon_cache_entry_state(entry, uid) == "ready":
                    return entry
                raise
            if _daemon_cache_entry_state(entry, uid) == "ready":
                return entry
        except (OSError, RuntimeError):
            pass
        finally:
            if stage is not None:
                shutil.rmtree(stage, ignore_errors=True)
        return self._private_daemon_dir()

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

        # A source-only key describes a fresh output root, not the existing
        # compiled classes of a fixture that is compiling another release.
        # Preserve ordinary compilation on reused roots, including their
        # pre-existing outputs, without admitting them to the shared cache.
        initial_outputs = _fixture_class_outputs(root)
        cacheable = initial_outputs == []
        if cacheable:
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

        if not cacheable:
            return

        # Snapshot only complete outputs from a root that had no prior class state.
        outputs = _fixture_class_outputs(root)
        if outputs is None:
            return
        try:
            produced = [(p.relative_to(root).as_posix(), p.read_bytes()) for p in outputs]
        except OSError:
            return
        if produced and len(self._class_cache) < 256:
            with self._lock:
                self._class_cache[cache_key] = produced


_WARM_JAVAC = _WarmJavacPool()
atexit.register(_WARM_JAVAC.close)


class JavaFixture(unittest.TestCase):
    REUSE_READER_PROCESS = True

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._reader_ctx = None
        if cls.REUSE_READER_PROCESS and os.environ.get("MMC_TEST_COLD_READER") != "1":
            import port_classfile
            ctx = port_classfile.reuse_registration_process()
            ctx.__enter__()
            cls._reader_ctx = ctx

    @classmethod
    def tearDownClass(cls):
        ctx = getattr(cls, "_reader_ctx", None)
        cls._reader_ctx = None
        try:
            if ctx is not None:
                ctx.__exit__(None, None, None)
        finally:
            super().tearDownClass()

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
