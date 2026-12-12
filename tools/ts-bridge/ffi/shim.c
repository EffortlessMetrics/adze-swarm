#include "shim.h"
#include <stddef.h>
#include <stdint.h>

// Use real Tree-sitter headers
#include <tree_sitter/api.h>
#include <tree_sitter/parser.h>

// Include internal header for accessing symbol_metadata
#include "../ci/vendor/tree_sitter/lib/src/tree_sitter_internal.h"

// ABI versions
uint32_t tsb_language_version(void) { 
  return TREE_SITTER_LANGUAGE_VERSION; 
}

uint32_t tsb_min_compatible_version(void) { 
  return TREE_SITTER_MIN_COMPATIBLE_LANGUAGE_VERSION; 
}

void tsb_counts(const TSLanguage* lang,
                uint32_t* symc, uint32_t* stc,
                uint32_t* tokc, uint32_t* extc, uint32_t* lstc) {
  *symc = ts_language_symbol_count(lang);
  *stc  = ts_language_state_count(lang);

  // Access internal fields for token counts
  const TSLanguage_Internal* lang_internal = (const TSLanguage_Internal*)lang;
  *tokc = lang_internal->token_count;
  *extc = lang_internal->external_token_count;
  *lstc = lang_internal->large_state_count;
}

const char* tsb_symbol_name(const TSLanguage* lang, uint32_t sym) {
  if (sym >= ts_language_symbol_count(lang)) return NULL;
  return ts_language_symbol_name(lang, (TSSymbol)sym);
}

TsbSymbolMetadata tsb_symbol_metadata(const TSLanguage* lang, uint32_t sym) {
  if (sym >= ts_language_symbol_count(lang)) return (TsbSymbolMetadata){0};
  // Access the symbol_metadata array directly from the language struct
  const TSLanguage_Internal* lang_internal = (const TSLanguage_Internal*)lang;
  TSSymbolMetadata meta = lang_internal->symbol_metadata[sym];
  TsbSymbolMetadata result;
  result.visible = meta.visible;
  result.named = meta.named;
  return result;
}

// Private readers compiled alongside the bridge.
extern uint32_t ts_language_lookup(const TSLanguage *, TSStateId, TSSymbol);
extern const TSParseAction *ts_language_actions(const TSLanguage *, TSStateId, TSSymbol, uint32_t *);

uint32_t tsb_table_entry(const TSLanguage* lang,
                         uint32_t state, uint32_t symbol,
                         TsbEntryHeader* out_hdr) {
  const TSLanguage_Internal* table = (const TSLanguage_Internal*)lang;
  if (state >= table->state_count || symbol >= table->token_count) {
    *out_hdr = (TsbEntryHeader){0};
    return 0;
  }

  // Only terminal columns contain action indices. Looking up one cell
  // directly also preserves its entire conflict set and reuse flag.
  uint32_t index = ts_language_lookup(lang, (TSStateId)state, (TSSymbol)symbol);
  const TSParseActionEntry *entry = &table->parse_actions[index];
  *out_hdr = (TsbEntryHeader){index, entry->entry.count, entry->entry.reusable};
  return index;
}

static inline TsbAction from_ts_action(TSParseAction act) {
  TsbAction a = {0};
  switch (act.type) {
    case TSParseActionTypeShift:
      a.kind = TSB_ACTION_SHIFT;
      a.state = (uint16_t)act.shift.state;
      a.extra = act.shift.extra;
      a.repetition = act.shift.repetition;
      break;
    case TSParseActionTypeReduce:
      a.kind = TSB_ACTION_REDUCE;
      a.lhs = (uint16_t)act.reduce.symbol;
      a.rhs_len = act.reduce.child_count;
      a.dynamic_precedence = act.reduce.dynamic_precedence;
      a.production_id = act.reduce.production_id;
      break;
    case TSParseActionTypeAccept:
      a.kind = TSB_ACTION_ACCEPT;
      break;
    case TSParseActionTypeRecover:
      a.kind = TSB_ACTION_RECOVER;
      break;
  }
  return a;
}

uint32_t tsb_unpack_actions(const TSLanguage* lang,
                            uint32_t action_index, uint8_t count,
                            TsbAction* out, uint32_t cap) {
  // Get the actions from the parse_actions array
  const TSLanguage_Internal* lang_internal = (const TSLanguage_Internal*)lang;
  const TSParseActionEntry *entry = &lang_internal->parse_actions[action_index];
  uint32_t n = count < cap ? count : cap;
  if (n > entry->entry.count) n = entry->entry.count;
  for (uint32_t i = 0; i < n; i++) {
    out[i] = from_ts_action(entry[i + 1].action);
  }

  return n;
}

uint32_t tsb_next_state(const TSLanguage* lang, uint32_t state, uint32_t nonterm) {
  // Public symbol counts include aliases which have no parse-table column.
  const TSLanguage_Internal* table = (const TSLanguage_Internal*)lang;
  if (state >= table->state_count || nonterm >= table->symbol_count) return 0;
  return (uint32_t)ts_language_next_state(lang, (TSStateId)state, (TSSymbol)nonterm);
}

uint32_t tsb_detect_start_symbol(const TSLanguage* lang) {
  uint32_t stc = ts_language_state_count(lang);
  const TSLanguage_Internal* lang_internal = (const TSLanguage_Internal*)lang;
  uint32_t symc = lang_internal->symbol_count;
  uint32_t term_boundary = lang_internal->token_count;

  // Check the initial state before the error state, then the remaining rows.
  for (uint32_t i = 0; i < stc; i++) {
    uint32_t state = (stc > 1 && i < 2) ? (1 - i) : i;
    for (uint32_t sym = term_boundary; sym < symc; sym++) {
      TSStateId next_state = ts_language_next_state(lang, (TSStateId)state, (TSSymbol)sym);
      if (next_state != 0) {
        uint32_t count = 0;
        const TSParseAction *actions = ts_language_actions(lang, next_state, 0, &count);
        for (uint32_t i = 0; i < count; i++) {
          if (actions[i].type == TSParseActionTypeAccept) {
            return sym;
          }
        }
      }
    }
  }

  // Zero is the built-in end token and cannot be a nonterminal.
  return 0;
}

// Field map accessors
// NOTE: these pointers reference data owned by the language and are valid for
// the entire lifetime of `lang`.
const struct TSFieldMapSlice* tsb_field_map_slices(const TSLanguage* lang) {
  const TSLanguage_Internal* lang_internal = (const TSLanguage_Internal*)lang;
  return (const struct TSFieldMapSlice*)lang_internal->field_map_slices;
}

const struct TSFieldMapEntry* tsb_field_map_entries(const TSLanguage* lang) {
  const TSLanguage_Internal* lang_internal = (const TSLanguage_Internal*)lang;
  return (const struct TSFieldMapEntry*)lang_internal->field_map_entries;
}
