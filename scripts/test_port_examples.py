"""Exercise the agent's copyable commands without fetching releases, writing files or starting servers."""

import re
import shlex
import unittest
from pathlib import Path

import port_batch
import port_modules


ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / ".agents/skills/moddedmc-port-importer/SKILL.md"
GUIDE = ROOT / "docs/PORT-IMPORT.md"


class ImporterExamplesTest(unittest.TestCase):
    def test_skill_routes_to_current_guide_sections(self):
        guide = GUIDE.read_text(encoding="utf-8")
        headings = {title.lower().replace(" ", "-") for title in re.findall(r"^#+ (.+)$", guide, re.M)}
        links = re.findall(r"\]\(([^)]+PORT-IMPORT\.md)#([^)]+)\)", SKILL.read_text(encoding="utf-8"))
        self.assertTrue(links)
        for path, section in links:
            self.assertEqual((SKILL.parent / path).resolve(), GUIDE)
            self.assertIn(section, headings)

    def test_batch_examples(self):
        for source in (SKILL, GUIDE):
            commands = [line for line in source.read_text(encoding="utf-8").splitlines()
                        if line.startswith("python scripts/port_batch.py ")]
            self.assertTrue(commands, source)
            for command in commands:
                with self.subTest(command=command):
                    # The PowerShell walkthroughs assign $jar immediately above their examples.
                    argv = shlex.split(command.replace("$jar", "cache/release.jar"))[2:]
                    _, args, _ = port_batch.parse_args(argv)
                    for family in (args.adopt or args.regenerate or []):
                        self.assertIn(family, port_modules.OUTPUTS)
