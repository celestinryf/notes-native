import io
import os
import random
import re
import subprocess
import sys
import tempfile
import zlib

from PIL import Image, ImageDraw, ImageFont
from pypdf import PdfReader, PdfWriter
from pypdf.annotations import FreeText, Highlight, Link, PolyLine, Rectangle, Text
from pypdf.generic import ArrayObject, BooleanObject, DictionaryObject, FloatObject, NameObject, NumberObject, RectangleObject, StreamObject
from reportlab import rl_config
from reportlab.lib.colors import Color, HexColor, linearlyInterpolatedColor
from reportlab.lib.pagesizes import A4
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.cidfonts import UnicodeCIDFont
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.pdfgen import canvas

rl_config.invariant = 1
rl_config.useA85 = 0
FONTS = "/usr/share/fonts/truetype/liberation"
WORDS = "the quick brown fox keeps a careful note of every page it reads and marks the parts worth finding again next week before the meeting starts".split()
PASSWORD = "notes"


def fonts():
    pdfmetrics.registerFont(TTFont("Serif", f"{FONTS}/LiberationSerif-Regular.ttf"))
    pdfmetrics.registerFont(TTFont("Sans", f"{FONTS}/LiberationSans-Regular.ttf"))
    pdfmetrics.registerFont(TTFont("SansBold", f"{FONTS}/LiberationSans-Bold.ttf"))


def sentence(rng, count):
    return " ".join(rng.choice(WORDS) for _ in range(count))


def text_page(c, rng, number):
    width, height = A4
    c.setFont("SansBold", 18)
    c.drawString(60, height - 70, f"Chapter {number}: {sentence(rng, 4)}")
    c.setFont("Serif", 11)
    y = height - 100
    while y > 60:
        c.drawString(60, y, sentence(rng, 15)[:92])
        y -= 14.5
    c.setFont("Sans", 9)
    c.drawCentredString(width / 2, 36, str(number))


def text(path, pages):
    rng = random.Random(pages)
    c = canvas.Canvas(path, pagesize=A4)
    for number in range(1, pages + 1):
        text_page(c, rng, number)
        c.showPage()
    c.save()


def page_picture(rng, mode):
    picture = Image.new("L", (2480, 3508), 244)
    draw = ImageDraw.Draw(picture)
    font = ImageFont.truetype(f"{FONTS}/LiberationSerif-Regular.ttf", 46)
    for row in range(52):
        draw.text((250, 260 + row * 60), sentence(rng, 15)[:92], font=font, fill=40)
    noise = Image.effect_noise(picture.size, 14)
    picture = Image.blend(picture, noise, 0.12).rotate(0.6, fillcolor=236)
    return picture if mode == "L" else picture.convert("1", dither=Image.Dither.NONE)


def scan(path):
    rng = random.Random(3)
    c = canvas.Canvas(path, pagesize=A4)
    grey = io.BytesIO()
    page_picture(rng, "L").convert("RGB").save(grey, "JPEG", quality=80)
    with tempfile.TemporaryDirectory() as folder:
        jpeg = os.path.join(folder, "scan.jpg")
        with open(jpeg, "wb") as out:
            out.write(grey.getvalue())
        c.drawImage(jpeg, 0, 0, *A4)
        c.showPage()
        c.save()
    fax = page_picture(rng, "1")
    tiff = io.BytesIO()
    fax.save(tiff, "TIFF", compression="group4", strip_size=fax.width * fax.height)
    parsed = Image.open(io.BytesIO(tiff.getvalue()))
    start, size = parsed.tag_v2[273][0], parsed.tag_v2[279][0]
    black_is_one = parsed.tag_v2[262] == 1
    data = tiff.getvalue()[start:start + size]
    writer = PdfWriter(clone_from=path)
    page = writer.add_blank_page(*A4)
    image = StreamObject()
    image.set_data(data)
    image.update({
        NameObject("/Type"): NameObject("/XObject"),
        NameObject("/Subtype"): NameObject("/Image"),
        NameObject("/Width"): NumberObject(fax.width),
        NameObject("/Height"): NumberObject(fax.height),
        NameObject("/BitsPerComponent"): NumberObject(1),
        NameObject("/ColorSpace"): NameObject("/DeviceGray"),
        NameObject("/Filter"): NameObject("/CCITTFaxDecode"),
        NameObject("/DecodeParms"): DictionaryObject({
            NameObject("/K"): NumberObject(-1),
            NameObject("/Columns"): NumberObject(fax.width),
            NameObject("/Rows"): NumberObject(fax.height),
        }),
    })
    if black_is_one:
        image[NameObject("/Decode")] = ArrayObject([NumberObject(1), NumberObject(0)])
    content = StreamObject()
    content.set_data(f"q {A4[0]:.3f} 0 0 {A4[1]:.3f} 0 0 cm /Fax Do Q".encode())
    page[NameObject("/Resources")] = DictionaryObject({NameObject("/XObject"): DictionaryObject({NameObject("/Fax"): writer._add_object(image)})})
    page[NameObject("/Contents")] = writer._add_object(content)
    writer.write(path)


