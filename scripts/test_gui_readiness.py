"""Run without X11, Xvfb, Pillow or Tesseract: python -m unittest discover -s scripts."""

import unittest
from gui_readiness import stable_frame, wait_for_text


class FakeClock:
    def __init__(self):
        self.now = 0.0

    def monotonic(self):
        return self.now

    def sleep(self, seconds):
        self.now += seconds


class Snapshot:
    def __init__(self, text):
        self.text = text

    def missing(self, expected, deadline=None):
        return [label for label in expected if label not in self.text]


class ReadinessTests(unittest.TestCase):
    def setUp(self):
        self.clock = FakeClock()

    def wait(self, capture, expect=("new",), timeout=2.0):
        return wait_for_text(capture, expect, timeout=timeout, interval=0.1,
                             clock=self.clock.monotonic, sleep=self.clock.sleep)

    def test_stable_old_frame_is_not_ready(self):
        frames = iter(["old", "old", "new", "new"])
        captures = []

        def capture(deadline):
            frame = stable_frame(
                lambda: next(frames), timeout=deadline - self.clock.monotonic(),
                clock=self.clock.monotonic, sleep=self.clock.sleep,
            )
            captures.append(frame)
            return Snapshot(frame)

        self.assertEqual(self.wait(capture).text, "new")
        self.assertEqual(captures, ["old", "new"])

    def test_timeout_when_expected_never_arrives(self):
        calls = []

        def capture(deadline):
            calls.append(deadline)
            return Snapshot("old")

        with self.assertRaisesRegex(TimeoutError, "'new'"):
            self.wait(capture, timeout=0.25)
        self.assertEqual(self.clock.now, 0.25)
        self.assertTrue(all(deadline == 0.25 for deadline in calls))
        self.assertEqual(len(calls), 3)

    def test_all_expected_text_required(self):
        snapshots = iter([Snapshot("new"), Snapshot("new title")])
        self.assertEqual(self.wait(lambda _: next(snapshots), ("new", "title")).text,
                         "new title")

    def test_no_retry_when_first_frame_matches(self):
        calls = []
        def capture(deadline):
            calls.append(deadline)
            return Snapshot("new")
        self.assertEqual(self.wait(capture).text, "new")
        self.assertEqual(len(calls), 1)

    def test_late_match_does_not_pass(self):
        def capture(deadline):
            self.clock.now = deadline
            return Snapshot("new")
        with self.assertRaises(TimeoutError):
            self.wait(capture)

    def test_capture_timeout_is_reported_as_readiness_failure(self):
        def capture(_):
            raise TimeoutError("OCR subprocess timed out")
        with self.assertRaisesRegex(TimeoutError, "UI state not ready"):
            self.wait(capture)

    def test_ocr_fallback_shares_deadline(self):
        class SlowSnapshot:
            def missing(inner, expected, deadline=None):
                self.assertEqual(deadline, 0.25)
                self.clock.now = deadline
                return []
        with self.assertRaises(TimeoutError):
            self.wait(lambda _: SlowSnapshot(), timeout=0.25)

    def test_empty_expectation_rejected(self):
        with self.assertRaises(ValueError):
            self.wait(lambda _: Snapshot("old"), ())

    def test_unstable_frames_respect_deadline(self):
        frames = iter(["old", "new", "old", "new"])
        with self.assertRaises(TimeoutError):
            stable_frame(lambda: next(frames), timeout=0.35,
                         clock=self.clock.monotonic, sleep=self.clock.sleep)
        self.assertEqual(self.clock.now, 0.35)


if __name__ == "__main__":
    unittest.main()
