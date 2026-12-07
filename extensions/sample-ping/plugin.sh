#!/bin/sh
# Sample AETHER OS extension. Reads one JSON request per line on stdin and
# writes one JSON response per line on stdout; it holds no state and touches
# nothing outside its own folder.
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  [ -z "$id" ] && continue
  case "$line" in
    *'"method":"env"'*)
      # Reports what the host let this process inherit, so a test can prove a
      # third-party extension cannot read the host's environment.
      count=$(env | wc -l | tr -d ' ')
      if [ -n "${AETHER_ISOLATION_PROBE:-}" ]; then leaked=true; else leaked=false; fi
      printf '{"id":%s,"result":{"vars":%s,"leaked":%s}}\n' "$id" "$count" "$leaked"
      ;;
    *)
      printf '{"id":%s,"result":{"pong":true,"extension":"sample-ping"}}\n' "$id"
      ;;
  esac
done
