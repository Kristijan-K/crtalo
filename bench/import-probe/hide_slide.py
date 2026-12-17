#!/usr/bin/env python3
"""Mark one slide of a .pptx hidden (`<p:sld show="0">`), writing a new file (F02 probe helper).

LibreOffice's FODP import ignores `presentation:visibility`, so the hidden fixture is made by
editing the package it wrote. Stdlib only. Usage: hide_slide.py SRC.pptx DST.pptx SLIDE_NUMBER
SLIDE_NUMBER is 1-based and maps to ppt/slides/slideN.xml, which is how LibreOffice names slides.
"""
import sys
import zipfile


def main(argv):
    if len(argv) != 4:
        print(__doc__, file=sys.stderr)
        return 2
    src, dst, number = argv[1], argv[2], int(argv[3])
    target = "ppt/slides/slide%d.xml" % number
    with zipfile.ZipFile(src) as zin, zipfile.ZipFile(dst, "w", zipfile.ZIP_DEFLATED) as zout:
        seen = False
        for info in zin.infolist():
            data = zin.read(info.filename)
            if info.filename == target:
                text = data.decode("utf-8")
                if "<p:sld " not in text:
                    print("no <p:sld> root in %s" % target, file=sys.stderr)
                    return 1
                data = text.replace("<p:sld ", '<p:sld show="0" ', 1).encode("utf-8")
                seen = True
            zout.writestr(info, data)
    if not seen:
        print("%s not found in %s" % (target, src), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
