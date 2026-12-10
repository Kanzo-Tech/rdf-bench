#!/usr/bin/env bash
# What the round trip runs, pinned, into roundtrip/.tools:
#
#   bash roundtrip/setup.sh
#
# Needs Java 17+ (RMLMapper), Python 3.10+, Node 22 (the reference reader, reader/), and a
# PostgreSQL server reachable by the DSN given to run.py (on Ubuntu: `apt-get install postgresql`,
# `pg_ctlcluster 16 main start`, and a password for the `postgres` role).
set -euo pipefail
(cd "$(dirname "$0")/reader" && npm ci --no-audit --no-fund)
dir=$(dirname "$0")/.tools
mkdir -p "$dir"
cd "$dir"

jar=rmlmapper-8.1.0-r380-all.jar
if [ ! -f "$jar" ]; then
  curl -fsSLO "https://repo1.maven.org/maven2/be/ugent/rml/rmlmapper/8.1.0/$jar"
fi
echo "c7db38929fbbb9056584964095cf0053905d00a5  $jar" | sha1sum -c -

if [ ! -d venv ]; then
  python3 -m venv venv
fi
venv/bin/pip install -q -r ../requirements.lock
