"""Include the canonical Farmer's Delight asset suite in importer CI discovery."""

from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path


def load_tests(loader, tests, pattern):
    path = (
        Path(__file__).resolve().parents[1]
        / "mods" / "farmersdelight" / "tests" / "test_pie_assets.py"
    )
    spec = spec_from_file_location("farmersdelight_pie_asset_cases", path)
    module = module_from_spec(spec)
    spec.loader.exec_module(module)
    return loader.loadTestsFromModule(module)