def many_scans(path, pages):
    rng = random.Random(6)
    c = canvas.Canvas(path, pagesize=A4)
    base = page_picture(rng, "L").resize((1240, 1754))
    with tempfile.TemporaryDirectory() as folder:
        for number in range(pages):
            jpeg = os.path.join(folder, f"{number}.jpg")
            page = base.copy()
            ImageDraw.Draw(page).rectangle((100, 40, 100 + number * 10, 80), fill=60)
            page.convert("RGB").save(jpeg, "JPEG", quality=60)
            c.drawImage(jpeg, 0, 0, *A4)
            c.showPage()
        c.save()


def vector(path):
    rng = random.Random(4)
    width, height = A4
    c = canvas.Canvas(path, pagesize=A4)
    c.linearGradient(0, height, width, height - 200, [HexColor("#f6d365"), HexColor("#4e79a7")], extend=False)
    c.radialGradient(width / 2, height - 330, 110, [HexColor("#ffffff"), HexColor("#59a14f"), HexColor("#1b3a1a")], extend=False)
    for index in range(2500):
        c.setStrokeColor(Color(rng.random(), rng.random() * 0.6, rng.random(), alpha=0.7))
        c.setLineWidth(0.2 + rng.random() * 1.4)
        x, y = 40 + rng.random() * (width - 80), 40 + rng.random() * 340
        c.bezier(x, y, x + rng.uniform(-60, 60), y + rng.uniform(-60, 60), x + rng.uniform(-60, 60), y + rng.uniform(-60, 60), x + rng.uniform(-60, 60), y + rng.uniform(-60, 60))
    c.setDash(6, 3)
    c.setLineWidth(2)
    c.setStrokeColor(HexColor("#222222"))
    c.roundRect(60, height - 180, 200, 100, 14)
    c.setDash()
    c.saveState()
    clip = c.beginPath()
    clip.circle(430, height - 130, 60)
    c.clipPath(clip, stroke=0)
    for band in range(12):
        c.setFillColor(linearlyInterpolatedColor(HexColor("#e15759"), HexColor("#76b7b2"), 0, 11, band))
        c.rect(360, height - 200 + band * 12, 140, 12, stroke=0, fill=1)
    c.restoreState()
    for index, shade in enumerate(("#ff0000", "#00aa00", "#0000ff")):
        c.setFillColor(HexColor(shade), alpha=0.5)
        c.circle(120 + index * 34, height - 330, 40, stroke=0, fill=1)
    c.save()


def missing_fonts(path):
    c = canvas.Canvas(path, pagesize=A4)
    y = A4[1] - 60
    for name in ("Helvetica", "Helvetica-Bold", "Helvetica-Oblique", "Times-Roman", "Times-Bold", "Times-Italic", "Courier", "Courier-Bold"):
        c.setFont(name, 16)
        c.drawString(60, y, f"{name}: the quick brown fox, 0123456789")
        y -= 28
    c.setFont("Symbol", 16)
    c.drawString(60, y, "\u03b1\u03b2\u03b3\u03b4\u03b5\u03c0\u03a3")
    c.setFont("ZapfDingbats", 16)
    c.drawString(240, y, "\u2701\u2702\u2704\u2714\u2718\u2764")
    y -= 40
    pdfmetrics.registerFont(UnicodeCIDFont("HeiseiMin-W3"))
    pdfmetrics.registerFont(UnicodeCIDFont("STSong-Light"))
    pdfmetrics.registerFont(UnicodeCIDFont("HYSMyeongJo-Medium"))
    for name, line in (("HeiseiMin-W3", "\u65e5\u672c\u8a9e\u306e\u6587\u66f8\u3092\u8aad\u3080"), ("STSong-Light", "\u4e2d\u6587\u6587\u6863\u9605\u8bfb"), ("HYSMyeongJo-Medium", "\ud55c\uad6d\uc5b4 \ubb38\uc11c")):
        c.setFont(name, 18)
        c.drawString(60, y, line)
        y -= 32
    c.setFont("Sans", 16)
    c.drawString(60, y, "Calibri by name only: the quick brown fox")
    c.save()
    writer = PdfWriter(clone_from=path)
    for item in writer.pages[0]["/Resources"]["/Font"].values():
        font = item.get_object()
        if font["/Subtype"] == "/TrueType":
            descriptor = font["/FontDescriptor"].get_object()
            descriptor.pop("/FontFile2")
            for holder, key in ((font, "/BaseFont"), (descriptor, "/FontName")):
                holder[NameObject(key)] = NameObject("/Calibri")
    writer.write(path)


