"""Compile synthetic Java classes for the offline importer tests."""

import re
import shutil
import subprocess
import tempfile
import unittest
from functools import cache
from pathlib import Path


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
        subprocess.run(["javac", "--release", "25", "-proc:none", "-d", self.root, *sources], check=True)
