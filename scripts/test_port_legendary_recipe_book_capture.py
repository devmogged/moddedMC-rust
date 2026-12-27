"""Discover the Legendary recipe-book parser's existing unit controls."""
import importlib.util
from pathlib import Path


def load_tests(loader, tests, pattern):
    path = (Path(__file__).resolve().parents[1] / "mods/legendary-monsters/tools/"
            "test_recipe_book_capture.py")
    spec = importlib.util.spec_from_file_location("legendary_recipe_book_capture_tests", path)
    if spec is None or spec.loader is None:
        raise RuntimeError("missing Legendary recipe-book unit controls")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    tests.addTests(loader.loadTestsFromModule(module))
    return tests