def right_to_left(path):
    html = """<html><head><meta charset="utf-8"><style>body{font-family:'DejaVu Sans';font-size:16pt}</style></head><body>
<p dir="rtl" lang="he">\u05e9\u05dc\u05d5\u05dd \u05e2\u05d5\u05dc\u05dd, \u05d6\u05d4\u05d5 \u05de\u05e1\u05de\u05da \u05e2\u05dd 25 \u05e2\u05de\u05d5\u05d3\u05d9\u05dd \u05d1\u05e2\u05d1\u05e8\u05d9\u05ea.</p>
<p dir="rtl" lang="ar">\u0645\u0631\u062d\u0628\u0627 \u0628\u0627\u0644\u0639\u0627\u0644\u0645\u060c \u0647\u0630\u0627 \u0645\u0633\u062a\u0646\u062f \u0641\u064a\u0647 25 \u0635\u0641\u062d\u0629.</p>
<p dir="ltr">Left to right with \u05e2\u05d1\u05e8\u05d9\u05ea inside.</p></body></html>"""
    with tempfile.TemporaryDirectory() as folder:
        source = os.path.join(folder, "rtl.html")
        with open(source, "w", encoding="utf-8") as out:
            out.write(html)
        subprocess.run(["soffice", f"-env:UserInstallation=file://{folder}/profile", "--headless", "--convert-to", "pdf:writer_web_pdf_Export", "--outdir", folder, source], check=True, capture_output=True, timeout=120)
        os.replace(os.path.join(folder, "rtl.pdf"), path)


def form(path):
    c = canvas.Canvas(path, pagesize=A4)
    c.setFont("Sans", 14)
    c.drawString(60, 780, "A form with values")
    f = c.acroForm
    f.textfield(name="name", value="Ada Lovelace", x=60, y=720, width=240, height=26, borderStyle="inset", forceBorder=True)
    f.checkbox(name="agree", checked=True, x=60, y=680, size=20)
    f.checkbox(name="later", checked=False, x=100, y=680, size=20)
    f.radio(name="size", value="small", selected=False, x=60, y=640, size=20)
    f.radio(name="size", value="large", selected=True, x=100, y=640, size=20)
    f.choice(name="city", value="Paris", options=["Paris", "Seattle", "Tacoma"], x=60, y=590, width=160, height=26)
    f.listbox(name="days", value="Tuesday", options=["Monday", "Tuesday", "Friday"], x=60, y=500, width=160, height=70)
    c.save()


def form_without_drawings(source, path):
    writer = PdfWriter(clone_from=source)
    for item in writer.pages[0]["/Annots"]:
        item.get_object().pop("/AP", None)
    root = writer._root_object["/AcroForm"].get_object()
    root[NameObject("/NeedAppearances")] = BooleanObject(True)
    writer.write(path)


