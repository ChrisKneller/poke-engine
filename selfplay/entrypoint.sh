#!/usr/bin/env bash
set -euo pipefail

GAMES="${GAMES:-250}"
THREADS="${THREADS:-2}"
ITERS="${ITERS:-15000}"
MAX_TURNS="${MAX_TURNS:-120}"
TEMP_TURNS="${TEMP_TURNS:-6}"
FOCUS_TEAM="${FOCUS_TEAM:-ubers_v1}"
FOCUS_PROB="${FOCUS_PROB:-0.35}"
SHARD_PREFIX="${SHARD_PREFIX:-poc}"

RAND_HEX="$(od -An -N4 -tx1 /dev/urandom | tr -d ' \n')"
SEED="${SEED:-$(( 16#${RAND_HEX} ))}"
REPLICA="${CONTAINER_APP_REPLICA_NAME:-$(hostname)}"
REPLICA="$(echo "${REPLICA}" | tr -cd 'a-zA-Z0-9_-')"
TS="$(date -u +%Y%m%dT%H%M%SZ)"
SHARD_ID="${REPLICA}_${TS}_${RAND_HEX}"
OUT="/tmp/${SHARD_PREFIX}_${SHARD_ID}.spv3"

echo "Starting selfplay shard=${SHARD_ID} games=${GAMES} threads=${THREADS} iters=${ITERS} seed=${SEED}"
selfplay \
  --teams /app/teams_100.tsv \
  --out "${OUT}" \
  --games "${GAMES}" \
  --threads "${THREADS}" \
  --iters "${ITERS}" \
  --max-turns "${MAX_TURNS}" \
  --temp-turns "${TEMP_TURNS}" \
  --focus-team "${FOCUS_TEAM}" \
  --focus-prob "${FOCUS_PROB}" \
  --seed "${SEED}"

gzip -6 "${OUT}"
GZ="${OUT}.gz"
SZ="$(stat -c%s "${GZ}")"
echo "Compressed ${GZ} (${SZ} bytes)"

if [ -n "${BLOB_CONTAINER_URL:-}" ] && [ -n "${BLOB_SAS:-}" ]; then
  BLOB_NAME="${SHARD_PREFIX}_${SHARD_ID}.spv3.gz"
  UPLOAD_URL="${BLOB_CONTAINER_URL%/}/${BLOB_NAME}?${BLOB_SAS#\?}"
  curl -sfS --retry 3 --retry-delay 3 \
    -X PUT \
    -H "x-ms-blob-type: BlockBlob" \
    -H "Content-Type: application/gzip" \
    --data-binary "@${GZ}" \
    "${UPLOAD_URL}"
  echo "Uploaded blob ${BLOB_NAME} OK"
else
  echo "BLOB_CONTAINER_URL/BLOB_SAS unset; skipping upload."
fi
