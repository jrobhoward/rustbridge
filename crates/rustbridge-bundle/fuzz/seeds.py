"""Write the first inputs of the fuzz targets to corpus/, from the shared test data.

    python3 seeds.py
"""

import io
import json
import zipfile
from pathlib import Path

HERE = Path(__file__).parent
TESTDATA = HERE.parent / "testdata"


def load(name):
    return json.loads((TESTDATA / name).read_text(encoding="utf-8"))


def write(target, inputs):
    directory = HERE / "corpus" / target
    directory.mkdir(parents=True, exist_ok=True)
    for i, contents in enumerate(sorted(set(inputs))):
        (directory / f"seed-{i}").write_bytes(contents)


def manifest(bundle):
    try:
        with zipfile.ZipFile(io.BytesIO(bundle)) as file:
            return file.read("manifest.json")
    except Exception:  # Many of the bundles are broken zip files, in as many ways
        return b""


bundles = [bytes.fromhex(case["bundle"]) for case in load("malformed_bundles.json")]
bundles += [path.read_bytes() for path in TESTDATA.glob("*.rbp")]
write("bundle", bundles)
write("manifest", map(manifest, bundles))
write(
    "signature",
    (
        f"{case['public_key']}\n{case['signature']}".encode()
        for name in ("minisign_vectors.json", "minisign2_vectors.json")
        for case in load(name)
    ),
)
