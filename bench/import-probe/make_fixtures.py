#!/usr/bin/env python3
"""Generate the synthetic probe fixtures used by probe.sh (F02).

Stdlib only, deterministic: the same arguments always write the same bytes.
Usage: make_fixtures.py OUTDIR
Writes:
  two-page.pdf      page 1: 300x200 pt, red and blue filled rectangles
                    page 2: 200x300 pt with /Rotate 90, text "ROTATED"
  slides.fodp       flat ODP, 3 slides; slide 2 is hidden (presentation:visibility)
No user files, no network, no Office install is needed to write these.
"""
import os
import sys


def pdf_bytes(objects):
    """objects: list of bytes bodies; object n is objects[n-1]. Returns a full PDF file."""
    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for i, body in enumerate(objects, start=1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n" % (len(objects) + 1)
    out += b"0000000000 65535 f \n"
    for off in offsets:
        out += b"%010d 00000 n \n" % off
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (
        len(objects) + 1,
        xref,
    )
    return bytes(out)


def stream(content: bytes, extra: bytes = b"") -> bytes:
    return b"<< /Length %d %s>>\nstream\n" % (len(content), extra) + content + b"\nendstream"


def make_pdf() -> bytes:
    page1_content = b"1 0 0 rg 20 20 100 60 re f\n0 0 1 rg 150 100 120 80 re f\n"
    page2_content = b"BT /F1 24 Tf 20 140 Td (ROTATED) Tj ET\n"
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R "
        b"/Resources << /Font << /F1 7 0 R >> >> >>",
        stream(page1_content),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] /Rotate 90 /Contents 6 0 R "
        b"/Resources << /Font << /F1 7 0 R >> >> >>",
        stream(page2_content),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]
    return pdf_bytes(objects)


SLIDE_TEMPLATE = """<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
 xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
 xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
 xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
 xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
 xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
 xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0"
 office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.presentation">
 <office:body>
  <office:presentation>
{pages}
  </office:presentation>
 </office:body>
</office:document>
"""

PAGE = """   <draw:page draw:name="{name}" draw:master-page-name="Default"{vis}>
    <draw:frame svg:x="2cm" svg:y="2cm" svg:width="10cm" svg:height="3cm">
     <draw:text-box><text:p>{text}</text:p></draw:text-box>
    </draw:frame>
   </draw:page>"""


def make_fodp() -> bytes:
    pages = []
    for n, (text, hidden) in enumerate(
        [("VISIBLE ONE", False), ("HIDDEN TWO", True), ("VISIBLE THREE", False)], start=1
    ):
        vis = ' presentation:visibility="hidden"' if hidden else ""
        pages.append(PAGE.format(name="page%d" % n, vis=vis, text=text))
    return SLIDE_TEMPLATE.format(pages="\n".join(pages)).encode("utf-8")


def main(argv):
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    outdir = argv[1]
    os.makedirs(outdir, exist_ok=True)
    with open(os.path.join(outdir, "two-page.pdf"), "wb") as f:
        f.write(make_pdf())
    with open(os.path.join(outdir, "slides.fodp"), "wb") as f:
        f.write(make_fodp())
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
