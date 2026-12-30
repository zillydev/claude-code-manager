# scripts/cool.sh: sourced first by a runner that times nothing; restarts it at utility QoS, which its children inherit,
# so a direct call stays off the boosted cores as one through make does. `make perf` and CCM_NO_COOL=1 keep normal QoS.
if [[ -z "${CCM_COOLED:-}${CCM_NO_COOL:-}${CCM_HEAVY_LOCK_HELD:-}" ]] && command -v taskpolicy >/dev/null 2>&1; then
  CCM_COOLED=1 exec taskpolicy -c utility "$BASH" "$0" "$@"
fi
