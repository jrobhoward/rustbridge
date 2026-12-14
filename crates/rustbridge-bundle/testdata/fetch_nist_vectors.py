"""Writes slh_dsa_nist_vectors.json: NIST's SLH-DSA-SHA2-128s signature verification tests.

They test the SLH-DSA verifiers written for this project (Python and Go) on their own, apart
from the minisign format. Two groups of NIST's ACVP FIPS 205 sigVer tests are kept:

- external: pure SLH-DSA with a context string, as minisign uses it (FIPS 205, Algorithm 24)
- internal: slh_verify_internal on a message that already has the context prefix (Algorithm 20)

Run: python fetch_nist_vectors.py [path to a downloaded internalProjection.json]
Without a path, the file is downloaded from the ACVP-Server repository (about 30 MB).
"""

import json
import sys
import urllib.request
from pathlib import Path

SOURCE = (
    "https://raw.githubusercontent.com/usnistgov/ACVP-Server/master/"
    "gen-val/json-files/SLH-DSA-sigVer-FIPS205/internalProjection.json"
)
PARAMETER_SET = "SLH-DSA-SHA2-128s"
FIELDS = ("tcId", "testPassed", "reason", "pk", "context", "message", "signature")


def load(argv):
    if len(argv) > 1:
        return json.loads(Path(argv[1]).read_text(encoding="utf-8"))
    with urllib.request.urlopen(SOURCE) as response:
        return json.load(response)


def group(projection, interface, pre_hash):
    for test_group in projection["testGroups"]:
        if (
            test_group["parameterSet"] == PARAMETER_SET
            and test_group["signatureInterface"] == interface
            and test_group.get("preHash", "none") == pre_hash
        ):
            tests = [{key: test[key] for key in FIELDS if key in test} for test in test_group["tests"]]
            return {"tgId": test_group["tgId"], "interface": interface, "tests": tests}
    raise SystemExit(f"No {PARAMETER_SET} {interface} group found")


projection = load(sys.argv)
vectors = {
    "source": SOURCE,
    "vsId": projection["vsId"],
    "revision": projection["revision"],
    "parameterSet": PARAMETER_SET,
    "groups": [group(projection, "external", "pure"), group(projection, "internal", "none")],
}
output = Path(__file__).with_name("slh_dsa_nist_vectors.json")
output.write_text(json.dumps(vectors, indent=2) + "\n", encoding="utf-8", newline="\n")
