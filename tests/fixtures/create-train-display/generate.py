"""Regenerate the synthetic legacy docked-train snapshot used by the client test.

The movement scenarios assemble real trains. This fixture isolates the station
editor and migration path without needing a second client to assemble a train.
It deliberately has no Name or LastTrainId field and has no active schedule.
"""
import struct
from pathlib import Path


def string(value):
    data = value.encode("utf-8")
    return struct.pack(">H", len(data)) + data


def compound(*fields):
    return b"".join(bytes([tag]) + string(name) + payload
                    for tag, name, payload in fields) + b"\x00"


def root(payload):
    return b"\x0a\x00\x00" + payload


def integer(value):
    return struct.pack(">i", value)


def sequence(tag, *values):
    return bytes([tag]) + integer(len(values)) + b"".join(values)


def pos(x, y, z):
    return sequence(3, *map(integer, (x, y, z)))


dimension = "minecraft:overworld"
target = pos(1, 150, 0)
selection = compound((8, "dimension", string(dimension)),
                     (9, "target", target), (1, "front", b"\x01"))
station = compound((8, "dimension", string(dimension)),
                   (9, "position", pos(0, 150, 0)), (9, "target", target),
                   (1, "front", b"\x01"), (8, "name", string("Central")))
blocks = compound(
    (9, "Palette", sequence(10, compound((8, "Name", string("minecraft:stone"))))),
    (9, "BlockList", sequence(10, compound((4, "Pos", struct.pack(">q", 0)),
                                           (3, "State", integer(0))))),
)
carriage = compound((9, "anchor", pos(2, 151, 0)), (10, "blocks", blocks))
train = compound((10, "station", selection), (3, "id", integer(17)),
                 (9, "carriages", sequence(10, carriage)))
stations = root(compound((9, "Stations", sequence(10, station)),
                         (9, "Trains", sequence(10, train))))
archive = root(compound((7, "create:create_stations", integer(len(stations)) + stations)))
Path(__file__).with_name("saved_data.nbt").write_bytes(archive)
