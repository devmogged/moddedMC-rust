"""Compile synthetic Java classes for the offline importer tests."""

import shutil
import subprocess
import tempfile
import unittest
from functools import cache
from pathlib import Path


@cache
def require_jdk():
    if not shutil.which("javac") or not shutil.which("java"):
        raise unittest.SkipTest("JDK 25 not installed")
    version = subprocess.check_output(["javac", "-version"], text=True).strip()
    if int(version.split()[1].split(".")[0].split("-")[0]) < 25:
        raise unittest.SkipTest("requires JDK 25")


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
