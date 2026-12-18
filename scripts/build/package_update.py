#!/usr/bin/env python3
"""Create a versioned, Ed25519-signed Encore update package."""

from __future__ import annotations

import argparse
import base64
import hashlib
import pathlib
import struct
import subprocess
import tempfile

MAGIC = b"ENCOREUP"
VERSION = 1
HEADER_LEN = 128
DOMAIN = b"ENCORE UPDATE PACKAGE v1\0"
VERIFY_KEY_B64 = "7th6lDABtzgGChCyMtu1nLT3nduCVi8neYJw+iWVRIo="
KINDS = {
    "encore": 1,
    "rootfs": 2,
}


def public_key_from_private(private_key: pathlib.Path) -> bytes:
    der = subprocess.run(
        [
            "openssl",
            "pkey",
            "-in",
            str(private_key),
            "-pubout",
            "-outform",
            "DER",
        ],
        check=True,
        stdout=subprocess.PIPE,
    ).stdout
    return der[-32:]


def sign(private_key: pathlib.Path, message: bytes) -> bytes:
    with tempfile.NamedTemporaryFile(delete=False) as message_file:
        message_file.write(message)
        message_path = pathlib.Path(message_file.name)
    try:
        return subprocess.run(
            [
                "openssl",
                "pkeyutl",
                "-sign",
                "-rawin",
                "-in",
                str(message_path),
                "-inkey",
                str(private_key),
            ],
            check=True,
            stdout=subprocess.PIPE,
        ).stdout
    finally:
        message_path.unlink(missing_ok=True)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--kind", choices=KINDS, required=True)
    parser.add_argument("--sequence", type=int, required=True)
    parser.add_argument("--private-key", type=pathlib.Path, required=True)
    parser.add_argument("payload", type=pathlib.Path)
    parser.add_argument("output", type=pathlib.Path)
    args = parser.parse_args()

    if args.sequence <= 0 or args.sequence >= 2**64:
        parser.error("--sequence must be a positive 64-bit integer")
    payload = args.payload.read_bytes()
    if not payload:
        parser.error("payload must not be empty")

    expected_public_key = base64.b64decode(VERIFY_KEY_B64, validate=True)
    actual_public_key = public_key_from_private(args.private_key)
    if actual_public_key != expected_public_key:
        parser.error("private key does not match the firmware's pinned update key")

    digest = hashlib.sha256(payload).digest()
    metadata = struct.pack(
        "<BBHQQ",
        VERSION,
        KINDS[args.kind],
        0,
        args.sequence,
        len(payload),
    ) + digest
    signature = sign(args.private_key, DOMAIN + metadata)
    if len(signature) != 64:
        parser.error("signing produced an invalid Ed25519 signature")

    header = (
        MAGIC
        + metadata
        + signature
        + b"\0" * (HEADER_LEN - len(MAGIC) - len(metadata) - len(signature))
    )
    if len(header) != HEADER_LEN:
        raise AssertionError("invalid update header length")

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_bytes(header + payload)


if __name__ == "__main__":
    main()
