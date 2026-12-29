"""Wait for a specific UI state without depending on X11 or Tesseract."""

import time


def wait_for_text(capture, expect, timeout=10.0, interval=0.2, *,
                  clock=time.monotonic, sleep=time.sleep):
    """Poll fresh OCR snapshots until all expected text is present.

    capture(deadline) returns an OCR snapshot with missing(expect, deadline).
    The capture and OCR fallback must honour the same monotonic deadline.
    """
    if timeout <= 0 or interval <= 0:
        raise ValueError("timeout and interval must be positive")
    expect = tuple(expect)
    if not expect:
        raise ValueError("readiness requires expected text")
    deadline = clock() + timeout
    missing = list(expect)
    while clock() < deadline:
        try:
            snapshot = capture(deadline)
            missing = snapshot.missing(expect, deadline=deadline)
        except TimeoutError:
            break
        if clock() >= deadline:
            break
        if not missing:
            return snapshot
        sleep(min(interval, max(0, deadline - clock())))
    raise TimeoutError(
        f"UI state not ready within {timeout:g}s; "
        f"last missing OCR text: {', '.join(repr(p) for p in missing) or '(none)'}"
    )


def stable_frame(grab, timeout=5.0, *, clock=time.monotonic, sleep=time.sleep):
    """Wait for two equal frames; fail visibly instead of OCRing an animation."""
    deadline = clock() + timeout
    previous = None
    while clock() < deadline:
        sleep(min(0.2, max(0, deadline - clock())))
        if clock() >= deadline:
            break
        frame = grab()
        if clock() >= deadline:
            break
        if frame == previous:
            return frame
        previous = frame
    raise TimeoutError(f"UI did not settle within {timeout:g}s")
