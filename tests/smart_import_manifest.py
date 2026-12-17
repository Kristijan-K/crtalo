#!/usr/bin/env python3
"""Verify the Smart Import fixture corpus against tests/smart_import_manifest.json. Standard library only.

Run from the repository root:
    python3 -I tests/smart_import_manifest.py                  regenerate, compare bytes, check every case
    python3 -I tests/smart_import_manifest.py --write-hashes   record input_sha256 after an intended generator change

Exit status is 0 only when every check passes. The expectations are hand-written in the manifest. This
script reads the package XML, PDF objects and sheet XML directly, so it does not reuse the generator's
own helpers to judge its output.
"""
import hashlib
import importlib.util
import json
import pathlib
import posixpath
import re
import sys
import tempfile
import zipfile
import zlib
import xml.etree.ElementTree as ET

sys.dont_write_bytecode = True
ROOT = pathlib.Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "tests" / "smart_import_manifest.json"
FIXTURES = ROOT / "tests" / "fixtures" / "smart_import"
GENERATOR = FIXTURES / "generate.py"

NS_A = "http://schemas.openxmlformats.org/drawingml/2006/main"
NS_P = "http://schemas.openxmlformats.org/presentationml/2006/main"
NS_R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
NS_M = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
NS_PR = "http://schemas.openxmlformats.org/package/2006/relationships"
NS_CT = "http://schemas.openxmlformats.org/package/2006/content-types"
NS_C = "http://schemas.openxmlformats.org/drawingml/2006/chart"

FAILURES = []
PASSES = [0]


def check(cond, message):
    if cond:
        PASSES[0] += 1
    else:
        FAILURES.append(message)


