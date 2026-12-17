#!/usr/bin/env python3
"""Deterministic synthetic Smart Import fixtures (Python standard library only).

Usage: python3 -I tests/fixtures/smart_import/generate.py [OUTDIR]
OUTDIR defaults to this directory. Output bytes depend only on this file (SEED, FIXED_DATE) and the
zlib build. Everything here is invented: no client data, no names, no e-mail, no Office or PDF tools.
The expected results live in tests/smart_import_manifest.json, written by hand from the spec, not
derived from this file, so a generator bug shows up as a failing check instead of being copied.
"""
import hashlib
import io
import pathlib
import random
import struct
import sys
import zipfile
import zlib
from xml.sax.saxutils import escape

SEED = 20261217
FIXED_DATE = (2026, 12, 17, 0, 0, 0)
HERE = pathlib.Path(__file__).resolve().parent

XML_HEAD = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
NS_A = "http://schemas.openxmlformats.org/drawingml/2006/main"
NS_R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
NS_P = "http://schemas.openxmlformats.org/presentationml/2006/main"
NS_PR = "http://schemas.openxmlformats.org/package/2006/relationships"
NS_CT = "http://schemas.openxmlformats.org/package/2006/content-types"
NS_C = "http://schemas.openxmlformats.org/drawingml/2006/chart"
NS_MAIN = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
NS_XDR = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/"
NS_DECL = f'xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"'
CT_PKG = "application/vnd.openxmlformats-package.relationships+xml"


def esc(text):
    return escape(str(text), {'"': "&quot;"})


# ---------------------------------------------------------------- package helpers

def zip_bytes(parts):
    """parts: (name, bytes) in write order. Fixed timestamps and modes keep the archive reproducible."""
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for name, data in parts:
            info = zipfile.ZipInfo(name, FIXED_DATE)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o644 << 16
            zf.writestr(info, data)
    return buf.getvalue()


def shuffled(names):
    """A fixed, non-alphabetical write order (OPC does not require one), so readers cannot rely on it."""
    return sorted(names, key=lambda n: hashlib.sha256(n.encode()).hexdigest())


def rels_xml(rels):
    """rels: (rId, type, target). A bare type name is expanded to the officeDocument relationship URI."""
    body = "".join(
        f'<Relationship Id="{rid}" Type="{t if t.startswith("http") else REL + t}" Target="{esc(tg)}"/>'
        for rid, t, tg in rels
    )
    return (XML_HEAD + f'<Relationships xmlns="{NS_PR}">{body}</Relationships>').encode()


def content_types_xml(defaults, overrides):
    d = "".join(f'<Default Extension="{e}" ContentType="{c}"/>' for e, c in defaults)
    o = "".join(f'<Override PartName="{p}" ContentType="{c}"/>' for p, c in overrides)
    return (XML_HEAD + f'<Types xmlns="{NS_CT}">{d}{o}</Types>').encode()


def png_bytes(w, h, pixel):
    raw = bytearray()
    for y in range(h):
        raw.append(0)
        for x in range(w):
            raw.extend(pixel(x, y))

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
            + chunk(b"IEND", b""))


