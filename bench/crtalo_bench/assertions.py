"""A tiny JSON-assertion language for fixture/example expectations.

An assertion is {"path": "document.elements", "op": "ge", "value": 4}.
Paths resolve against a context dict with roots such as ``document`` (the
saved .rune-canvas.json), ``results`` (per-call tool results) and ``meta``
(counts collected by the runner). Supported path syntax: dot-separated keys,
``[n]`` indexes and ``[*]`` wildcards (which collect a list).

Ops: eq, ne, ge, le, gt, lt, contains (substring or list membership),
exists, not_exists, is_type (value is a JSON type name).
"""
import re

MISSING = object()
_TOKEN = re.compile(r"([^.\[\]]+)|\[(-?\d+)\]|\[\*\]")


def resolve(context, path):
    current = [context]
    for name, index in _TOKEN.findall(path):
        nxt = []
        for value in current:
            if name:
                if isinstance(value, dict) and name in value:
                    nxt.append(value[name])
            elif index != "":
                i = int(index)
                if isinstance(value, list) and -len(value) <= i < len(value):
                    nxt.append(value[i])
            else:  # [*]
                if isinstance(value, list):
                    nxt.extend(value)
                elif isinstance(value, dict):
                    nxt.extend(value.values())
        current = nxt
        if not current:
            break
    if not current:
        return MISSING
    # A single [*] (or a path that only ever branched once) flattens to a list
    # only when the path contained a wildcard.
    if "[*]" in path:
        return current
    return current[0]


_TYPE_CHECKS = {
    "string": lambda v: isinstance(v, str),
    "number": lambda v: isinstance(v, (int, float)) and not isinstance(v, bool),
    "integer": lambda v: isinstance(v, int) and not isinstance(v, bool),
    "boolean": lambda v: isinstance(v, bool),
    "array": lambda v: isinstance(v, list),
    "object": lambda v: isinstance(v, dict),
    "null": lambda v: v is None,
}


def _contains(actual, value):
    if isinstance(actual, str) and isinstance(value, str):
        return value in actual
    if isinstance(actual, list):
        return value in actual
    if isinstance(actual, dict):
        return value in actual
    return False


def _apply(actual, op, value):
    if op == "exists":
        return actual is not MISSING
    if op == "not_exists":
        return actual is MISSING
    if actual is MISSING:
        return False
    if op == "eq":
        return actual == value
    if op == "ne":
        return actual != value
    if op == "ge":
        return actual >= value
    if op == "le":
        return actual <= value
    if op == "gt":
        return actual > value
    if op == "lt":
        return actual < value
    if op == "contains":
        return _contains(actual, value)
    if op == "is_type":
        check = _TYPE_CHECKS.get(value)
        return bool(check and check(actual))
    raise ValueError(f"unknown assertion op: {op}")


def check_assertions(assertions, context):
    """Return a list of {path, op, value, passed, actual, message} dicts.

    ``actual`` is None when the path did not resolve.
    """
    out = []
    for a in assertions or []:
        if not isinstance(a, dict) or "path" not in a or "op" not in a:
            out.append({"path": str(a), "op": None, "passed": False,
                        "actual": None, "message": "assertion needs path and op"})
            continue
        actual = resolve(context, a["path"])
        try:
            passed = _apply(actual, a["op"], a.get("value"))
        except Exception as exc:  # wrong types etc. are failures, not crashes
            passed = False
        shown = None if actual is MISSING else actual
        size_note = ""
        if isinstance(shown, (list, dict)) and len(str(shown)) > 200:
            size_note = " (truncated)"
            shown = str(shown)[:200]
        out.append({"path": a["path"], "op": a["op"], "value": a.get("value"),
                    "passed": bool(passed), "actual": shown,
                    "message": "" if passed else f"{a['path']} {a['op']} {a.get('value')!r} failed (actual: {shown!r}{size_note})"})
    return out