def load_generator():
    spec = importlib.util.spec_from_file_location("smart_import_generate", GENERATOR)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def sha256_file(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def rels_of(zf, part):
    """Relationship map for a part: rId -> resolved part name (internal targets only)."""
    folder = posixpath.dirname(part)
    rels_name = posixpath.join(folder, "_rels", posixpath.basename(part) + ".rels")
    if rels_name not in zf.namelist():
        return {}
    out = {}
    for rel in ET.fromstring(zf.read(rels_name)).iter(f"{{{NS_PR}}}Relationship"):
        if rel.get("TargetMode") == "External":
            continue
        out[rel.get("Id")] = (rel.get("Type"), posixpath.normpath(posixpath.join(folder, rel.get("Target"))))
    return out


# ---------------------------------------------------------------- PPTX

def pptx_text_of(el):
    return "".join(t.text or "" for t in el.iter(f"{{{NS_A}}}t"))


def check_pptx(case, path):
    zf = zipfile.ZipFile(path)
    names = set(zf.namelist())
    check(zf.testzip() is None, f"{case['case']}: zip CRC failure")
    for name in names:
        if name.endswith((".xml", ".rels")):
            try:
                ET.fromstring(zf.read(name))
            except ET.ParseError as exc:
                check(False, f"{case['case']}: {name} is not well-formed XML: {exc}")
    ct = ET.fromstring(zf.read("[Content_Types].xml"))
    defaults = {d.get("Extension").lower() for d in ct.iter(f"{{{NS_CT}}}Default")}
    overrides = {o.get("PartName") for o in ct.iter(f"{{{NS_CT}}}Override")}
    for name in names:
        if name == "[Content_Types].xml":
            continue
        check(("/" + name) in overrides or name.rsplit(".", 1)[-1].lower() in defaults,
              f"{case['case']}: no content type for {name}")
    for name in names:
        if name.endswith(".rels"):
            folder = posixpath.dirname(posixpath.dirname(name))
            for rel in ET.fromstring(zf.read(name)).iter(f"{{{NS_PR}}}Relationship"):
                if rel.get("TargetMode") == "External":
                    continue
                target = posixpath.normpath(posixpath.join(folder, rel.get("Target")))
                check(target in names, f"{case['case']}: {name} points at missing part {target}")

    pres = ET.fromstring(zf.read("ppt/presentation.xml"))
    sz = pres.find(f"{{{NS_P}}}sldSz")
    check([int(sz.get("cx")), int(sz.get("cy"))] == case["slide_size_emu"],
          f"{case['case']}: slide size {sz.attrib} != {case['slide_size_emu']}")
    pres_rels = rels_of(zf, "ppt/presentation.xml")
    sld_ids = [s.get(f"{{{NS_R}}}id") for s in pres.iter(f"{{{NS_P}}}sldId")]
    units = {u["ordinal"]: u for u in case["expected_units"]}
    check(len(sld_ids) == len(case["expected_units"]),
          f"{case['case']}: {len(sld_ids)} slides, manifest has {len(case['expected_units'])}")

    for ordinal, rid in enumerate(sld_ids, start=1):
        unit = units.get(ordinal)
        if unit is None:
            continue
        part = pres_rels[rid][1]
        root = ET.fromstring(zf.read(part))
        hidden = root.get("show") == "0"
        check(hidden == unit["hidden"], f"{case['case']}: ordinal {ordinal} hidden={hidden}, manifest {unit['hidden']}")
        paragraphs = ["".join(t.text or "" for t in p.iter(f"{{{NS_A}}}t")) for p in root.iter(f"{{{NS_A}}}p")]
        for text in unit["visible_strings"]:
            if text:
                check(text in paragraphs, f"{case['case']}: '{text}' missing on ordinal {ordinal} ({part})")
        for text in case.get("must_not_appear", []):
            check(not any(text in p for p in paragraphs), f"{case['case']}: master prompt leaked on ordinal {ordinal}")

        title = ""
        for sp in root.iter(f"{{{NS_P}}}sp"):
            ph = sp.find(f"{{{NS_P}}}nvSpPr/{{{NS_P}}}nvPr/{{{NS_P}}}ph")
            if ph is not None and ph.get("type") in ("title", "ctrTitle"):
                title = pptx_text_of(sp).strip()
                break
        expected_label = unit["label"]
        check((title or f"Slide {ordinal}") == expected_label,
              f"{case['case']}: label '{title or f'Slide {ordinal}'}' != '{expected_label}'")

        slide_rels = rels_of(zf, part)
        notes_entry = next((v for v in slide_rels.values() if v[0].endswith("/notesSlide")), None)
        if unit["notes"] is None:
            check(notes_entry is None, f"{case['case']}: ordinal {ordinal} has notes, manifest says none")
        else:
            check(notes_entry is not None, f"{case['case']}: ordinal {ordinal} has no notes part")
            if notes_entry:
                notes = ET.fromstring(zf.read(notes_entry[1]))
                body = None
                date_text = slide_no = None
                for sp in notes.iter(f"{{{NS_P}}}sp"):
                    ph = sp.find(f"{{{NS_P}}}nvSpPr/{{{NS_P}}}nvPr/{{{NS_P}}}ph")
                    if ph is None:
                        continue
                    if ph.get("type") == "body":
                        body = "\n".join("".join(t.text or "" for t in p.iter(f"{{{NS_A}}}t"))
                                         for p in sp.iter(f"{{{NS_A}}}p"))
                    elif ph.get("type") == "dt":
                        date_text = pptx_text_of(sp)
                    elif ph.get("type") == "sldNum":
                        slide_no = pptx_text_of(sp)
                check(body == unit["notes"], f"{case['case']}: notes {body!r} != {unit['notes']!r}")
                check(not (date_text and date_text in body), f"{case['case']}: date placeholder leaked into notes")
                check(not (slide_no and body and slide_no == body), f"{case['case']}: slide number leaked into notes")

        for obj in unit.get("objects", []):
            if obj.get("kind") != "chart":
                continue
            chart_target = next((v[1] for v in slide_rels.values() if v[0].endswith("/chart")), None)
            if chart_target is None:
                check(False, f"{case['case']}: ordinal {ordinal} has no chart relationship")
                continue
            chart = ET.fromstring(zf.read(chart_target))
            for series, cache in zip(obj["series"], chart.iter(f"{{{NS_C}}}numCache")):
                count = int(cache.find(f"{{{NS_C}}}ptCount").get("val"))
                present = {int(pt.get("idx")) for pt in cache.iter(f"{{{NS_C}}}pt")}
                expected = {i for i, v in enumerate(series["values"]) if v is not None}
                check(count == len(series["values"]) and present == expected,
                      f"{case['case']}: chart cache points {sorted(present)} of {count} != {sorted(expected)}")

        for obj in unit.get("objects", []):
            if obj.get("name") == "Outer group" and "xfrm" in obj:
                grp = next((g for g in root.iter(f"{{{NS_P}}}grpSp")
                            if g.find(f"{{{NS_P}}}nvGrpSpPr/{{{NS_P}}}cNvPr").get("name") == "Outer group"), None)
                if grp is not None:
                    x = grp.find(f"{{{NS_P}}}grpSpPr/{{{NS_A}}}xfrm")
                    off = x.find(f"{{{NS_A}}}off")
                    ext = x.find(f"{{{NS_A}}}ext")
                    cho = x.find(f"{{{NS_A}}}chOff")
                    che = x.find(f"{{{NS_A}}}chExt")
                    got = {"off": [int(off.get("x")), int(off.get("y"))], "ext": [int(ext.get("cx")), int(ext.get("cy"))],
                           "chOff": [int(cho.get("x")), int(cho.get("y"))], "chExt": [int(che.get("cx")), int(che.get("cy"))]}
                    want = {"off": obj["xfrm"]["off_emu"], "ext": obj["xfrm"]["ext_emu"],
                            "chOff": obj["xfrm"]["chOff"], "chExt": obj["xfrm"]["chExt"]}
                    check(got == want, f"{case['case']}: outer group xfrm {got} != {want}")

        for obj in unit.get("objects", []):
            for binding in unit.get("bindings", []):
                if binding["connector"] != obj.get("name"):
                    continue
                cxn = next((c for c in root.iter(f"{{{NS_P}}}cxnSp")
                            if c.find(f"{{{NS_P}}}nvCxnSpPr/{{{NS_P}}}cNvPr").get("name") == obj["name"]), None)
                check(cxn is not None, f"{case['case']}: connector '{obj['name']}' missing")
                if cxn is not None:
                    st = cxn.find(f"{{{NS_P}}}nvCxnSpPr/{{{NS_P}}}cNvCxnSpPr/{{{NS_A}}}stCxn")
                    en = cxn.find(f"{{{NS_P}}}nvCxnSpPr/{{{NS_P}}}cNvCxnSpPr/{{{NS_A}}}endCxn")
                    check(st is not None and en is not None, f"{case['case']}: '{obj['name']}' lost its bindings")
                    if st is not None and en is not None:
                        check((st.get("idx"), en.get("idx")) == (str(binding["start"]["site"]), str(binding["end"]["site"])),
                              f"{case['case']}: '{obj['name']}' sites {st.attrib}, {en.attrib}")
    zf.close()


# ---------------------------------------------------------------- PDF

def pdf_objects(data):
    m = re.search(rb"startxref\s+(\d+)\s+%%EOF", data)
    if not m:
        return None, None
    xref_pos = int(m.group(1))
    check(data[xref_pos:xref_pos + 4] == b"xref", "pdf: startxref does not point at xref")
    parts = data[xref_pos:].split(b"\n", 2)
    total = int(parts[1].split()[1])
    rest = parts[2]
    objs = {}
    for num in range(1, total):
        entry = rest[num * 20:(num + 1) * 20]  # entry 0 is the free head entry
        offset = int(entry[:10])
        check(data[offset:].startswith(f"{num} 0 obj".encode()), f"pdf: xref entry {num} does not point at its object")
        end = data.index(b"endobj", offset)
        objs[num] = data[offset:end]
    return objs, total


def pdf_stream_bytes(obj):
    m = re.search(rb"stream\r?\n(.*)\r?\nendstream", obj, re.S)
    if not m:
        return b""
    raw = m.group(1)
    if b"/FlateDecode" in obj:
        return zlib.decompress(raw)
    return raw


def pdf_box(text, key):
    m = re.search(rb"/" + key + rb"\s*\[([^\]]*)\]", text)
    return [float(v) for v in m.group(1).split()] if m else None


def pdf_scalar(text, key):
    m = re.search(rb"/" + key + rb"\s+([\d.]+)", text)
    return float(m.group(1)) if m else None


def check_pdf(case, path):
    data = path.read_bytes()
    objs, total = pdf_objects(data)
    if objs is None:
        check(False, f"{case['case']}: no startxref")
        return
    pages_num = int(re.search(rb"/Pages\s+(\d+)\s+0 R", objs[1]).group(1))
    kids = [int(k) for k in re.findall(rb"(\d+) 0 R", re.search(rb"/Kids\s*\[([^\]]*)\]", objs[pages_num]).group(1))]
    check(len(kids) == len(case["expected_units"]), f"{case['case']}: {len(kids)} pages, manifest has {len(case['expected_units'])}")
    for unit in case["expected_units"]:
        idx = int(unit["ordinal"]) - 1
        if idx >= len(kids):
            continue
        page = objs[kids[idx]]
        parent = objs[pages_num]
        for key in ("MediaBox", "CropBox", "Rotate"):
            own = re.search(rb"/" + key.encode(), page)
            inherited_here = re.search(rb"/" + key.encode(), parent)
            if unit.get("inherited") and key in unit["inherited"]:
                check(own is None and inherited_here is not None,
                      f"{case['case']}: {key} on page {unit['ordinal']} should be inherited from Pages")
        mb = pdf_box(page, b"MediaBox") or pdf_box(parent, b"MediaBox")
        cb = pdf_box(page, b"CropBox") or pdf_box(parent, b"CropBox") or mb
        rotate = pdf_scalar(page, b"Rotate")
        if rotate is None:
            rotate = pdf_scalar(parent, b"Rotate") or 0
        rotate = int(rotate) % 360
        uu = pdf_scalar(page, b"UserUnit") or 1.0
        check(mb == unit["mediabox"], f"{case['case']}: page {unit['ordinal']} MediaBox {mb} != {unit['mediabox']}")
        check(cb == unit["cropbox"], f"{case['case']}: page {unit['ordinal']} CropBox {cb} != {unit['cropbox']}")
        check(rotate == unit["rotate"], f"{case['case']}: page {unit['ordinal']} Rotate {rotate} != {unit['rotate']}")
        check(float(uu) == float(unit["user_unit"]), f"{case['case']}: page {unit['ordinal']} UserUnit {uu}")
        w, h = cb[2] - cb[0], cb[3] - cb[1]
        dw, dh = (w, h) if rotate in (0, 180) else (h, w)
        extent = [dw * float(uu), dh * float(uu)]
        check(all(abs(a - b) <= 0.1 for a, b in zip(extent, unit["extent_pt"])),
              f"{case['case']}: page {unit['ordinal']} display extent {extent} != {unit['extent_pt']}")

        content = b""
        cm = re.search(rb"/Contents\s+(\d+) 0 R", page)
        if cm:
            content += pdf_stream_bytes(objs[int(cm.group(1))])
        xobjects = re.search(rb"/XObject\s*<<(.*?)>>", page, re.S)
        for xnum in re.findall(rb"/\w+ (\d+) 0 R", xobjects.group(1) if xobjects else b""):
            content += b"\n" + pdf_stream_bytes(objs[int(xnum)])
        for text in unit["visible_strings"]:
            if text:
                check(text.encode("cp1252") in content, f"{case['case']}: '{text}' not drawn on page {unit['ordinal']}")
        for text in unit.get("must_not_appear", []):
            check(text.encode("cp1252") in content,
                  f"{case['case']}: hazard '{text}' is not in page {unit['ordinal']}; the fixture no longer tests it")
    return


# ---------------------------------------------------------------- XLSX

def col_index(letters):
    n = 0
    for ch in letters:
        n = n * 26 + ord(ch) - 64
    return n


def cell_ref(addr):
    m = re.match(r"([A-Z]+)(\d+)$", addr)
    return col_index(m.group(1)), int(m.group(2))


def check_xlsx(case, path):
    zf = zipfile.ZipFile(path)
    check(zf.testzip() is None, f"{case['case']}: zip CRC failure")
    wb = ET.fromstring(zf.read("xl/workbook.xml"))
    pr = wb.find(f"{{{NS_M}}}workbookPr")
    date1904 = pr is not None and pr.get("date1904") in ("1", "true")
    check(date1904 == (case["date_system"] == "1904"), f"{case['case']}: date system mismatch")
    sheets = [(s.get("name"), s.get("state") or "visible", s.get(f"{{{NS_R}}}id")) for s in wb.iter(f"{{{NS_M}}}sheet")]
    wb_rels = rels_of(zf, "xl/workbook.xml")
    sst = []
    if "xl/sharedStrings.xml" in zf.namelist():
        for si in ET.fromstring(zf.read("xl/sharedStrings.xml")).iter(f"{{{NS_M}}}si"):
            sst.append("".join(t.text or "" for t in si.iter(f"{{{NS_M}}}t")))
    def sheet_name(unit):
        return unit.get("label") or unit["key"].split(":", 1)[1]

    units_by_label = {sheet_name(u): u for u in case["expected_units"]}
    check([s[0] for s in sheets] == [sheet_name(u) for u in case["expected_units"]],
          f"{case['case']}: sheet order {[s[0] for s in sheets]}")
    for name, state, rid in sheets:
        unit = units_by_label.get(name)
        if unit is None:
            continue
        expected_state = unit.get("state", "hidden" if unit.get("hidden") else "visible")
        check(state == expected_state, f"{case['case']}: sheet '{name}' state {state} != {expected_state}")
        sheet = ET.fromstring(zf.read(wb_rels[rid][1]))
        cells = {}
        for row in sheet.iter(f"{{{NS_M}}}row"):
            for c in row.iter(f"{{{NS_M}}}c"):
                cells[c.get("r")] = c
        populated = {a: c for a, c in cells.items()
                     if any(child.tag in (f"{{{NS_M}}}v", f"{{{NS_M}}}is", f"{{{NS_M}}}f") for child in c)}
        if "populated_cells" in unit:
            check(len(populated) == unit["populated_cells"],
                  f"{case['case']}: '{name}' populated {len(populated)} != {unit['populated_cells']}")
        if "merged" in unit:
            merges = [m.get("ref") for m in sheet.iter(f"{{{NS_M}}}mergeCell")]
            check(merges == unit["merged"], f"{case['case']}: '{name}' merges {merges}")
        if "hidden_rows" in unit:
            hidden = sorted(int(r.get("r")) for r in sheet.iter(f"{{{NS_M}}}row") if r.get("hidden") == "1")
            check(hidden == unit["hidden_rows"], f"{case['case']}: '{name}' hidden rows {hidden}")
            if "hidden_rows_populated_cells" in unit:
                count = sum(1 for a in populated if cell_ref(a)[1] in hidden)
                check(count == unit["hidden_rows_populated_cells"], f"{case['case']}: hidden row cells {count}")
        if "hidden_columns" in unit:
            hidden_cols = []
            for col in sheet.iter(f"{{{NS_M}}}col"):
                if col.get("hidden") == "1":
                    for i in range(int(col.get("min")), int(col.get("max")) + 1):
                        hidden_cols.append(col_letters(i))
            check(hidden_cols == unit["hidden_columns"], f"{case['case']}: '{name}' hidden columns {hidden_cols}")
            if "hidden_column_populated_cells" in unit:
                count = sum(1 for a in populated if re.match(r"[A-Z]+", a).group(0) in unit["hidden_columns"])
                check(count == unit["hidden_column_populated_cells"], f"{case['case']}: hidden column cells {count}")
        if "grid" in unit and populated:
            max_col = max(cell_ref(a)[0] for a in populated)
            max_row = max(cell_ref(a)[1] for a in populated)
            check((max_col, max_row) == (unit["grid"]["cols"], unit["grid"]["rows"]),
                  f"{case['case']}: '{name}' grid {max_col}x{max_row} != {unit['grid']}")
        if "last_populated" in unit:
            last = max(populated, key=lambda a: (cell_ref(a)[1], cell_ref(a)[0]))
            check(last == unit["last_populated"], f"{case['case']}: '{name}' last populated {last}")
        if "dimension_stale" in unit:
            dim = sheet.find(f"{{{NS_M}}}dimension")
            check(dim is not None and dim.get("ref") == unit["dimension_stale"],
                  f"{case['case']}: '{name}' dimension {dim.get('ref') if dim is not None else None}")
        for addr, want in unit.get("raw", {}).items():
            c = cells.get(addr)
            if c is None:
                check(False, f"{case['case']}: '{name}' {addr} missing")
                continue
            v = c.find(f"{{{NS_M}}}v")
            f = c.find(f"{{{NS_M}}}f")
            if isinstance(want, dict) and "formula" in want:
                check(f is not None and f.text == want["formula"],
                      f"{case['case']}: {addr} formula {f.text if f is not None else None}")
                if want.get("cached") is None:
                    check(v is None, f"{case['case']}: {addr} should have no cached result")
                elif isinstance(want["cached"], str):
                    check(v is not None and c.get("t") == "str" and v.text == want["cached"],
                          f"{case['case']}: {addr} cached string")
                else:
                    check(v is not None and abs(float(v.text) - float(want["cached"])) < 1e-9,
                          f"{case['case']}: {addr} cached value")
            elif isinstance(want, dict) and "error" in want:
                check(c.get("t") == "e" and v is not None and v.text == want["error"], f"{case['case']}: {addr} error token")
            elif isinstance(want, bool):
                check(c.get("t") == "b" and v is not None and (v.text == "1") == want, f"{case['case']}: {addr} boolean")
            elif isinstance(want, (int, float)):
                check(v is not None and c.get("t") in (None, "n") and abs(float(v.text) - want) < 1e-9,
                      f"{case['case']}: {addr} number {v.text if v is not None else None} != {want}")
            else:
                text = None
                if c.get("t") == "s" and v is not None:
                    text = sst[int(v.text)]
                elif c.get("t") == "inlineStr":
                    text = "".join(t.text or "" for t in c.iter(f"{{{NS_M}}}t"))
                elif c.get("t") == "str" and v is not None:
                    text = v.text
                check(text == want, f"{case['case']}: {addr} text {text!r} != {want!r}")
        if "total_utf8_bytes" in unit:
            total = 0
            for a in populated:
                c = populated[a]
                if c.get("t") == "s":
                    total += len(sst[int(c.find(f"{{{NS_M}}}v").text)].encode("utf-8"))
            check(total == unit["total_utf8_bytes"], f"{case['case']}: '{name}' text bytes {total}")
        if "last_value" in unit:
            last = populated.get(unit["last_populated"])
            value = sst[int(last.find(f"{{{NS_M}}}v").text)] if last is not None and last.get("t") == "s" else None
            check(value == unit["last_value"], f"{case['case']}: last value {value!r}")
        if "tables" in unit:
            sheet_rels = rels_of(zf, wb_rels[rid][1])
            table_parts = [v[1] for v in sheet_rels.values() if v[0].endswith("/table")]
            check(len(table_parts) == len(unit["tables"]), f"{case['case']}: '{name}' table count")
            for want, tpart in zip(unit["tables"], table_parts):
                t = ET.fromstring(zf.read(tpart))
                check(t.get("name") == want["name"] and t.get("ref") == want["ref"],
                      f"{case['case']}: table {t.get('name')} {t.get('ref')}")
                cols = [tc.get("name") for tc in t.iter(f"{{{NS_M}}}tableColumn")]
                check(cols == want["columns"], f"{case['case']}: table columns {cols}")
        if "chart" in unit:
            sheet_rels = rels_of(zf, wb_rels[rid][1])
            drawings = [v[1] for v in sheet_rels.values() if v[0].endswith("/drawing")]
            check(len(drawings) == 1, f"{case['case']}: '{name}' drawing count {len(drawings)}")
            if drawings:
                drw = ET.fromstring(zf.read(drawings[0]))
                anchor = drw.find("{http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing}twoCellAnchor")
                fr = anchor.find("{http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing}from")
                to = anchor.find("{http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing}to")
                got_from = [int(fr.find("{http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing}col").text),
                            int(fr.find("{http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing}row").text)]
                got_to = [int(to.find("{http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing}col").text),
                          int(to.find("{http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing}row").text)]
                check(got_from == [unit["chart"]["anchor_from"]["col"], unit["chart"]["anchor_from"]["row"]]
                      and got_to == [unit["chart"]["anchor_to"]["col"], unit["chart"]["anchor_to"]["row"]],
                      f"{case['case']}: chart anchor {got_from}->{got_to}")
                chart_rel = rels_of(zf, drawings[0])
                chart = ET.fromstring(zf.read(next(v[1] for v in chart_rel.values() if v[0].endswith("/chart"))))
                cats = [pt.find(f"{{{NS_C}}}v").text
                        for cat in chart.iter(f"{{{NS_C}}}cat") for pt in cat.iter(f"{{{NS_C}}}pt")]
                vals = [float(pt.find(f"{{{NS_C}}}v").text)
                        for val in chart.iter(f"{{{NS_C}}}val") for pt in val.iter(f"{{{NS_C}}}pt")]
                check(cats == unit["chart"]["categories"], f"{case['case']}: chart categories {cats}")
                check(vals == [float(v) for v in unit["chart"]["values"]], f"{case['case']}: chart cached values {vals}")
                plot_only = chart.find(f"{{{NS_C}}}chart/{{{NS_C}}}plotVisOnly")
                check(plot_only is not None and (plot_only.get("val") in ("1", "true")) == unit["chart"]["plot_visible_only"],
                      f"{case['case']}: chart plotVisOnly")
    zf.close()


def col_letters(n):
    s = ""
    while n:
        n, r = divmod(n - 1, 26)
        s = chr(65 + r) + s
    return s


# ---------------------------------------------------------------- main

def main(argv):
    write = "--write-hashes" in argv
    gen = load_generator()
    manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
    with tempfile.TemporaryDirectory() as tmp:
        generated = gen.generate(tmp)
        for name, digest in generated.items():
            checked_in = FIXTURES / name
            check(checked_in.exists(), f"missing checked-in fixture {name}; run the generator")
            if checked_in.exists():
                check(sha256_file(checked_in) == digest, f"{name}: checked-in bytes differ from a fresh generator run")
        for case in manifest["cases"]:
            name = pathlib.Path(case["fixture"]).name
            path = ROOT / case["fixture"]
            if not path.exists():
                check(False, f"{case['case']}: {case['fixture']} missing")
                continue
            if write:
                case["input_sha256"] = sha256_file(path)
            else:
                check(case["input_sha256"] == sha256_file(path), f"{case['case']}: input_sha256 does not match {name}")
            if case["format"] == "pptx":
                check_pptx(case, path)
            elif case["format"] == "pdf":
                check_pdf(case, path)
            elif case["format"] == "xlsx":
                check_xlsx(case, path)
            else:
                check(False, f"{case['case']}: unknown format {case['format']}")
    if write:
        MANIFEST.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        print(f"wrote input_sha256 for {len(manifest['cases'])} cases")
    for failure in FAILURES:
        print("FAIL", failure)
    print(f"{PASSES[0]} checks passed, {len(FAILURES)} failed")
    return 1 if FAILURES else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