def comments(source, path):
    writer = PdfWriter(clone_from=source)
    quad = [60, 740, 330, 740, 60, 726, 330, 726]
    writer.add_annotation(0, Highlight(rect=(60, 726, 330, 740), quad_points=ArrayObject([FloatObject(v) for v in quad]), highlight_color="ffd133"))
    writer.add_annotation(0, Text(rect=(500, 760, 520, 780), text="A comment on this page", open=False))
    writer.add_annotation(0, FreeText(text="A text box", rect=(350, 640, 520, 670), font="Helvetica", font_size="14pt", font_color="c00000", border_color="c00000", background_color="fff4c2"))
    writer.add_annotation(0, Rectangle(rect=(60, 560, 260, 610), interior_color="cfe8ff"))
    writer.add_annotation(0, PolyLine(vertices=[(300, 560), (350, 610), (400, 560), (450, 610)]))
    writer.add_annotation(0, Link(rect=(60, 500, 330, 516), url="https://example.com/page"))
    writer.add_annotation(0, Link(rect=(60, 470, 330, 486), target_page_index=0))
    writer.write(path)


def password(source, path, algorithm):
    writer = PdfWriter(clone_from=source)
    writer.encrypt(user_password=PASSWORD, owner_password="owner", algorithm=algorithm)
    writer.write(path)


def unusual(path):
    c = canvas.Canvas(path, pagesize=(5000, 300))
    c.setFont("Sans", 60)
    for index in range(10):
        c.drawString(40 + index * 490, 120, f"part {index + 1}")
    c.showPage()
    c.setPageSize((40, 40))
    c.setFont("Sans", 9)
    c.drawString(6, 16, "tiny")
    c.showPage()
    c.setPageSize(A4)
    text_page(c, random.Random(8), 3)
    c.save()
    writer = PdfWriter(clone_from=path)
    writer.pages[2].cropbox = RectangleObject((40, 420, 440, 800))
    writer.pages[2].rotate(90)
    writer.write(path)


