"""Object storage. S3Store talks to any S3-compatible endpoint (SeaweedFS
locally, R2/S3 in production). LocalStore is for tests."""

from __future__ import annotations

import asyncio
import hashlib
import os
import pathlib
import shutil
from dataclasses import dataclass
from typing import Protocol


@dataclass(frozen=True)
class StoredObject:
    key: str
    checksum: str  # sha256:<hex>
    bytes: int
    mime: str


def sha256_file(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return "sha256:" + h.hexdigest()


def _safe_key(key: str) -> str:
    if key.startswith("/") or ".." in key.split("/") or "//" in key or not key.startswith("jobs/"):
        raise ValueError(f"unsafe object key: {key!r}")
    return key


class ObjectStore(Protocol):
    async def put_file(self, key: str, path: pathlib.Path, mime: str) -> StoredObject: ...
    async def get_file(self, key: str, dest: pathlib.Path) -> str: ...
    async def head(self, key: str) -> StoredObject | None: ...


class LocalStore:
    def __init__(self, root: pathlib.Path):
        self.root = root

    async def put_file(self, key: str, path: pathlib.Path, mime: str) -> StoredObject:
        dest = self.root / _safe_key(key)
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, dest)
        return StoredObject(key, sha256_file(dest), dest.stat().st_size, mime)

    async def get_file(self, key: str, dest: pathlib.Path) -> str:
        src = self.root / _safe_key(key)
        if not src.exists():
            raise FileNotFoundError(key)
        shutil.copyfile(src, dest)
        return sha256_file(dest)

    async def head(self, key: str) -> StoredObject | None:
        p = self.root / _safe_key(key)
        return StoredObject(key, sha256_file(p), p.stat().st_size, "") if p.exists() else None


class S3Store:
    """Private bucket; objects are never public. Uses boto3 in a worker thread."""

    def __init__(self, endpoint: str, bucket: str, access_key: str, secret_key: str, region: str = "us-east-1"):
        import boto3
        from botocore.config import Config

        self.bucket = bucket
        self._s3 = boto3.client(
            "s3", endpoint_url=endpoint, aws_access_key_id=access_key, aws_secret_access_key=secret_key,
            region_name=region,
            config=Config(signature_version="s3v4", s3={"addressing_style": "path"},
                          retries={"max_attempts": 3, "mode": "standard"}, connect_timeout=5, read_timeout=60),
        )

    @classmethod
    def from_env(cls) -> S3Store:
        return cls(os.environ["S3_ENDPOINT"], os.environ["S3_BUCKET"], os.environ["S3_ACCESS_KEY"],
                   os.environ["S3_SECRET_KEY"])

    def ensure_bucket(self) -> None:
        from botocore.exceptions import ClientError

        try:
            self._s3.head_bucket(Bucket=self.bucket)
        except ClientError:
            self._s3.create_bucket(Bucket=self.bucket)

    async def put_file(self, key: str, path: pathlib.Path, mime: str) -> StoredObject:
        checksum, size = await asyncio.to_thread(lambda: (sha256_file(path), path.stat().st_size))

        def put():
            with path.open("rb") as f:
                self._s3.put_object(Bucket=self.bucket, Key=_safe_key(key), Body=f, ContentType=mime,
                                    Metadata={"sha256": checksum.removeprefix("sha256:")})

        await asyncio.to_thread(put)
        return StoredObject(key, checksum, size, mime)

    async def get_file(self, key: str, dest: pathlib.Path) -> str:
        from botocore.exceptions import ClientError

        def get():
            try:
                self._s3.download_file(self.bucket, _safe_key(key), str(dest))
            except ClientError as e:
                raise FileNotFoundError(key) from e
            return sha256_file(dest)

        return await asyncio.to_thread(get)

    async def head(self, key: str) -> StoredObject | None:
        from botocore.exceptions import ClientError

        try:
            r = await asyncio.to_thread(self._s3.head_object, Bucket=self.bucket, Key=_safe_key(key))
        except ClientError:
            return None
        return StoredObject(key, "sha256:" + r.get("Metadata", {}).get("sha256", ""), r["ContentLength"],
                            r.get("ContentType", ""))
