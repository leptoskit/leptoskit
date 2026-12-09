#!/usr/bin/env bash
# Writes the fuzz targets' starting corpora from the SAML corpus.
#
# Each `saml_response` seed is a case's index among the accepted responses,
# as one byte, then that response. `saml_metadata` starts from the metadata
# files. Run it from anywhere with `bash seeds.sh`.

set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
corpus="${here}/../tests/data/saml/corpus"
responses="${here}/corpus/saml_response"
metadata="${here}/corpus/saml_metadata"

mkdir -p "$responses" "$metadata"

index=0
while IFS= read -r name; do
	[[ -n "$name" ]] || continue
	octal="$(printf '%03o' "$index")"
	{
		printf '%b' "\\0${octal}"
		cat "${corpus}/responses/${name}.xml"
	} >"${responses}/${name}"
	index=$((index + 1))
done < <(jq -r '.cases[] | select(has("accepted")) | .name' "${corpus}/cases.json")

meta_count=0
for path in "${corpus}/metadata/"*; do
	[[ -f "$path" ]] || continue
	cp "$path" "${metadata}/$(basename -- "$path")"
	meta_count=$((meta_count + 1))
done

printf '%d responses, %d metadata files\n' "$index" "$meta_count"
