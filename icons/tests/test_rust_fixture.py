"""The Rust port's committed fixture pack matches what the builder makes today."""

from __future__ import annotations

import unittest

from icons.tests import rust_fixture


class RustFixture(unittest.TestCase):
    def test_committed_copy_matches_the_builder(self):
        diff = rust_fixture.differences()
        self.assertEqual(diff, [], "run `python3 -m icons.tests.rust_fixture` to refresh crates/icons/tests/data/fixture")


if __name__ == "__main__":
    unittest.main()
