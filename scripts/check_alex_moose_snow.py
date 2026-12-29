"""Verify visible snow in one batch of adult and calf Moose coat screenshots.

Run with the batch directory containing both client/screenshots directories.
This checks the framebuffer independently of the harness's mesh assertions.
"""
import argparse
from pathlib import Path
import struct
import zlib


# Side faces at the scenarios' fixed cameras, excluding the animated head,
# antlers, legs, outer edges and (on the calf) the visible top of the back.
# Coordinates in the 1280x720 reference frame, followed by texture height.
FACES = {
    "adult": ((531, 253, 664, 357, 15), (670, 230, 757, 358, 18)),
    "calf": ((584, 304, 644, 352, 15), (648, 295, 687, 353, 18)),
}


def png_rows(raw):
    """Read the harness's noninterlaced 8-bit RGB/RGBA PNGs without Pillow."""
    if not raw.startswith(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"):
        raise ValueError("invalid PNG header")
    offset = 8
    compressed = bytearray()
    while True:
        if offset + 12 > len(raw):
            raise ValueError("truncated PNG")
        length, kind = struct.unpack_from(">I4s", raw, offset)
        end = offset + 8 + length
        if end + 4 > len(raw) or zlib.crc32(raw[offset + 4:end]) != struct.unpack_from(">I", raw, end)[0]:
            raise ValueError("invalid PNG chunk")
        if kind == b"IDAT":
            compressed.extend(raw[offset + 8:end])
        if kind == b"IEND":
            break
        offset = end + 4
    width, height, depth, color, compression, filtering, interlace = struct.unpack_from(">IIBBBBB", raw, 16)
    if (depth, compression, filtering, interlace) != (8, 0, 0, 0) or color not in (2, 6):
        raise ValueError("expected noninterlaced RGB or RGBA")
    if height < 180 or width < height or width * height > 16_777_216:
        raise ValueError(f"unexpected framebuffer size {width}x{height}")
    channels = 3 if color == 2 else 4
    stride = width * channels + 1
    decoder = zlib.decompressobj()
    data = decoder.decompress(compressed, stride * height + 1)
    if not decoder.eof or len(data) != stride * height or decoder.unused_data:
        raise ValueError("invalid PNG scanline data")
    return (width, height), unfilter(data, stride, channels), channels


def unfilter(data, stride, channels):
    previous = bytearray(stride - 1)
    for offset in range(0, len(data), stride):
        mode = data[offset]
        row = bytearray(data[offset + 1:offset + stride])
        if mode > 4:
            raise ValueError("invalid PNG filter")
        if mode:
            for i, value in enumerate(row):
                left = row[i - channels] if i >= channels else 0
                above = previous[i]
                if mode == 1:
                    prediction = left
                elif mode == 2:
                    prediction = above
                elif mode == 3:
                    prediction = (left + above) // 2
                else:  # PNG Paeth predictor, ties prefer left then above.
                    corner = previous[i - channels] if i >= channels else 0
                    a, b = abs(above - corner), abs(left - corner)
                    c = abs(left + above - 2 * corner)
                    prediction = left if a <= b and a <= c else above if b <= c else corner
                row[i] = (value + prediction) & 255
        yield row
        previous = row


def capture(path, subject):
    size, rows, channels = png_rows(path.read_bytes())
    width, height = size

    # Projection scales with vertical resolution, centered horizontally.
    def x(pixel):
        return round(width / 2 + (pixel - 640) * height / 720)

    bands = {}
    for part, (left, top, right, bottom, texels) in zip(("body", "shoulder"), FACES[subject]):
        for name, start, stop in (("back", 0, 4), ("flank", 4, 9), ("belly", 9, texels)):
            y0 = round((top + (bottom - top) * start / texels) * height / 720)
            y1 = round((top + (bottom - top) * stop / texels) * height / 720)
            bands[part, name] = (x(left), y0, x(right), y1)
    pixels = {key: [] for key in bands}
    last = max(box[3] for box in bands.values())
    for y, row in zip(range(last), rows):
        for key, (left, top, right, bottom) in bands.items():
            if top <= y < bottom:
                for i in range(left * channels, right * channels, channels):
                    if channels == 4 and row[i + 3] != 255:
                        raise ValueError("transparent torso")
                    pixels[key].append(tuple(row[i:i + 3]))
    return size, pixels


def fur(rgb):
    r, g, b = rgb
    return 15 <= r <= 90 and r >= g >= b and r - b >= 5


def snow(rgb):
    # Release whites (255,255,255), (232,248,248), (208,241,241) after
    # directional shading. Reject blue sky, tan legs and mid-gray stone.
    r, g, b = rgb
    return g >= 150 and abs(g - b) <= 8 and -5 <= g - r <= 0.18 * g


def similar(a, b):
    return max(abs(x - y) for x, y in zip(a, b)) <= 5


def compare(dry, shoveled, coated):
    # On both 1.22.9 snowy variants, ModelMoose's body side at (37,100)
    # covers 77/80, 41/100 and 5/120 texels in these bands. The shoulder
    # at (52,58) covers 50/52, 30/65 and 10/117. Allow for rasterization.
    limits = {"back": (0.75, 1), "flank": (0.20, 0.68), "belly": (0, 0.18)}
    measurements = []
    for key, before in dry.items():
        part, band = key
        after, frame = shoveled[key], coated[key]
        matches = [
            (a, pixel) for a, b, pixel in zip(before, after, frame, strict=True)
            if fur(a) and fur(b) and similar(a, b)
        ]
        if len(matches) < 0.92 * len(before):
            raise ValueError(f"{part} {band} lacks matching dry and shoveled fur")
        white = [pixel for _, pixel in matches if snow(pixel)]
        retained = sum(fur(pixel) and similar(a, pixel) for a, pixel in matches)
        fraction = len(white) / len(matches)
        low, high = limits[band]
        if not low <= fraction <= high or len(white) + retained < 0.90 * len(matches):
            raise ValueError(f"{part} {band} snow {fraction:.1%} (expected {low:.0%} to {high:.0%}), "
                             f"retained fur {retained / len(matches):.1%}")
        if band == "back":
            cool = sum(g - r >= 7 for r, g, b in white)
            if not 0.20 <= cool / len(white) <= 0.90:
                raise ValueError(f"{part} lacks the mix of white and cool snow")
        measurements.append(f"{part}/{band} {fraction:.1%}")
    return ", ".join(measurements)


def verify(root):
    paths = list(root.rglob("moose*.png"))
    errors, results = [], []
    for subject, prefix, initial in (("adult", "moose-", "antlered"), ("calf", "moose-calf-", "dry")):
        frames = {}
        folder = size = None
        for state in (initial, "shoveled", "snow", "snow-restart"):
            name = prefix + state + ".png"
            found = [path for path in paths if path.name == name]
            if len(found) != 1:
                errors.append(f"expected one {name}, found {len(found)}")
                continue
            path = found[0]
            try:
                if folder is not None and path.parent != folder:
                    raise ValueError("captures must belong to one run per subject")
                folder = path.parent
                dimensions, pixels = capture(path, subject)
                if size is not None and dimensions != size:
                    raise ValueError("framebuffer size changed")
                size = dimensions
                frames[state] = pixels
            except (OSError, ValueError, zlib.error) as error:
                errors.append(f"{name} {error}")
        if initial in frames and "shoveled" in frames:
            for state in ("snow", "snow-restart"):
                if state in frames:
                    name = prefix + state + ".png"
                    try:
                        stats = compare(frames[initial], frames["shoveled"], frames[state])
                        results.append(f"{name} {stats}")
                    except ValueError as error:
                        errors.append(f"{name} {error}")
    if errors:
        raise ValueError("\n".join(results + [f"FAIL {error}" for error in errors]))
    return results


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("batch", type=Path)
    try:
        print(*verify(parser.parse_args().batch), sep="\n")
    except ValueError as error:
        parser.exit(1, f"Moose snow verification failed\n{error}\n")
