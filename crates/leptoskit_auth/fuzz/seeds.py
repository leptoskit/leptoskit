"""Writes the fuzz targets' starting corpora from the SAML corpus.

Each `saml_response` seed is a case's index among the accepted responses,
as one byte, then that response. `saml_metadata` starts from the metadata
files. Run it from anywhere with `python3 -I seeds.py`.
"""

import json
import pathlib

here = pathlib.Path(__file__).resolve().parent
corpus = here.parent / "tests/data/saml/corpus"
cases = json.loads((corpus / "cases.json").read_text())["cases"]
accepted = [case for case in cases if "accepted" in case]

responses = here / "corpus/saml_response"
responses.mkdir(parents=True, exist_ok=True)

for index, case in enumerate(accepted):
    xml = (corpus / "responses" / f"{case['name']}.xml").read_bytes()
    (responses / case["name"]).write_bytes(bytes([index]) + xml)

metadata = here / "corpus/saml_metadata"
metadata.mkdir(parents=True, exist_ok=True)

for path in sorted((corpus / "metadata").iterdir()):
    (metadata / path.name).write_bytes(path.read_bytes())

print(f"{len(accepted)} responses, {len(list(metadata.iterdir()))} metadata files")
