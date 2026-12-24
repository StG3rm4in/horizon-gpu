"""tools/tick_digest.py groups: what the log of a verify run shows of the mob loop (no server is started)."""
import re
import sys
import unittest
from pathlib import Path

TOOLS = str(Path(__file__).resolve().parents[1] / "tools")
sys.path.insert(0, TOOLS)  # tick_digest imports lab
try:
    import tick_digest
finally:
    sys.path.remove(TOOLS)

# As crates/horizon-client/src/game/creatures/mob_islands.rs logs them.
FIRST = "[12:00:01] [Server thread/INFO]: mob islands: 1 loops by verdict: few_mobs=1\n"
LAST = "[12:00:41] [Server thread/INFO]: mob islands: 1200 loops by verdict: few_mobs=60 grouped=1124 roar=16\n"
CHECKED = ("[12:00:40] [Server thread/INFO]: mob islands: 1100 grouped ticks checked against the serial loop, "
           "%d differed\n")
DIFFERS = ("[12:00:09] [Server thread/ERROR]: mob islands: a tick in 6 groups differs from the serial loop: "
           "the level random differ\n")


class GroupsResultTests(unittest.TestCase):
    def test_a_run_whose_groups_agree(self):
        counts, differences, wrong = tick_digest.groups_result(FIRST + CHECKED % 0 + LAST)
        self.assertEqual(counts, {"few_mobs": 60, "grouped": 1124, "roar": 16})
        self.assertEqual(differences, [])
        self.assertIsNone(wrong)

    def test_a_run_without_groups_proves_nothing(self):
        for log in ("", FIRST, LAST.replace("grouped=1124 ", ""), "a server's log\nwithout the count\n"):
            with self.subTest(log=log):
                self.assertIsNotNone(tick_digest.groups_result(log)[2])

    def test_a_difference_fails_the_run(self):
        for log in (FIRST + DIFFERS + LAST, FIRST + CHECKED % 1 + LAST):
            with self.subTest(log=log):
                self.assertIn("1 grouped ticks differ", tick_digest.groups_result(log)[2])


class CrowdSceneTests(unittest.TestCase):
    def test_the_crowd_makes_islands_and_the_rare_cases(self):
        lines = tick_digest.crowd_commands().splitlines()
        self.assertTrue(all(re.fullmatch(r"\d+ \S.*", line) for line in lines))
        # Commands with their braces and brackets closed: a wrong one is only a line in the log.
        for line in lines:
            for opening, closing in ("{}", "[]"):
                self.assertEqual(line.count(opening), line.count(closing), line)
        mobs = [line for line in lines if re.match(r"50 summon minecraft:(?!boat|item)", line)]
        riders = sum("Passengers:" in line for line in mobs)
        # 33 on each platform: twice MIN_TICKING, as some die or leave.
        self.assertEqual(len(mobs) + riders, 16 * 33)
        roars = [int(line.split()[0]) for line in lines if "RoarTick:20" in line]
        self.assertEqual(len(set(roars)), 16)
        self.assertEqual(sum("Fire:400s" in line and "poison" in line for line in lines), 16)


if __name__ == "__main__":
    unittest.main()
