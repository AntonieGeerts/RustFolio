#!/usr/bin/env bash
# Run the workspace tests that work without the development databases (what CI runs).
#
# Most tests that need the dev MySQL (127.0.0.1:3307 with the pristine `wp_ref` install) or
# the PHP oracle (`wp-php`) skip themselves when those are missing. The tests listed in
# DB_ONLY below call `rf_core::testing::test_builder()` unconditionally and would fail, so
# they are skipped here. Locally, with the dev environment from CONTRIBUTING.md running,
# plain `cargo test --workspace` runs everything.
#
# Usage: scripts/test-offline.sh [extra cargo test args]
set -euo pipefail
cd "$(dirname "$0")/.."

DB_ONLY=(
  # rf-blocks tests/fidelity.rs
  template_part_theme_from_db_option
  # rf-core tests/options_db.rs, tests/php_parity.rs
  options_roundtrip_against_reference_install
  bloginfo_matches_php
  convert_chars_and_strip_tags_match_php
  cron_schedules_with_php_layout
  set_current_user_fires_like_php
  spawn_cron_posts_through_http_api
  settings_registry_matches_php
  transients_while_installing_match_php
  typed_option_cache_matches_php
  wp_error_semantics_match_php
  # rf-themejson tests/global_styles.rs, tests/php_parity.rs
  blocks_metadata_matches_php
  global_settings_match_php
  global_settings_rc_is_shared_and_invalidated
  global_stylesheet_matches_php
  global_stylesheet_without_block_nodes_matches_php
  theme_json_merge_matches_php
  theme_json_stylesheet_matches_php
)

skips=()
for t in "${DB_ONLY[@]}"; do skips+=(--skip "$t"); done

exec cargo test --workspace --no-fail-fast "$@" -- "${skips[@]}"
