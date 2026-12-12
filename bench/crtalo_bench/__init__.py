"""Local, reproducible Crtalo drawing-quality benchmark harness.

No model calls happen in this package unless the user explicitly runs
``quality run --confirm-spend`` with their own transport command.
"""

__all__ = ["service", "images", "assertions", "scorecard", "perf", "quality"]
__version__ = "1"
SCHEMA = "crtalo-bench/1"