def raw_pdf(objects, trailer=b""):
    out = io.BytesIO()
    out.write(b"%PDF-1.7\n")
    offsets = []
    for number, body in enumerate(objects, 1):
        offsets.append(out.tell())
        out.write(b"%d 0 obj\n" % number + body + b"\nendobj\n")
    start = out.tell()
    out.write(b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1))
    for offset in offsets:
        out.write(b"%010d 00000 n \n" % offset)
    out.write(b"trailer\n<</Size %d/Root 1 0 R%s>>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, trailer, start))
    return out.getvalue()


def stream(data, extra=b""):
    return b"<</Length %d%s>>\nstream\n" % (len(data), extra) + data + b"\nendstream"


def one_page(content, resources=b"<<>>", media=b"[0 0 300 300]", more=(), extra=b"", page=b""):
    return raw_pdf([
        b"<</Type/Catalog/Pages 2 0 R>>",
        b"<</Type/Pages/Kids[3 0 R]/Count 1>>",
        b"<</Type/Page/Parent 2 0 R/MediaBox" + media + b"/Resources" + resources + page + b"/Contents 4 0 R>>",
        stream(content, extra),
        *more,
    ])


def damaged(folder, source, scan_source):
    with open(source, "rb") as file:
        good = file.read()
    with open(scan_source, "rb") as file:
        picture = file.read()
    rng = random.Random(20)
    square = b"1 0 0 rg 50 50 200 200 re f"
    flips = bytearray(good)
    for _ in range(60):
        flips[rng.randrange(len(flips))] = rng.randrange(256)
    stream_at = [m.end() for m in re.finditer(rb"stream\r?\n", good) if good[m.start() - 3:m.start()] != b"end"]
    bad_streams = bytearray(good)
    for at in stream_at:
        for step in range(20, 200, 9):
            if at + step < len(bad_streams):
                bad_streams[at + step] ^= 0x5A
    jpeg_at = picture.index(b"\xff\xd8\xff")
    bad_jpeg = bytearray(picture)
    for step in range(4000, picture.index(b"endstream", jpeg_at) - jpeg_at, 997):
        bad_jpeg[jpeg_at + step] ^= 0xFF
    bomb = zlib.compress(b"0 0 1 1 re f " * 6_000_000, 9)
    files = {
        "01-empty": b"",
        "02-not-a-pdf": b"This is a text file with the wrong name.\n" * 40,
        "03-header-only": b"%PDF-1.7\n%%EOF\n",
        "04-cut-in-half": good[: len(good) // 2],
        "05-cut-last-kilobyte": good[:-1024],
        "06-wrong-xref-offsets": re.sub(rb"(\d{10}) (\d{5}) n", lambda m: b"%010d %s n" % (int(m.group(1)) + 37, m.group(2)), good),
        "07-no-startxref": good[: good.rindex(b"startxref")],
        "08-junk-before-header": bytes(rng.randrange(256) for _ in range(900)) + good,
        "09-random-bytes-changed": bytes(flips),
        "10-damaged-streams": bytes(bad_streams),
        "11-damaged-jpeg": bytes(bad_jpeg),
        "12-page-tree-loop": raw_pdf([b"<</Type/Catalog/Pages 2 0 R>>", b"<</Type/Pages/Kids[2 0 R 3 0 R]/Count 2>>", b"<</Type/Pages/Parent 2 0 R/Kids[2 0 R]/Count 1>>"]),
        "13-no-pages": raw_pdf([b"<</Type/Catalog>>"]),
        "14-huge-page": one_page(square, media=b"[0 0 2000000000 2000000000]"),
        "15-page-with-no-area": one_page(square, media=b"[100 100 100 100]"),
        "16-form-draws-itself": one_page(b"/F Do", b"<</XObject<</F 5 0 R>>>>", more=[stream(b"0 0 1 rg 10 10 90 90 re f /F Do /F Do", b"/Type/XObject/Subtype/Form/BBox[0 0 300 300]/Resources<</XObject<</F 5 0 R>>>>")]),
        "17-deeply-nested-array": one_page(square, more=[b"[" * 200000 + b"]" * 200000], page=b"/Annots 5 0 R"),
        "18-small-file-huge-content": one_page(bomb, extra=b"/Filter/FlateDecode"),
        "19-picture-with-huge-size": one_page(b"300 0 0 300 0 0 cm /I Do", b"<</XObject<</I 5 0 R>>>>", more=[stream(zlib.compress(b"\x55" * 4096), b"/Type/XObject/Subtype/Image/Width 60000/Height 60000/BitsPerComponent 8/ColorSpace/DeviceRGB/Filter/FlateDecode")]),
        "20-wrong-stream-lengths": re.sub(rb"/Length (\d+)", lambda m: b"/Length %s" % (b"9" * len(m.group(1))), good),
    }
    os.makedirs(folder, exist_ok=True)
    for name, data in files.items():
        with open(os.path.join(folder, f"{name}.pdf"), "wb") as out:
            out.write(data)


def mutants(folder, sources, count):
    rng = random.Random(500)
    os.makedirs(folder, exist_ok=True)
    originals = []
    for source in sources:
        with open(source, "rb") as file:
            originals.append(file.read())
    for index in range(count):
        data = bytearray(originals[index % len(originals)])
        for _ in range(rng.choice((1, 4, 16, 64))):
            at = rng.randrange(len(data))
            kind = rng.randrange(4)
            if kind == 0:
                data[at] = rng.randrange(256)
            elif kind == 1:
                del data[at:at + rng.randrange(1, 40)]
            elif kind == 2:
                data[at:at] = bytes(rng.randrange(256) for _ in range(rng.randrange(1, 12)))
            else:
                other = rng.randrange(len(data))
                data[at:at + 24] = data[other:other + 24]
        with open(os.path.join(folder, f"{index:03}.pdf"), "wb") as out:
            out.write(data)


def main():
    out = sys.argv[1]
    os.makedirs(os.path.join(out, "simple"), exist_ok=True)
    name = lambda file: os.path.join(out, "simple", f"{file}.pdf")
    fonts()
    text(name("text-1"), 1)
    text(name("text-500"), 500)
    scan(name("scan"))
    many_scans(os.path.join(out, "scan-100.pdf"), 100)
    vector(name("vector"))
    missing_fonts(name("fonts-missing"))
    right_to_left(name("right-to-left"))
    form(name("form"))
    form_without_drawings(name("form"), name("form-no-drawings"))
    comments(name("text-1"), name("comments"))
    password(name("text-1"), name("password-aes256"), "AES-256")
    password(name("text-1"), name("password-rc4"), "RC4-128")
    unusual(name("unusual-size"))
    damaged(os.path.join(out, "damaged"), name("text-1"), name("scan"))
    mutants(os.path.join(out, "mutants"), [name(file) for file in ("text-1", "form", "comments", "fonts-missing", "right-to-left", "vector")], 600)
    for folder in ("simple", "damaged"):
        for file in sorted(os.listdir(os.path.join(out, folder))):
            path = os.path.join(out, folder, file)
            print(f"{folder}/{file} {os.path.getsize(path)}")
    print("pages", len(PdfReader(name("text-500")).pages))


main()
