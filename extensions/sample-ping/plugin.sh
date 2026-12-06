#!/bin/sh
# Sample AETHER OS extension. Reads one JSON request per line on stdin and
# writes one JSON response per line on stdout; it holds no state and touches
# nothing outside its own folder.
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  [ -z "$id" ] && continue
  printf '{"id":%s,"result":{"pong":true,"extension":"sample-ping"}}\n' "$id"
done