def logo_png():
    return png_bytes(32, 16, lambda x, y: (31, 58, 95) if (x // 8) % 2 == 0 else (46, 117, 182))


def photo_png():
    return png_bytes(64, 48, lambda x, y: (x * 4, 255 - y * 5, 128))


def crop_png():
    return png_bytes(40, 30, lambda x, y: (255 - x * 6, y * 8, 200))


# ---------------------------------------------------------------- PPTX

EMU_SLIDE_CX, EMU_SLIDE_CY = 12192000, 6858000
FILL_ACCENT = '<a:solidFill><a:schemeClr val="accent1"/></a:solidFill>'
FILL_GOLD = '<a:solidFill><a:srgbClr val="FFC000"/></a:solidFill>'
FILL_CARD = '<a:solidFill><a:srgbClr val="DDEBF7"/></a:solidFill>'
LINE_NAVY = '<a:ln w="25400"><a:solidFill><a:srgbClr val="1F3A5F"/></a:solidFill></a:ln>'
LINE_DASH_ARROW = ('<a:ln w="19050"><a:solidFill><a:srgbClr val="333333"/></a:solidFill>'
                   '<a:prstDash val="dash"/><a:tailEnd type="triangle"/></a:ln>')
NVGRP = ('<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>'
         '<p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/>'
         '<a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>')


def xfrm(box, rot=0, flip_h=False, flip_v=False, tag="a:xfrm"):
    x, y, cx, cy = box
    attrs = (f' rot="{rot}"' if rot else "") + (' flipH="1"' if flip_h else "") + (' flipV="1"' if flip_v else "")
    return f'<{tag}{attrs}><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></{tag}>'


def run(text, *, b=False, font=None):
    attrs = ' lang="en-US"' + (' b="1"' if b else "")
    inner = f'<a:latin typeface="{font}"/>' if font else ""
    return f'<a:r><a:rPr{attrs} dirty="0">{inner}</a:rPr><a:t>{esc(text)}</a:t></a:r>'


def para(*runs, algn=None, numbered=False, empty=False):
    if empty:
        return '<a:p><a:endParaRPr lang="en-US" dirty="0"/></a:p>'
    attrs = (f' algn="{algn}"' if algn else "")
    inner = ""
    if numbered:
        attrs = ' marL="457200" indent="-457200"' + attrs
        inner = '<a:buFont typeface="+mj-lt"/><a:buAutoNum type="arabicPeriod"/>'
    ppr = f"<a:pPr{attrs}>{inner}</a:pPr>" if (attrs or inner) else ""
    return f"<a:p>{ppr}{''.join(runs)}</a:p>"


def sp(sid, name, box, *, geom="rect", fill="", line="", paras=None, ph=None, rot=0,
       flip_h=False, flip_v=False, body="", txbox=False):
    if ph:
        cnv = '<p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>'
        nvpr = f"<p:nvPr><p:ph {ph}/></p:nvPr>"
    else:
        cnv = '<p:cNvSpPr txBox="1"/>' if txbox else "<p:cNvSpPr/>"
        nvpr = "<p:nvPr/>"
    if box is None:
        sppr = "<p:spPr/>"
    else:
        sppr = (f'<p:spPr>{xfrm(box, rot, flip_h, flip_v)}<a:prstGeom prst="{geom}"><a:avLst/></a:prstGeom>'
                f'{fill}{line}</p:spPr>')
    tx = ""
    if paras is not None:
        tx = f'<p:txBody><a:bodyPr{body}/><a:lstStyle/>{"".join(paras)}</p:txBody>'
    return f'<p:sp><p:nvSpPr><p:cNvPr id="{sid}" name="{esc(name)}"/>{cnv}{nvpr}</p:nvSpPr>{sppr}{tx}</p:sp>'


def cxn(sid, name, box, geom, *, st=None, end=None, line="", flip_v=False):
    st_xml = f'<a:stCxn id="{st[0]}" idx="{st[1]}"/>' if st else ""
    end_xml = f'<a:endCxn id="{end[0]}" idx="{end[1]}"/>' if end else ""
    return (f'<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="{sid}" name="{esc(name)}"/>'
            f'<p:cNvCxnSpPr>{st_xml}{end_xml}</p:cNvCxnSpPr><p:nvPr/></p:nvCxnSpPr>'
            f'<p:spPr>{xfrm(box, flip_v=flip_v)}<a:prstGeom prst="{geom}"><a:avLst/></a:prstGeom>{line}</p:spPr></p:cxnSp>')


def pic(pid, name, rid, box, crop=None):
    src = ""
    if crop:
        src = "<a:srcRect " + " ".join(f'{k}="{v}"' for k, v in crop.items()) + "/>"
    return (f'<p:pic><p:nvPicPr><p:cNvPr id="{pid}" name="{esc(name)}"/>'
            f'<p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr>'
            f'<p:blipFill><a:blip r:embed="{rid}"/>{src}<a:stretch><a:fillRect/></a:stretch></p:blipFill>'
            f'<p:spPr>{xfrm(box)}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>')


def group(gid, name, box, choff, chext, children, rot=0, flip_h=False):
    x, y, cx, cy = box
    attrs = (f' rot="{rot}"' if rot else "") + (' flipH="1"' if flip_h else "")
    xf = (f'<a:xfrm{attrs}><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/>'
          f'<a:chOff x="{choff[0]}" y="{choff[1]}"/><a:chExt cx="{chext[0]}" cy="{chext[1]}"/></a:xfrm>')
    return (f'<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{gid}" name="{esc(name)}"/><p:cNvGrpSpPr/><p:nvPr/>'
            f'</p:nvGrpSpPr><p:grpSpPr>{xf}</p:grpSpPr>{"".join(children)}</p:grpSp>')


def table_frame(fid, name, box, widths, rows):
    grid = "".join(f'<a:gridCol w="{w}"/>' for w in widths)
    trs = []
    for row in rows:
        tcs = []
        for text, attrs in row:
            body = para(run(text)) if text else para(empty=True)
            tcs.append(f'<a:tc{attrs}><a:txBody><a:bodyPr/><a:lstStyle/>{body}</a:txBody><a:tcPr/></a:tc>')
        trs.append(f'<a:tr h="370840">{"".join(tcs)}</a:tr>')
    x, y, cx, cy = box
    return (f'<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{fid}" name="{esc(name)}"/>'
            f'<p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>'
            f'<p:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></p:xfrm>'
            f'<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">'
            f'<a:tbl><a:tblPr firstRow="1" bandRow="1"/><a:tblGrid>{grid}</a:tblGrid>{"".join(trs)}</a:tbl>'
            f'</a:graphicData></a:graphic></p:graphicFrame>')


def chart_frame(fid, name, rid, box):
    x, y, cx, cy = box
    return (f'<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{fid}" name="{esc(name)}"/>'
            f'<p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>'
            f'<p:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></p:xfrm>'
            f'<a:graphic><a:graphicData uri="{NS_C}"><c:chart xmlns:c="{NS_C}" r:id="{rid}"/>'
            f'</a:graphicData></a:graphic></p:graphicFrame>')


def chart_xml(series, name_ref, cat_ref, cats, val_ref, vals, *, plot_vis_only=True, fmt="General"):
    """Bar chart with cached values only. vals may hold None: that point is omitted, not written as 0."""
    cat_pts = "".join(f'<c:pt idx="{i}"><c:v>{esc(c)}</c:v></c:pt>' for i, c in enumerate(cats))
    val_pts = "".join(f'<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>' for i, v in enumerate(vals) if v is not None)
    return (XML_HEAD
            + f'<c:chartSpace xmlns:c="{NS_C}" xmlns:a="{NS_A}" xmlns:r="{NS_R}">'
            '<c:roundedCorners val="0"/><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:layout/>'
            '<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/>'
            '<c:ser><c:idx val="0"/><c:order val="0"/>'
            f'<c:tx><c:strRef><c:f>{name_ref}</c:f><c:strCache><c:ptCount val="1"/>'
            f'<c:pt idx="0"><c:v>{esc(series)}</c:v></c:pt></c:strCache></c:strRef></c:tx>'
            f'<c:cat><c:strRef><c:f>{cat_ref}</c:f><c:strCache><c:ptCount val="{len(cats)}"/>{cat_pts}'
            '</c:strCache></c:strRef></c:cat>'
            f'<c:val><c:numRef><c:f>{val_ref}</c:f><c:numCache><c:formatCode>{esc(fmt)}</c:formatCode>'
            f'<c:ptCount val="{len(vals)}"/>{val_pts}</c:numCache></c:numRef></c:val></c:ser>'
            '<c:gapWidth val="150"/><c:axId val="111"/><c:axId val="222"/></c:barChart>'
            '<c:catAx><c:axId val="111"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/>'
            '<c:axPos val="b"/><c:crossAx val="222"/><c:crosses val="autoZero"/><c:auto val="1"/>'
            '<c:lblAlgn val="ctr"/><c:lblOffset val="100"/></c:catAx>'
            '<c:valAx><c:axId val="222"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/>'
            '<c:axPos val="l"/><c:crossAx val="111"/><c:crosses val="autoZero"/></c:valAx>'
            '</c:plotArea>'
            f'<c:plotVisOnly val="{1 if plot_vis_only else 0}"/><c:dispBlanksAs val="gap"/></c:chart>'
            '</c:chartSpace>').encode()


def theme_xml(name):
    colours = [("dk1", "000000"), ("lt1", "FFFFFF"), ("dk2", "1F3A5F"), ("lt2", "EEF2F7"),
               ("accent1", "2E75B6"), ("accent2", "C55A11"), ("accent3", "70AD47"),
               ("accent4", "FFC000"), ("accent5", "7030A0"), ("accent6", "00B0F0"),
               ("hlink", "0563C1"), ("folHlink", "954F72")]
    clr = "".join(f'<a:{k}><a:srgbClr val="{v}"/></a:{k}>' for k, v in colours)
    fills = '<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>'
    lines = ('<a:ln w="9525" cap="flat" cmpd="sng" algn="ctr"><a:solidFill><a:schemeClr val="phClr"/>'
             '</a:solidFill><a:prstDash val="solid"/></a:ln>')
    effects = "<a:effectStyle><a:effectLst/></a:effectStyle>"
    return (XML_HEAD + f'<a:theme xmlns:a="{NS_A}" name="{name}"><a:themeElements>'
            f'<a:clrScheme name="{name}">{clr}</a:clrScheme>'
            f'<a:fontScheme name="{name}"><a:majorFont><a:latin typeface="Georgia"/><a:ea typeface=""/>'
            '<a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="Arial"/><a:ea typeface=""/>'
            '<a:cs typeface=""/></a:minorFont></a:fontScheme>'
            f'<a:fmtScheme name="{name}"><a:fillStyleLst>{fills * 3}</a:fillStyleLst>'
            f'<a:lnStyleLst>{lines * 3}</a:lnStyleLst><a:effectStyleLst>{effects * 3}</a:effectStyleLst>'
            f'<a:bgFillStyleLst>{fills * 3}</a:bgFillStyleLst></a:fmtScheme>'
            '</a:themeElements></a:theme>').encode()


CLRMAP = ('<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" '
          'accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" '
          'folHlink="folHlink"/>')


def master_xml():
    shapes = [
        sp(2, "Title Placeholder 1", (838200, 365125, 10515600, 1325563), ph='type="title"',
           paras=[para(run("Click to edit Master title style"))]),
        sp(3, "Text Placeholder 2", (838200, 1825625, 10515600, 4351338), ph='type="body" idx="1"',
           paras=[para(run("Click to edit Master text styles"))]),
        pic(4, "Master logo", "rId4", (10972800, 228600, 914400, 457200)),
    ]
    title_style = ('<p:titleStyle><a:lvl1pPr algn="l"><a:defRPr sz="4000"><a:solidFill>'
                   '<a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mj-lt"/></a:defRPr></a:lvl1pPr>'
                   '</p:titleStyle>')
    body_style = ('<p:bodyStyle><a:lvl1pPr marL="342900" indent="-342900"><a:buFont typeface="Arial"/>'
                  '<a:buChar char="&#8226;"/><a:defRPr sz="2400"/></a:lvl1pPr></p:bodyStyle>')
    other_style = '<p:otherStyle><a:lvl1pPr><a:defRPr sz="1800"/></a:lvl1pPr></p:otherStyle>'
    return (XML_HEAD + f'<p:sldMaster {NS_DECL}><p:cSld><p:bg><p:bgPr><a:solidFill>'
            '<a:srgbClr val="FFFFFF"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>'
            f'<p:spTree>{NVGRP}{"".join(shapes)}</p:spTree></p:cSld>{CLRMAP}'
            '<p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/>'
            '<p:sldLayoutId id="2147483650" r:id="rId2"/></p:sldLayoutIdLst>'
            f'<p:txStyles>{title_style}{body_style}{other_style}</p:txStyles></p:sldMaster>').encode()


def layout_xml(number):
    if number == 1:
        shapes = [
            sp(2, "Title 1", (838200, 365125, 10515600, 1325563), ph='type="title"',
               paras=[para(run("Click to edit Master title style"))]),
            sp(3, "Content Placeholder 2", (838200, 1825625, 10515600, 4351338), ph='type="body" idx="1"',
               paras=[para(run("Click to edit Master text styles"))]),
        ]
        return (XML_HEAD + f'<p:sldLayout {NS_DECL} type="obj" preserve="1"><p:cSld name="Title and Content">'
                f'<p:spTree>{NVGRP}{"".join(shapes)}</p:spTree></p:cSld>'
                '<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>').encode()
    bar = sp(2, "Layout accent bar", (0, 6400800, EMU_SLIDE_CX, 457200), fill=FILL_ACCENT)
    return (XML_HEAD + f'<p:sldLayout {NS_DECL} type="blank" showMasterSp="0" preserve="1">'
            f'<p:cSld name="Blank"><p:spTree>{NVGRP}{bar}</p:spTree></p:cSld>'
            '<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>').encode()


def notes_master_xml():
    shapes = [
        sp(2, "Slide Image Placeholder 1", (381000, 685800, 6096000, 3429000), ph='type="sldImg" idx="2"'),
        sp(3, "Notes Placeholder 2", (685800, 4343400, 5486400, 3600450), ph='type="body" sz="quarter" idx="3"',
           paras=[para(run("Click to edit Master text styles"))]),
        sp(4, "Date Placeholder 3", (3884613, 0, 2971800, 458787), ph='type="dt" idx="2"', paras=[para(empty=True)]),
        sp(5, "Slide Number Placeholder 4", (3884613, 8685213, 2971800, 458787), ph='type="sldNum" sz="quarter" idx="5"',
           paras=[para(empty=True)]),
    ]
    return (XML_HEAD + f'<p:notesMaster {NS_DECL}><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/>'
            f'</p:bgRef></p:bg><p:spTree>{NVGRP}{"".join(shapes)}</p:spTree></p:cSld>{CLRMAP}'
            '<p:notesStyle><a:lvl1pPr marL="0" algn="l"><a:defRPr sz="1200"/></a:lvl1pPr></p:notesStyle>'
            '</p:notesMaster>').encode()


def notes_slide_xml(body_paragraphs, slide_number):
    body = "".join(para(run(t)) for t in body_paragraphs)
    num = ('<a:p><a:fld id="{6D1E0B54-2F3A-4C8B-9E21-0A1B2C3D4E5F}" type="slidenum"><a:rPr lang="en-US"/>'
           f'<a:t>{slide_number}</a:t></a:fld></a:p>')
    shapes = [
        '<p:sp><p:nvSpPr><p:cNvPr id="2" name="Slide Image Placeholder 1"/><p:cNvSpPr>'
        '<a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg"/>'
        '</p:nvPr></p:nvSpPr><p:spPr/></p:sp>',
        f'<p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes Placeholder 2"/><p:cNvSpPr><a:spLocks noGrp="1"/>'
        '</p:cNvSpPr><p:nvPr><p:ph type="body" idx="3"/></p:nvPr></p:nvSpPr><p:spPr/>'
        f'<p:txBody><a:bodyPr/><a:lstStyle/>{body}</p:txBody></p:sp>',
        '<p:sp><p:nvSpPr><p:cNvPr id="4" name="Date Placeholder 3"/><p:cNvSpPr><a:spLocks noGrp="1"/>'
        '</p:cNvSpPr><p:nvPr><p:ph type="dt" idx="2"/></p:nvPr></p:nvSpPr><p:spPr/>'
        f'<p:txBody><a:bodyPr/><a:lstStyle/>{para(run("2026-12-17"))}</p:txBody></p:sp>',
        '<p:sp><p:nvSpPr><p:cNvPr id="5" name="Slide Number Placeholder 4"/><p:cNvSpPr><a:spLocks noGrp="1"/>'
        '</p:cNvSpPr><p:nvPr><p:ph type="sldNum" sz="quarter" idx="5"/></p:nvPr></p:nvSpPr><p:spPr/>'
        f'<p:txBody><a:bodyPr/><a:lstStyle/>{num}</p:txBody></p:sp>',
    ]
    return (XML_HEAD + f'<p:notes {NS_DECL}><p:cSld><p:spTree>{NVGRP}{"".join(shapes)}</p:spTree></p:cSld>'
            '<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>').encode()


def slide_xml(shapes, hidden):
    show = ' show="0"' if hidden else ""
    return (XML_HEAD + f'<p:sld {NS_DECL}{show}><p:cSld><p:spTree>{NVGRP}{"".join(shapes)}</p:spTree></p:cSld>'
            '<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>').encode()


def title_ph(text=None):
    return sp(2, "Title 1", None, ph='type="title"',
              paras=[para(run(text))] if text else [para(empty=True)])


def build_pptx(deck):
    """deck: order (file numbers, presentation order), slides {file_no: dict}, media, charts.
    Each slide dict: layout (1|2), hidden, shapes (xml list), rels (rId, type, target), notes (list|None)."""
    parts = {}
    parts["ppt/theme/theme1.xml"] = theme_xml("Fixture")
    parts["ppt/theme/theme2.xml"] = theme_xml("Fixture Notes")
    parts["ppt/slideMasters/slideMaster1.xml"] = master_xml()
    parts["ppt/slideMasters/_rels/slideMaster1.xml.rels"] = rels_xml([
        ("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
        ("rId2", "slideLayout", "../slideLayouts/slideLayout2.xml"),
        ("rId3", "theme", "../theme/theme1.xml"),
        ("rId4", "image", "../media/image1.png"),
    ])
    for n in (1, 2):
        parts[f"ppt/slideLayouts/slideLayout{n}.xml"] = layout_xml(n)
        parts[f"ppt/slideLayouts/_rels/slideLayout{n}.xml.rels"] = rels_xml(
            [("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")])
    parts["ppt/notesMasters/notesMaster1.xml"] = notes_master_xml()
    parts["ppt/notesMasters/_rels/notesMaster1.xml.rels"] = rels_xml([("rId1", "theme", "../theme/theme2.xml")])

    overrides = [
        ("/ppt/presentation.xml", "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"),
        ("/ppt/slideMasters/slideMaster1.xml", "application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"),
        ("/ppt/slideLayouts/slideLayout1.xml", "application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"),
        ("/ppt/slideLayouts/slideLayout2.xml", "application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"),
        ("/ppt/notesMasters/notesMaster1.xml", "application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml"),
        ("/ppt/theme/theme1.xml", "application/vnd.openxmlformats-officedocument.theme+xml"),
        ("/ppt/theme/theme2.xml", "application/vnd.openxmlformats-officedocument.theme+xml"),
    ]
    pres_rels = [("rId1", "slideMaster", "slideMasters/slideMaster1.xml"),
                 ("rId2", "notesMaster", "notesMasters/notesMaster1.xml")]
    sld_ids = []
    for f in deck["order"]:
        s = deck["slides"][f]
        rid = f"rId{100 + f}"
        pres_rels.append((rid, "slide", f"slides/slide{f}.xml"))
        sld_ids.append(f'<p:sldId id="{256 + (f * 3) % 13}" r:id="{rid}"/>')
        parts[f"ppt/slides/slide{f}.xml"] = slide_xml(s["shapes"], s.get("hidden", False))
        rels = [("rId1", "slideLayout", f"../slideLayouts/slideLayout{s['layout']}.xml")] + list(s.get("rels", []))
        if s.get("notes") is not None:
            rels.append(("rId90", "notesSlide", f"../notesSlides/notesSlide{f}.xml"))
            parts[f"ppt/notesSlides/notesSlide{f}.xml"] = notes_slide_xml(s["notes"], deck["order"].index(f) + 1)
            parts[f"ppt/notesSlides/_rels/notesSlide{f}.xml.rels"] = rels_xml([
                ("rId1", "notesMaster", "../notesMasters/notesMaster1.xml"),
                ("rId2", "slide", f"../slides/slide{f}.xml"),
            ])
            overrides.append((f"/ppt/notesSlides/notesSlide{f}.xml",
                              "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml"))
        parts[f"ppt/slides/_rels/slide{f}.xml.rels"] = rels_xml(rels)
        overrides.append((f"/ppt/slides/slide{f}.xml",
                          "application/vnd.openxmlformats-officedocument.presentationml.slide+xml"))
    for n in (1, 2):
        overrides.append((f"/ppt/slideLayouts/slideLayout{n}.xml",
                          "application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"))
    for name, data in deck["charts"].items():
        parts[f"ppt/charts/{name}"] = data
        overrides.append((f"/ppt/charts/{name}",
                          "application/vnd.openxmlformats-officedocument.drawingml.chart+xml"))
    for name, data in deck["media"].items():
        parts[f"ppt/media/{name}"] = data
    parts["ppt/presentation.xml"] = (
        XML_HEAD + f'<p:presentation {NS_DECL} saveSubsetFonts="1">'
        '<p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>'
        '<p:notesMasterIdLst><p:notesMasterId r:id="rId2"/></p:notesMasterIdLst>'
        f'<p:sldIdLst>{"".join(sld_ids)}</p:sldIdLst>'
        f'<p:sldSz cx="{EMU_SLIDE_CX}" cy="{EMU_SLIDE_CY}"/><p:notesSz cx="6858000" cy="9144000"/>'
        '</p:presentation>').encode()
    parts["ppt/_rels/presentation.xml.rels"] = rels_xml(pres_rels)
    parts["_rels/.rels"] = rels_xml([("rId1", "officeDocument", "ppt/presentation.xml")])
    parts["[Content_Types].xml"] = content_types_xml(
        [("rels", CT_PKG), ("xml", "application/xml"), ("png", "image/png")], overrides)
    return zip_bytes([(name, parts[name]) for name in shuffled(list(parts))])


def basic_deck():
    logo_rels = [("rId3", "image", "../media/image1.png")]
    photo_rels = [("rId2", "image", "../media/image2.png")] + logo_rels
    slides = {}
    slides[2] = dict(layout=1, notes=["Open with the agenda."], shapes=[
        title_ph("Quarterly Review"),
        sp(3, "Subtitle 2", None, ph='type="body" idx="1"', paras=[para(run("FY2026 Q4 · synthetic data"))]),
    ])
    slides[4] = dict(layout=2, notes=None, shapes=[])
    slides[1] = dict(layout=1, notes=None, shapes=[
        title_ph("Agenda"),
        sp(3, "Content Placeholder 2", None, ph='type="body" idx="1"', paras=[
            para(run("Revenue review")), para(run("Cost base")), para(empty=True), para(run("Next quarter")),
        ]),
    ])
    rows = [
        [("Region", ""), ("Q3", ""), ("Q4", "")],
        [("North", ""), ("1,200", ""), ("1,350", "")],
        [("South", ""), ("900", ""), ("1,000", "")],
        [("Total (Q3 and Q4 merged)", ' gridSpan="2"'), ("", ' hMerge="1"'), ("4,450", "")],
    ]
    slides[3] = dict(layout=1, notes=None, shapes=[
        title_ph("Revenue by region"),
        table_frame(3, "Revenue table", (838200, 1930400, 7315200, 1828800), [2438400, 2438400, 2438400], rows),
    ])
    slides[11] = dict(layout=1, notes=None, shapes=[
        title_ph("Unicode text"),
        sp(3, "Content Placeholder 2", None, ph='type="body" idx="1"', paras=[
            para(run("Café — naïve Zürich: 東京 ✓")),
            para(run("Café uses a combining accent")),
        ]),
    ])
    slides[5] = dict(layout=1, notes=["Mention churn."], shapes=[
        title_ph("Shapes and text"),
        sp(4, "Accent rectangle", (838200, 1930400, 2286000, 1143000), fill=FILL_ACCENT, line=LINE_NAVY),
        sp(5, "Gold ellipse", (3429000, 1930400, 1371600, 1371600), geom="ellipse", fill=FILL_GOLD),
        cxn(6, "Plain line", (838200, 3556000, 3962400, 0), "line", line=LINE_NAVY),
        sp(7, "Mixed text", (838200, 3937000, 5486400, 457200), txbox=True, paras=[
            para(run("Bold", b=True), run(" plus normal"))]),
        sp(8, "Centred label", (838200, 4572000, 5486400, 457200), txbox=True, paras=[
            para(run("Centred label"), algn="ctr")]),
        pic(9, "Logo copy", "rId2", (10363200, 228600, 914400, 457200)),
    ], rels=[("rId2", "image", "../media/image1.png")])
    slides[7] = dict(layout=1, hidden=True, notes=["Hidden: internal only."], shapes=[
        title_ph("Appendix draft"),
        sp(3, "Content Placeholder 2", None, ph='type="body" idx="1"', paras=[para(run("Do not present"))]),
    ])
    slides[6] = dict(layout=1, notes=None, shapes=[
        title_ph("Photo"),
        pic(4, "Photo", "rId2", (838200, 1930400, 4572000, 3429000),
            crop={"l": 10000, "t": 0, "r": 10000, "b": 0}),
        pic(5, "Logo copy", "rId3", (10363200, 228600, 914400, 457200)),
    ], rels=photo_rels)
    slides[8] = dict(layout=1, notes=None, shapes=[
        title_ph("Process"),
        sp(10, "Step A", (838200, 3200400, 2286000, 914400), fill=FILL_CARD, line=LINE_NAVY,
           paras=[para(run("Step A"), algn="ctr")]),
        sp(11, "Step B", (4572000, 2514600, 2286000, 914400), fill=FILL_CARD, line=LINE_NAVY,
           paras=[para(run("Step B"), algn="ctr")]),
        cxn(12, "Elbow connector", (3124200, 2971800, 1447800, 685800), "bentConnector3",
            st=(10, 3), end=(11, 1), line=LINE_DASH_ARROW, flip_v=True),
        pic(13, "Logo copy", "rId3", (10363200, 228600, 914400, 457200)),
    ], rels=logo_rels)
    slides[9] = dict(layout=1, notes=None, shapes=[
        title_ph("Market"),
        sp(4, "Rotated label", (838200, 2286000, 2286000, 457200), txbox=True, rot=5400000,
           paras=[para(run("Rotated label"))]),
        sp(5, "Vertical text", (5029200, 2286000, 457200, 2286000), txbox=True, body=' vert="vert270"',
           paras=[para(run("Vertical text"))]),
        sp(6, "Rotated rectangle", (7315200, 2286000, 1828800, 914400), fill=FILL_ACCENT, rot=1800000),
    ])
    slides[10] = dict(layout=1, notes=["Note body only."], shapes=[
        title_ph("Spacing"),
        sp(3, "Content Placeholder 2", None, ph='type="body" idx="1"', paras=[
            para(run("First item")), para(empty=True), para(run("Second item after empty")),
            para(run("Numbered one"), numbered=True), para(run("Numbered two"), numbered=True),
        ]),
    ])
    slides[12] = dict(layout=1, notes=None, shapes=[
        title_ph("Revenue chart"),
        chart_frame(3, "Revenue chart", "rId2", (838200, 1930400, 6858000, 3810000)),
    ], rels=[("rId2", "chart", "../charts/chart1.xml")])
    slides[13] = dict(layout=1, notes=None, shapes=[
        title_ph(None),
        sp(3, "Content Placeholder 2", None, ph='type="body" idx="1"', paras=[para(run("Thank you"))]),
    ])
    chart = chart_xml("Revenue", "Sheet1!$B$1", "Sheet1!$A$2:$A$5", ["Q1", "Q2", "Q3", "Q4"],
                      "Sheet1!$B$2:$B$5", [12, 18, None, 9])
    return dict(order=[2, 4, 1, 3, 11, 5, 7, 6, 8, 9, 10, 12, 13], slides=slides,
                media={"image1.png": logo_png(), "image2.png": photo_png()},
                charts={"chart1.xml": chart})


def complex_deck():
    inner_card = sp(22, "Rotated card", (0, 0, 1524000, 762000), fill=FILL_CARD, line=LINE_NAVY, paras=[
        para(run("Mixed ", b=True, font="Georgia"), run("fonts", font="Courier New"))])
    inner = group(21, "Inner rotated group", (304800, 152400, 1524000, 762000), (0, 0), (1524000, 762000),
                  [inner_card], rot=1800000, flip_h=True)
    outer_label = sp(23, "Outer label", (0, 1143000, 3048000, 381000), txbox=True,
                     paras=[para(run("Outer label"))])
    outer = group(20, "Outer group", (838200, 1600200, 6096000, 3048000), (0, 0), (3048000, 1524000),
                  [inner, outer_label])
    slide1 = dict(layout=1, notes=["PRIVATE: margin target 18 percent."], shapes=[
        title_ph("Complex composition"),
        outer,
        pic(30, "Cropped photo", "rId2", (7620000, 1600200, 3810000, 2286000),
            crop={"l": 10000, "t": 20000, "r": 5000, "b": 0}),
        sp(31, "Source", (838200, 4800600, 2286000, 685800), fill=FILL_ACCENT,
           paras=[para(run("Source"), algn="ctr")]),
        sp(32, "Target", (7620000, 4114800, 2286000, 685800), fill=FILL_ACCENT,
           paras=[para(run("Target"), algn="ctr")]),
        cxn(33, "Bound elbow", (3124200, 4457700, 4495800, 685800), "bentConnector3",
            st=(31, 3), end=(32, 1), line=LINE_DASH_ARROW, flip_v=True),
    ], rels=[("rId2", "image", "../media/image3.png")])
    slide2 = dict(layout=1, notes=None, shapes=[
        title_ph("Chart with missing point"),
        chart_frame(3, "Missing point chart", "rId2", (838200, 1930400, 6858000, 3810000)),
    ], rels=[("rId2", "chart", "../charts/chart1.xml")])
    chart = chart_xml("Revenue", "Sheet1!$B$1", "Sheet1!$A$2:$A$5", ["Q1", "Q2", "Q3", "Q4"],
                      "Sheet1!$B$2:$B$5", [12, 18, None, 9])
    return dict(order=[1, 2], slides={1: slide1, 2: slide2},
                media={"image1.png": logo_png(), "image3.png": crop_png()},
                charts={"chart1.xml": chart})


def pptx_basic():
    deck = basic_deck()
    # Master logo is shared by every slide; the logo copies reuse the same media part.
    return build_pptx(deck)


def pptx_complex():
    deck = complex_deck()
    return build_pptx(deck)


# ---------------------------------------------------------------- PDF

def pdf_stream(dict_extra, data, *, compress=True):
    if compress:
        data = zlib.compress(data, 9)
        dict_extra = dict_extra + b" /Filter /FlateDecode"
    return b"<< " + dict_extra + b" /Length " + str(len(data)).encode() + b" >>\nstream\n" + data + b"\nendstream"


def tx(x, y, text, size=12, font="F1"):
    raw = text.encode("cp1252").replace(b"\\", b"\\\\").replace(b"(", b"\\(").replace(b")", b"\\)")
    return (f"BT /{font} {size} Tf {x} {y} Td (".encode() + raw + b") Tj ET\n")


def corner_labels(W, H, rot):
    """Labels for the four unrotated corners. Each label is the display corner the point lands on under
    the clockwise mapping in the design notes (0:(x,H-y) 90:(y,x) 180:(W-x,y) 270:(H-y,W-x))."""
    def display(x, y):
        return {0: (x, H - y), 90: (y, x), 180: (W - x, y), 270: (H - y, W - x)}[rot]

    dw, dh = (W, H) if rot in (0, 180) else (H, W)
    out = []
    for cx, cy in [(0, 0), (W, 0), (0, H), (W, H)]:
        px, py = display(cx, cy)
        name = ("T" if py < dh / 2 else "B") + ("L" if px < dw / 2 else "R")
        out.append((24 if cx == 0 else W - 48, 24 if cy == 0 else H - 42, name))
    return out


def page_content(x0, y0, W, H, rot, body, extra=b""):
    parts = []
    for lx, ly, name in corner_labels(W, H, rot):
        parts.append(tx(x0 + lx, y0 + ly, name, 18, "F2"))
    parts.append(tx(x0 + 40, y0 + H / 2, body, 14))
    return b"".join(parts) + extra


def build_pdf(pages, *, extra=(), pages_defaults=b"", title="Fixture"):
    fixed = 5
    xnums = [fixed + 1 + i for i in range(len(extra))]
    first = fixed + len(extra) + 1
    kids = " ".join(f"{first + 2 * i} 0 R" for i in range(len(pages)))
    objs = {
        1: b"<< /Type /Catalog /Pages 2 0 R >>",
        2: b"<< /Type /Pages /Kids [" + kids.encode() + b"] /Count " + str(len(pages)).encode() + pages_defaults + b" >>",
        3: b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
        4: b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>",
        5: b"<< /Title (" + title.encode() + b") /Producer (Crtalo smart-import fixture generator) >>",
    }
    for n, body in zip(xnums, extra):
        objs[n] = body
    for i, pg in enumerate(pages):
        pnum, cnum = first + 2 * i, first + 2 * i + 1
        d = b"<< /Type /Page /Parent 2 0 R"
        if pg.get("mb"):
            d += b" /MediaBox [" + " ".join(map(str, pg["mb"])).encode() + b"]"
        if pg.get("cb"):
            d += b" /CropBox [" + " ".join(map(str, pg["cb"])).encode() + b"]"
        if pg.get("rot") is not None:
            d += f" /Rotate {pg['rot']}".encode()
        if pg.get("uu"):
            d += f" /UserUnit {pg['uu']}".encode()
        xo = "".join(f"/{k} {v} 0 R " for k, v in pg.get("xobj", {}).items())
        d += (f" /Resources << /Font << /F1 3 0 R /F2 4 0 R >> /XObject << {xo}>> >> /Contents {cnum} 0 R >>").encode()
        objs[pnum] = d
        objs[cnum] = pdf_stream(b"", pg["content"])
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = {}
    for num in sorted(objs):
        offsets[num] = len(out)
        out += f"{num} 0 obj\n".encode() + objs[num] + b"\nendobj\n"
    total = max(objs) + 1
    xref = len(out)
    out += f"xref\n0 {total}\n".encode() + b"0000000000 65535 f \n"
    for num in range(1, total):
        out += f"{offsets[num]:010d} 00000 n \n".encode()
    out += (f"trailer\n<< /Size {total} /Root 1 0 R /Info 5 0 R >>\nstartxref\n{xref}\n%%EOF\n").encode()
    return bytes(out)


def pdf_rotated():
    specs = [
        ((0, 0, 612, 792), None, 0, None, "Rotation 0 page", (0, 0, 612, 792)),
        ((0, 0, 792, 612), None, 90, None, "Rotation 90 page", (0, 0, 792, 612)),
        ((0, 0, 612, 792), None, 180, None, "Rotation 180 page", (0, 0, 612, 792)),
        ((100, 50, 712, 842), (120, 70, 692, 822), 270, None, "Rotation 270 page with origin and crop", None),
        ((0, 0, 300, 400), None, 0, 2, "UserUnit 2 page", (0, 0, 300, 400)),
    ]
    pages = []
    for mb, cb, rot, uu, body, _ in specs:
        box = cb or mb
        x0, y0 = box[0], box[1]
        W, H = box[2] - box[0], box[3] - box[1]
        extra = tx(104, 56, "OUTSIDE CROP", 10) if cb else b""
        pages.append(dict(mb=mb, cb=cb, rot=rot, uu=uu,
                          content=page_content(x0, y0, W, H, rot, body, extra)))
    return build_pdf(pages, title="Rotated and cropped pages")


def pdf_inherited():
    # MediaBox and Rotate are inherited from the Pages node; page 2 overrides Rotate.
    pages = [
        dict(content=page_content(0, 0, 400, 300, 90, "Inherited Rotate 90 page")),
        dict(rot=0, content=page_content(0, 0, 400, 300, 0, "Explicit Rotate 0 page")),
    ]
    return build_pdf(pages, pages_defaults=b" /MediaBox [0 0 400 300] /Rotate 90", title="Inherited page attributes")


def pdf_columns():
    left = ["Left column line one continues the first paragraph.",
            "Left column line two wraps the same sentence here.",
            "Left column line three begins a second paragraph.",
            "Left column line four ends the left column."]
    right = ["Right column line one starts after the left column.",
             "Right column line two is read after all left lines.",
             "Résumé text uses a WinAnsi accent in this line.",
             "Right column line four ends the right column."]
    content = [b"q 0.6 w 60 720 m 552 720 l S Q\n", tx(60, 740, "Two-column reading order", 16, "F2")]
    for i, line in enumerate(left):
        content.append(tx(60, 700 - 16 * i, line, 11))
    for i, line in enumerate(right):
        content.append(tx(330, 700 - 16 * i, line, 11))
    return build_pdf([dict(mb=(0, 0, 612, 792), content=b"".join(content))], title="Two-column reading order")


def pdf_objects():
    rng = random.Random(SEED)
    form = pdf_stream(b"/Type /XObject /Subtype /Form /BBox [0 0 240 60] /Resources << /Font << /F1 3 0 R >> >>",
                      tx(0, 20, "Inside a form XObject", 14))
    rgb = bytes(v for y in range(8) for x in range(8) for v in (x * 32, y * 32, 128))
    image = pdf_stream(b"/Type /XObject /Subtype /Image /Width 8 /Height 8 /ColorSpace /DeviceRGB "
                       b"/BitsPerComponent 8", rgb)
    mask_rows = bytes([0b10101010, 0b01010101] * 4)
    mask = pdf_stream(b"/Type /XObject /Subtype /Image /Width 8 /Height 8 /ImageMask true", mask_rows)
    # Scan-like page: paper-coloured grey with sparse dark speckles and text-line bars, no text operators.
    scan = bytearray()
    for y in range(440):
        for x in range(340):
            dark = (y % 40 in range(14, 18) and 20 < x < 320) or rng.random() < 0.01
            scan.append(40 if dark else 240)
    scan_img = pdf_stream(b"/Type /XObject /Subtype /Image /Width 340 /Height 440 /ColorSpace /DeviceGray "
                          b"/BitsPerComponent 8", bytes(scan))
    page1 = (b"q 1 0 0 1 72 600 cm /Fm1 Do Q\n"
             b"q 96 0 0 96 72 400 cm /Im1 Do Q\n"
             b"q 0 0.5 0.8 rg 96 0 0 96 200 400 cm /Im2 Do Q\n"
             + tx(72, 740, "Form and image objects", 18, "F2"))
    page2 = b"q 612 0 0 792 0 0 cm /Im3 Do Q\n"
    page3 = (tx(72, 620, "CONFIDENTIAL-4417", 24, "F2")
             + b"1 1 1 rg 60 610 360 40 re f\n0 0 0 rg\n"
             + tx(72, 560, "Public summary", 12)
             + tx(72, 540, "Visible paragraph after cover.", 12)
             + b"BT 3 Tr /F1 10 Tf 72 300 Td (HIDDEN-OCR-LAYER) Tj ET\n")
    pages = [
        dict(mb=(0, 0, 612, 792), xobj={"Fm1": 6, "Im1": 7, "Im2": 8}, content=page1),
        dict(mb=(0, 0, 612, 792), xobj={"Im3": 9}, content=page2),
        dict(mb=(0, 0, 612, 792), content=page3),
    ]
    return build_pdf(pages, extra=[form, image, mask, scan_img], title="Objects, scan and covered text")


# ---------------------------------------------------------------- XLSX

def col_letters(n):
    s = ""
    while n:
        n, r = divmod(n - 1, 26)
        s = chr(65 + r) + s
    return s


def col_number(letters):
    n = 0
    for ch in letters:
        n = n * 26 + ord(ch) - 64
    return n


def split_addr(addr):
    i = 0
    while addr[i].isalpha():
        i += 1
    return addr[:i], int(addr[i:])


class SST:
    def __init__(self):
        self.items, self.index = [], {}

    def add(self, text=None, rich=None):
        key = ("r", tuple(rich)) if rich else ("t", text)
        if key not in self.index:
            self.index[key] = len(self.items)
            if rich:
                runs = "".join(
                    f'<r><rPr>{"<b/>" if bold else ""}<sz val="11"/><rFont val="Calibri"/></rPr>'
                    f'<t xml:space="preserve">{esc(t)}</t></r>' for t, bold in rich)
                self.items.append(f"<si>{runs}</si>")
            else:
                sp_attr = ' xml:space="preserve"' if text != text.strip() else ""
                self.items.append(f"<si><t{sp_attr}>{esc(text)}</t></si>")
        return self.index[key]

    def xml(self):
        return (XML_HEAD + f'<sst xmlns="{NS_MAIN}" count="{len(self.items)}" uniqueCount="{len(self.items)}">'
                + "".join(self.items) + "</sst>").encode()


def num_text(v):
    return str(v) if isinstance(v, int) else repr(float(v))


def cell_xml(addr, c, sst):
    kind, s = c.get("t"), c.get("s", 0)
    sattr = f' s="{s}"' if s else ""
    if kind == "s":
        idx = sst.add(text=c["v"], rich=c.get("rich"))
        return f'<c r="{addr}"{sattr} t="s"><v>{idx}</v></c>'
    if kind == "is":
        return f'<c r="{addr}"{sattr} t="inlineStr"><is><t>{esc(c["v"])}</t></is></c>'
    if kind == "n":
        return f'<c r="{addr}"{sattr}><v>{num_text(c["v"])}</v></c>'
    if kind == "b":
        return f'<c r="{addr}"{sattr} t="b"><v>{1 if c["v"] else 0}</v></c>'
    if kind == "e":
        return f'<c r="{addr}"{sattr} t="e"><v>{esc(c["v"])}</v></c>'
    if kind == "empty":
        return f'<c r="{addr}"{sattr}/>'
    if kind == "f":
        f = f'<f>{esc(c["f"])}</f>'
        ck = c.get("ck")
        if ck == "n":
            return f'<c r="{addr}"{sattr}>{f}<v>{num_text(c["v"])}</v></c>'
        if ck == "str":
            return f'<c r="{addr}"{sattr} t="str">{f}<v>{esc(c["v"])}</v></c>'
        if ck == "e":
            return f'<c r="{addr}"{sattr} t="e">{f}<v>{esc(c["v"])}</v></c>'
        return f'<c r="{addr}"{sattr}>{f}</c>'
    raise ValueError(kind)


def sheet_xml(sh, sst, rid_drawing=None, rid_table=None):
    rows = {}
    for addr, spec in sh.get("cells", {}).items():
        letters, r = split_addr(addr)
        rows.setdefault(r, []).append((col_number(letters), addr, spec))
    hidden_rows = set(sh.get("hidden_rows", ()))
    for r in hidden_rows:
        rows.setdefault(r, [])
    out_rows = []
    for r in sorted(rows):
        cells = sorted(rows[r], key=lambda t: t[0])
        attr = ' hidden="1"' if r in hidden_rows else ""
        inner = "".join(cell_xml(a, spec, sst) for _, a, spec in cells)
        out_rows.append(f'<row r="{r}"{attr}>{inner}</row>' if inner else f'<row r="{r}"{attr}/>')
    sheet_data = f"<sheetData>{''.join(out_rows)}</sheetData>" if out_rows else "<sheetData/>"
    cols = ""
    if sh.get("cols"):
        items = []
        for lo, hi, width, hidden in sh["cols"]:
            h = ' hidden="1"' if hidden else ""
            items.append(f'<col min="{lo}" max="{hi}" width="{width}"{h} customWidth="1"/>')
        cols = f"<cols>{''.join(items)}</cols>"
    merges = ""
    if sh.get("merges"):
        merges = (f'<mergeCells count="{len(sh["merges"])}">'
                  + "".join(f'<mergeCell ref="{m}"/>' for m in sh["merges"]) + "</mergeCells>")
    tail = ""
    if rid_drawing:
        tail += f'<drawing r:id="{rid_drawing}"/>'
    if rid_table:
        tail += f'<tableParts count="1"><tablePart r:id="{rid_table}"/></tableParts>'
    return (XML_HEAD + f'<worksheet xmlns="{NS_MAIN}" xmlns:r="{NS_R}">'
            f'<dimension ref="{sh.get("dimension", "A1")}"/>'
            '<sheetViews><sheetView workbookViewId="0"/></sheetViews>'
            f'<sheetFormatPr defaultRowHeight="15"/>{cols}{sheet_data}{merges}'
            '<pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/>'
            f'{tail}</worksheet>').encode()


def drawing_xml(anchor, chart_name_id):
    c0, c0off, r0, r0off, c1, c1off, r1, r1off = anchor
    return (XML_HEAD + f'<xdr:wsDr xmlns:xdr="{NS_XDR}" xmlns:a="{NS_A}" xmlns:r="{NS_R}">'
            f'<xdr:twoCellAnchor><xdr:from><xdr:col>{c0}</xdr:col><xdr:colOff>{c0off}</xdr:colOff>'
            f'<xdr:row>{r0}</xdr:row><xdr:rowOff>{r0off}</xdr:rowOff></xdr:from>'
            f'<xdr:to><xdr:col>{c1}</xdr:col><xdr:colOff>{c1off}</xdr:colOff>'
            f'<xdr:row>{r1}</xdr:row><xdr:rowOff>{r1off}</xdr:rowOff></xdr:to>'
            '<xdr:graphicFrame macro=""><xdr:nvGraphicFramePr>'
            f'<xdr:cNvPr id="2" name="{esc(chart_name_id)}"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr>'
            '<xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm>'
            f'<a:graphic><a:graphicData uri="{NS_C}"><c:chart xmlns:c="{NS_C}" r:id="rId1"/>'
            '</a:graphicData></a:graphic></xdr:graphicFrame><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>').encode()


STYLES = (XML_HEAD + f'<styleSheet xmlns="{NS_MAIN}">'
          '<numFmts count="3"><numFmt numFmtId="164" formatCode="00000"/>'
          '<numFmt numFmtId="165" formatCode="yyyy\\-mm\\-dd"/>'
          '<numFmt numFmtId="166" formatCode="&quot;€&quot;#,##0.00"/></numFmts>'
          '<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font>'
          '<font><b/><sz val="11"/><name val="Calibri"/></font></fonts>'
          '<fills count="2"><fill><patternFill patternType="none"/></fill>'
          '<fill><patternFill patternType="gray125"/></fill></fills>'
          '<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>'
          '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>'
          '<cellXfs count="6">'
          '<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>'
          '<xf numFmtId="9" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>'
          '<xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>'
          '<xf numFmtId="165" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>'
          '<xf numFmtId="166" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>'
          '<xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>'
          '</cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>'
          '</styleSheet>').encode()

S_PCT, S_ZERO5, S_DATE, S_EUR, S_BOLD = 1, 2, 3, 4, 5


def xlsx_bytes(sheets, *, date1904=False, defined=()):
    sst = SST()
    parts = []
    overrides = [("/xl/workbook.xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"),
                 ("/xl/styles.xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"),
                 ("/xl/sharedStrings.xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml")]
    sheet_entries, wb_rels = [], []
    n_chart = n_table = 0
    for i, sh in enumerate(sheets, start=1):
        sheet_rels = []
        rid_drawing = rid_table = None
        if sh.get("chart"):
            n_chart += 1
            parts.append((f"xl/charts/chart{n_chart}.xml", chart_xml(**sh["chart"]["args"])))
            parts.append((f"xl/drawings/drawing{n_chart}.xml", drawing_xml(sh["chart"]["anchor"], sh["chart"]["title"])))
            parts.append((f"xl/drawings/_rels/drawing{n_chart}.xml.rels",
                          rels_xml([("rId1", "chart", f"../charts/chart{n_chart}.xml")])))
            overrides += [(f"/xl/charts/chart{n_chart}.xml", "application/vnd.openxmlformats-officedocument.drawingml.chart+xml"),
                          (f"/xl/drawings/drawing{n_chart}.xml", "application/vnd.openxmlformats-officedocument.drawing+xml")]
            rid_drawing = f"rId{len(sheet_rels) + 1}"
            sheet_rels.append((rid_drawing, "drawing", f"../drawings/drawing{n_chart}.xml"))
        if sh.get("table"):
            n_table += 1
            parts.append((f"xl/tables/table{n_table}.xml", sh["table"].encode()))
            overrides.append((f"/xl/tables/table{n_table}.xml",
                              "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml"))
            rid_table = f"rId{len(sheet_rels) + 1}"
            sheet_rels.append((rid_table, "table", f"../tables/table{n_table}.xml"))
        parts.append((f"xl/worksheets/sheet{i}.xml", sheet_xml(sh, sst, rid_drawing, rid_table)))
        if sheet_rels:
            parts.append((f"xl/worksheets/_rels/sheet{i}.xml.rels", rels_xml(sheet_rels)))
        overrides.append((f"/xl/worksheets/sheet{i}.xml",
                          "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"))
        state = ' state="hidden"' if sh.get("hidden") else ""
        sheet_entries.append(f'<sheet name="{esc(sh["name"])}" sheetId="{i}"{state} r:id="rId{i}"/>')
        wb_rels.append((f"rId{i}", "worksheet", f"worksheets/sheet{i}.xml"))
    n = len(sheets)
    wb_rels += [(f"rId{n + 1}", "styles", "styles.xml"), (f"rId{n + 2}", "sharedStrings", "sharedStrings.xml")]
    pr = '<workbookPr date1904="1"/>' if date1904 else "<workbookPr/>"
    names = ""
    for nm, ls, ref in defined:
        scope = f' localSheetId="{ls}"' if ls is not None else ""
        names += f'<definedName name="{nm}"{scope}>{esc(ref)}</definedName>'
    workbook = (XML_HEAD + f'<workbook xmlns="{NS_MAIN}" xmlns:r="{NS_R}">{pr}'
                '<bookViews><workbookView activeTab="0"/></bookViews>'
                f'<sheets>{"".join(sheet_entries)}</sheets>'
                + (f"<definedNames>{names}</definedNames>" if names else "")
                + '<calcPr calcId="191029"/></workbook>').encode()
    parts.append(("xl/workbook.xml", workbook))
    parts.append(("xl/_rels/workbook.xml.rels", rels_xml(wb_rels)))
    parts.append(("xl/styles.xml", STYLES))
    parts.append(("xl/sharedStrings.xml", sst.xml()))
    parts.append(("_rels/.rels", rels_xml([("rId1", "officeDocument", "xl/workbook.xml")])))
    parts.append(("[Content_Types].xml", content_types_xml(
        [("rels", CT_PKG), ("xml", "application/xml")], overrides)))
    return zip_bytes(sorted(parts, key=lambda p: hashlib.sha256(p[0].encode()).hexdigest()))


def summary_sheet():
    c = {}

    def put(addr, **kw):
        c[addr] = kw
    put("A1", t="s", v="Quarterly Summary", s=S_BOLD)
    put("A2", t="s", v="Figures in EUR; regions are synthetic.")
    for addr, text in zip(["A3", "B3", "C3", "D3"], ["Region", "Share", "Revenue", "Opened"]):
        put(addr, t="s", v=text, s=S_BOLD)
    rows = [("North", 0.25, 12000, 45000), ("South", 0.10, 8500, 60), ("East", 0.40, 15250, 44927),
            ("West", 0.20, 9900, 36526), ("Islands", 0.05, 4300, None)]
    for i, (name, share, rev, opened) in enumerate(rows):
        r = 4 + i
        put(f"A{r}", t="s", v=name)
        put(f"B{r}", t="n", v=share, s=S_PCT)
        put(f"C{r}", t="n", v=rev, s=S_EUR)
        if opened is not None:
            put(f"D{r}", t="n", v=opened, s=S_DATE)
    put("A9", t="s", v="Code")
    put("B9", t="n", v=123, s=S_ZERO5)
    put("A10", t="s", v="Share total")
    put("B10", t="f", f="SUM(B4:B8)", v=1, ck="n", s=S_PCT)
    put("C10", t="f", f="B10*100", v=100, ck="n")
    put("D10", t="f", f='IF(B10=1,"ok","check")', v="ok", ck="str")
    put("A11", t="s", v="Revenue total")
    put("B11", t="f", f="SUM(C4:C8)", s=S_EUR)  # no cached result on purpose
    put("E11", t="e", v="#DIV/0!")
    put("A13", t="s", v="Verified")
    put("B13", t="b", v=True)
    put("A15", t="s", v="Tax rate")
    put("B15", t="n", v=0.2, s=S_PCT)
    for r in range(30, 41):
        put(f"D{r}", t="empty", s=S_PCT)  # styled-but-empty tail
    put("XFD1048576", t="is", v="End marker")  # sparse last-cell outlier
    chart = dict(
        anchor=(5, 0, 2, 0, 11, 0, 18, 0), title="Revenue by region",
        args=dict(series="Revenue", name_ref="Summary!$C$3", cat_ref="Summary!$A$4:$A$8",
                  cats=["North", "South", "East", "West", "Islands"], val_ref="Summary!$C$4:$C$8",
                  vals=[12000, 8500, 15250, 9900, 4300], plot_vis_only=True, fmt='"€"#,##0.00'))
    return dict(name="Summary", cells=c, merges=["A1:D1"], hidden_rows=[6],
                cols=[(1, 1, 18, False), (2, 4, 14, False)], dimension="A1:D40", chart=chart)


def tables_sheet():
    c = {"A1": dict(t="is", v="Inventory"),
         "A2": dict(t="s", v="SKU", s=S_BOLD), "B2": dict(t="s", v="Name", s=S_BOLD),
         "C2": dict(t="s", v="Qty", s=S_BOLD),
         "H10": dict(t="s", v="Notes", s=S_BOLD)}
    for i, (sku, name, qty) in enumerate([("00123", "Bolt", 40), ("00456", "Nut", 120),
                                          ("00789", "Washer", 75), ("01011", "Spring", 12)]):
        r = 3 + i
        c[f"A{r}"] = dict(t="s", v=sku)
        c[f"B{r}"] = dict(t="s", v=name)
        c[f"C{r}"] = dict(t="n", v=qty)
    for i, text in enumerate(["a", "b", "c"]):
        c[f"H{11 + i}"] = dict(t="s", v=text)
    table = (XML_HEAD + f'<table xmlns="{NS_MAIN}" id="1" name="Inventory" displayName="Inventory" '
             'ref="A2:C6" totalsRowShown="0"><autoFilter ref="A2:C6"/><tableColumns count="3">'
             '<tableColumn id="1" name="SKU"/><tableColumn id="2" name="Name"/><tableColumn id="3" name="Qty"/>'
             '</tableColumns><tableStyleInfo name="TableStyleMedium2" showFirstColumn="0" showLastColumn="0" '
             'showRowStripes="1" showColumnStripes="0"/></table>')
    return dict(name="Tables", cells=c, cols=[(1, 2, 14, False), (3, 3, 10, True), (8, 8, 4, False)],
                dimension="A1:H13", table=table)


def workbook_basic():
    sheets = [
        summary_sheet(),
        dict(name="Empty", cells={}, dimension="A1"),
        tables_sheet(),
        dict(name="Hidden Log", hidden=True, dimension="A2",
             cells={"A1": dict(t="is", v="Internal log"),
                    "A2": dict(t="is", v="Do not send to AI implicitly")}),
    ]
    # Local name scoped to the first sheet (Summary!B15). A rich-text cell is added to Summary below.
    sheets[0]["cells"]["A16"] = dict(t="s", v="Bold plus normal", rich=[("Bold", True), (" plus normal", False)])
    return xlsx_bytes(sheets, defined=[("TaxRate", 0, "Summary!$B$15")])


def workbook_1904():
    sheets = [dict(name="Epoch", dimension="B4", cells={
        "A1": dict(t="s", v="Serial", s=S_BOLD), "B1": dict(t="s", v="Date", s=S_BOLD),
        "A2": dict(t="n", v=0, s=S_DATE), "A3": dict(t="n", v=1, s=S_DATE), "A4": dict(t="n", v=1461, s=S_DATE)})]
    return xlsx_bytes(sheets, date1904=True)


def grid_sheet(name, ncols, nrows, value, *, skip=(), extra=None, dimension=None):
    cells = {}
    for r in range(1, nrows + 1):
        for cc in range(1, ncols + 1):
            addr = f"{col_letters(cc)}{r}"
            if addr in skip:
                continue
            cells[addr] = value(r, cc)
    if extra:
        cells.update(extra)
    return dict(name=name, cells=cells, dimension=dimension or f"A1:{col_letters(ncols)}{nrows}")


def workbook_tables():
    num = lambda r, c: dict(t="n", v=(r - 1) * 100 + c)
    txt = lambda r, c: dict(t="s", v=f"R{r:03d}C{c:02d}")
    byte_text = lambda r, c: dict(t="s", v=f"{r:03d}{c:02d}" + "x" * 95)  # exactly 100 UTF-8 bytes
    sheets = [
        grid_sheet("Cells1999", 40, 50, num, skip=("AN50",)),
        grid_sheet("Cells2000", 40, 50, num),
        grid_sheet("Cells2001", 41, 48, num, extra={
            f"{col_letters(c)}49": dict(t="n", v=c) for c in range(1, 34)}),
        grid_sheet("Cols40", 40, 2, txt),
        grid_sheet("Cols41", 41, 2, txt),
        grid_sheet("Rows200", 1, 200, lambda r, c: dict(t="s", v="Item" if r == 1 else f"Row {r}")),
        grid_sheet("Rows201", 1, 201, lambda r, c: dict(t="s", v="Item" if r == 1 else f"Row {r}")),
        grid_sheet("Grid250x20", 20, 251, lambda r, c: dict(t="s", v=f"C{c:02d}" if r == 1 else f"R{r - 1:03d}C{c:02d}")),
        grid_sheet("Bytes500k", 20, 250, byte_text),
    ]
    return xlsx_bytes(sheets)


# ---------------------------------------------------------------- main

BUILDERS = {
    "deck-basic.pptx": pptx_basic,
    "deck-complex.pptx": pptx_complex,
    "pages-rotated.pdf": pdf_rotated,
    "pages-inherited.pdf": pdf_inherited,
    "columns.pdf": pdf_columns,
    "objects.pdf": pdf_objects,
    "workbook-basic.xlsx": workbook_basic,
    "workbook-1904.xlsx": workbook_1904,
    "tables-boundary.xlsx": workbook_tables,
}


def generate(outdir):
    outdir = pathlib.Path(outdir)
    outdir.mkdir(parents=True, exist_ok=True)
    written = {}
    for name, build in BUILDERS.items():
        data = build()
        (outdir / name).write_bytes(data)
        written[name] = hashlib.sha256(data).hexdigest()
    return written


if __name__ == "__main__":
    target = sys.argv[1] if len(sys.argv) > 1 else HERE
    for name, digest in generate(target).items():
        print(f"{digest}  {name}")
