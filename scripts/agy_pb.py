"""Protobuf wire helpers for the blobs agy keeps in its SQLite files.

scripts/agy-fixture.sh writes them and scripts/guided.sh copy moves a session to another workspace with them.
"""

import urllib.parse


def varint(n):
    out = bytearray()
    while True:
        low = n & 0x7F
        n >>= 7
        if not n:
            out.append(low)
            return bytes(out)
        out.append(low | 0x80)


def read_varint(buf, i):
    n = shift = 0
    while True:
        if i >= len(buf):
            raise ValueError("truncated varint")
        byte = buf[i]
        i += 1
        n |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return n, i
        shift += 7


def parse(buf):
    """Fields in the order written, as (number, wire type, value): an int for a varint, the raw bytes otherwise."""
    fields, i = [], 0
    while i < len(buf):
        key, i = read_varint(buf, i)
        number, wire = key >> 3, key & 7
        if wire == 0:
            value, i = read_varint(buf, i)
        else:
            if wire == 2:
                size, i = read_varint(buf, i)
            elif wire in (1, 5):
                size = 8 if wire == 1 else 4
            else:
                raise ValueError(f"field {number} has wire type {wire}")
            if i + size > len(buf):
                raise ValueError(f"field {number} runs past the end")
            value, i = bytes(buf[i:i + size]), i + size
        fields.append((number, wire, value))
    return fields


def serialize(fields):
    out = bytearray()
    for number, wire, value in fields:
        out += varint(number << 3 | wire)
        if wire == 0:
            out += varint(value)
        elif wire == 2:
            out += varint(len(value)) + value
        else:
            out += value
    return bytes(out)


def msg(*pairs):
    """A message from (number, value) pairs: an int is a varint, str and bytes are length-delimited, None is left out."""
    fields = []
    for number, value in pairs:
        if value is None:
            continue
        if isinstance(value, int):
            fields.append((number, 0, int(value)))
        else:
            fields.append((number, 2, value.encode() if isinstance(value, str) else bytes(value)))
    return serialize(fields)


def packed(numbers):
    return b"".join(varint(n) for n in numbers)


def file_uri(path):
    return "file://" + urllib.parse.quote(path, safe="/")


def uri_path(uri):
    return urllib.parse.unquote(urllib.parse.urlsplit(uri).path)


def workspace_uri(blob):
    """The workspace a `trajectory_metadata_blob` names: its first workspace's uri, else its own; None without either."""
    fields = parse(blob)
    for number, wire, value in fields:
        if number == 1 and wire == 2:
            for inner, inner_wire, uri in parse(value):
                if inner == 1 and inner_wire == 2 and uri:
                    return uri.decode()
    for number, wire, value in fields:
        if number == 7 and wire == 2 and value:
            return value.decode()
    return None


def rewrite_workspace(blob, cwd):
    """`trajectory_metadata_blob` for the same session in `cwd`. Every field but the workspace ones stays as written."""
    uri = file_uri(cwd).encode()
    out, moved = [], False
    for number, wire, value in parse(blob):
        if number == 1 and wire == 2:
            # One folder stands in for the whole workspace: a second root would still name the source machine's.
            if moved:
                continue
            # 2, 3 and 4 are the source checkout's git root, remote and branch.
            inner = [(1, 2, uri) if n == 1 else (n, w, v) for n, w, v in parse(value) if n not in (2, 3, 4)]
            if not any(n == 1 for n, _, _ in inner):
                inner.insert(0, (1, 2, uri))
            value, moved = serialize(inner), True
        elif number == 7 and wire == 2:
            value = uri
        out.append((number, wire, value))
    return serialize(out)


def executor_workspace_uri(data):
    """The workspace an `executor_metadata` row names: its config's (field 10) field 12; None without one."""
    for number, wire, value in parse(data):
        if number == 10 and wire == 2:
            for inner, inner_wire, uri in parse(value):
                if inner == 12 and inner_wire == 2 and uri:
                    return uri.decode()
    return None


def rewrite_executor_workspace(data, cwd):
    """An `executor_metadata` row for the same session in `cwd`: field 12 of its 10 and 17, which name the workspace."""
    uri = file_uri(cwd).encode()
    out = []
    for number, wire, value in parse(data):
        if number in (10, 17) and wire == 2:
            value = serialize([(n, w, uri if (n, w) == (12, 2) else v) for n, w, v in parse(value)])
        out.append((number, wire, value))
    return serialize(out)
